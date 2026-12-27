//! Le thread et le runtime de l'adaptateur : seul endroit où la session Zenoh est appelée.

use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self as blocking, RecvTimeoutError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use mx_ports::TransportError;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{self, Receiver, Sender};
use tokio::sync::Semaphore;
use zenoh::qos::{CongestionControl, Priority, Reliability};
use zenoh::sample::Locality;

use crate::budget::BatchSize;
use crate::tls;
use crate::{Endpoint, LinkConfig, LinkStats, OpenError, Protocol};

const OPEN_TIMEOUT: Duration = Duration::from_secs(15);

/// Attente d'une place dans les tampons de Zenoh avant qu'il jette la trame sans le dire. Elle
/// couvre un datagramme de 1 232 o à environ 5 kbit/s ; pendant ce temps notre file d'émission se
/// remplit et compte ses pertes. La destruction peut attendre d'autant la publication en cours.
const WAIT_BEFORE_DROP: Duration = Duration::from_secs(2);

const THREAD_NAME: &str = "mx-zenoh";

/// Plus grand message reçu que Zenoh réassemble, pour borner la mémoire de la file de réception.
const MAX_MESSAGE: usize = 65_536;

#[derive(Debug, Default)]
struct Shared {
    dropped_outbound: AtomicU64,
    dropped_inbound: AtomicU64,
    closing: AtomicBool,
}

#[derive(Debug)]
pub(crate) struct Worker {
    outbound: Sender<Vec<u8>>,
    inbound: Receiver<Vec<u8>>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub(crate) fn start(config: &LinkConfig, batch: BatchSize) -> Result<Self, OpenError> {
        let tls = match config.protocol {
            Protocol::Quic => tls::settings(&config.credentials, config.endpoint)?,
            Protocol::Udp | Protocol::Tcp => Vec::new(),
        };
        let zenoh = zenoh_config(config.protocol, config.endpoint, batch, &tls)?;
        let key = config.key.as_str().to_owned();
        let depth = config.queue_frames.get().min(Semaphore::MAX_PERMITS);
        let (outbound, to_publish) = mpsc::channel(depth);
        let (received, inbound) = mpsc::channel(depth);
        let (ready, opening) = blocking::sync_channel(1);
        let shared = Arc::new(Shared::default());
        let in_thread = Arc::clone(&shared);
        // Le runtime naît et meurt sur ce thread : détruit chez un appelant asynchrone, `tokio`
        // paniquerait.
        let thread = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .thread_name(THREAD_NAME)
                    .enable_time()
                    .build();
                match runtime {
                    Ok(runtime) => {
                        runtime.block_on(run(zenoh, key, to_publish, received, in_thread, ready));
                    }
                    Err(error) => {
                        let _ = ready.send(Err(OpenError::Runtime(error)));
                    }
                }
            })
            .map_err(OpenError::Runtime)?;
        opened(&opening, OPEN_TIMEOUT)?;
        Ok(Self {
            outbound,
            inbound,
            shared,
            thread: Some(thread),
        })
    }

    pub(crate) fn offer(&self, frame: Vec<u8>) -> Result<(), TransportError> {
        offer(&self.outbound, frame, &self.shared.dropped_outbound)
    }

    pub(crate) fn take(&mut self) -> Option<Vec<u8>> {
        self.inbound.try_recv().ok()
    }

    pub(crate) fn stats(&self) -> LinkStats {
        LinkStats {
            dropped_outbound: self.shared.dropped_outbound.load(Ordering::Relaxed),
            dropped_inbound: self.shared.dropped_inbound.load(Ordering::Relaxed),
        }
    }
}

impl Drop for Worker {
    /// Les trames encore en file sont abandonnées ; la publication en cours finie, le thread
    /// ferme la session (Zenoh borne cette fermeture) puis rend son runtime.
    fn drop(&mut self) {
        self.shared.closing.store(true, Ordering::Relaxed);
        // Remplacer la file la ferme.
        self.outbound = mpsc::channel(1).0;
        if let Some(thread) = self.thread.take() {
            // Un thread mort par panique n'a plus rien à rendre.
            let _ = thread.join();
        }
    }
}

fn offer(
    queue: &Sender<Vec<u8>>,
    frame: Vec<u8>,
    dropped: &AtomicU64,
) -> Result<(), TransportError> {
    match queue.try_send(frame) {
        Ok(()) => Ok(()),
        Err(TrySendError::Full(_)) => {
            dropped.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
        Err(TrySendError::Closed(_)) => Err(TransportError::Closed),
    }
}

fn opened(
    opening: &blocking::Receiver<Result<(), OpenError>>,
    timeout: Duration,
) -> Result<(), OpenError> {
    match opening.recv_timeout(timeout) {
        Ok(answer) => answer,
        Err(RecvTimeoutError::Timeout) => Err(OpenError::Timeout),
        Err(RecvTimeoutError::Disconnected) => Err(OpenError::Session),
    }
}

async fn publish_until<F: Future<Output = ()>>(
    queue: &mut Receiver<Vec<u8>>,
    closing: &AtomicBool,
    mut publish: impl FnMut(Vec<u8>) -> F,
) {
    while let Some(frame) = queue.recv().await {
        if closing.load(Ordering::Relaxed) {
            break;
        }
        publish(frame).await;
    }
}

fn zenoh_config(
    protocol: Protocol,
    endpoint: Endpoint,
    batch: BatchSize,
    tls: &[(&'static str, String)],
) -> Result<zenoh::Config, OpenError> {
    let scheme = match protocol {
        Protocol::Udp => "udp",
        Protocol::Tcp => "tcp",
        Protocol::Quic => "quic",
    };
    let (listen, connect) = match endpoint {
        Endpoint::Listen(local) => (format!(r#"["{scheme}/{local}"]"#), "[]".to_owned()),
        Endpoint::Connect(remote) => {
            // En QUIC, Zenoh prend ce qui précède le dernier `:` pour nom à vérifier, crochets
            // d'une adresse IPv6 compris : elle s'écrit sans.
            let address = match protocol {
                Protocol::Quic => format!("{}:{}", remote.ip(), remote.port()),
                _ => remote.to_string(),
            };
            ("[]".to_owned(), format!(r#"["{scheme}/{address}"]"#))
        }
    };
    let batch = batch.0.to_string();
    let max_message = MAX_MESSAGE.to_string();
    let wait = WAIT_BEFORE_DROP.as_micros().to_string();
    let mut config = zenoh::Config::default();
    for (key, value) in [
        ("mode", r#""peer""#),
        ("scouting/multicast/enabled", "false"),
        ("scouting/gossip/enabled", "false"),
        ("timestamping/enabled", "false"),
        ("listen/endpoints", listen.as_str()),
        ("connect/endpoints", connect.as_str()),
        ("transport/unicast/max_sessions", "1"),
        ("transport/link/tx/batch_size", batch.as_str()),
        ("transport/link/rx/max_message_size", max_message.as_str()),
        (
            "transport/link/tx/queue/congestion_control/drop/wait_before_drop",
            wait.as_str(),
        ),
    ] {
        config
            .insert_json5(key, value)
            .map_err(|_| OpenError::Session)?;
    }
    for (key, value) in tls {
        config
            .insert_json5(key, value)
            .map_err(|_| OpenError::Session)?;
    }
    Ok(config)
}

async fn run(
    config: zenoh::Config,
    key: String,
    mut to_publish: Receiver<Vec<u8>>,
    received: Sender<Vec<u8>>,
    shared: Arc<Shared>,
    ready: blocking::SyncSender<Result<(), OpenError>>,
) {
    let Ok(session) = zenoh::open(config).await else {
        let _ = ready.send(Err(OpenError::Session));
        return;
    };
    let inbound = Arc::clone(&shared);
    // `Remote` des deux côtés : un nœud ne se rend pas ses propres trames.
    let subscriber = session
        .declare_subscriber(key.clone())
        .allowed_origin(Locality::Remote)
        .callback(move |sample| {
            let frame = sample.payload().to_bytes().into_owned();
            if let Err(TrySendError::Full(_)) = received.try_send(frame) {
                inbound.dropped_inbound.fetch_add(1, Ordering::Relaxed);
            }
        })
        .await;
    let publisher = session
        .declare_publisher(key)
        .congestion_control(CongestionControl::Drop)
        .priority(Priority::Data)
        .reliability(Reliability::BestEffort)
        .allowed_destination(Locality::Remote)
        .await;
    if let (Ok(_subscriber), Ok(publisher)) = (subscriber, publisher) {
        // L'appelant a pu renoncer : la file d'émission fermée le dit aussi.
        let _ = ready.send(Ok(()));
        publish_until(&mut to_publish, &shared.closing, |frame| {
            let put = publisher.put(frame);
            async {
                // « Au mieux » : un échec de publication perd la trame, comme le réseau.
                let _ = put.await;
            }
        })
        .await;
    } else {
        let _ = ready.send(Err(OpenError::Session));
    }
    let _ = session.close().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_queue_loses_the_frame_and_counts_it_and_a_dead_worker_is_closed() {
        let (queue, receiver) = mpsc::channel(1);
        let dropped = AtomicU64::new(0);
        for _ in 0..3 {
            assert_eq!(offer(&queue, vec![0], &dropped), Ok(()));
        }
        assert_eq!(dropped.load(Ordering::Relaxed), 2);
        drop(receiver);
        assert_eq!(
            offer(&queue, vec![0], &dropped),
            Err(TransportError::Closed)
        );
        assert_eq!(dropped.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn the_session_is_a_lone_peer_that_looks_for_nobody() {
        let local = "127.0.0.1:7".parse().expect("adresse");
        let config = zenoh_config(
            Protocol::Udp,
            Endpoint::Listen(local),
            BatchSize(crate::DEFAULT_PAYLOAD.0),
            &[],
        )
        .expect("réglages");
        for (key, value) in [
            ("mode", r#""peer""#),
            ("scouting/multicast/enabled", "false"),
            ("scouting/gossip/enabled", "false"),
            ("connect/endpoints", "[]"),
            (
                "transport/link/tx/queue/congestion_control/drop/wait_before_drop",
                "2000000",
            ),
        ] {
            assert_eq!(config.get_json(key).expect(key), value, "{key}");
        }
    }

    /// Sous un délai : une boucle qui ne finit pas échoue au lieu de bloquer.
    fn within_five_seconds(future: impl Future<Output = ()>) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("runtime");
        runtime
            .block_on(async { tokio::time::timeout(Duration::from_secs(5), future).await })
            .expect("la publication ne s'est pas arrêtée");
    }

    #[test]
    fn a_destroyed_link_abandons_the_frames_still_queued() {
        let (queue, mut to_publish) = mpsc::channel(4);
        for frame in 0..4 {
            queue.try_send(vec![frame]).expect("place");
        }
        drop(queue);
        let closing = AtomicBool::new(false);
        let mut published = Vec::new();
        within_five_seconds(publish_until(&mut to_publish, &closing, |frame| {
            published.push(frame);
            // La destruction arrive pendant la deuxième publication.
            closing.store(published.len() == 2, Ordering::Relaxed);
            std::future::ready(())
        }));
        assert_eq!(published, [vec![0], vec![1]]);
    }

    #[test]
    fn destruction_ends_an_idle_publication_and_a_held_one() {
        // File vide, puis publication retenue au moment de la destruction.
        for (queued, expected) in [(0, 0), (2, 1)] {
            let (queue, mut to_publish) = mpsc::channel(2);
            for frame in 0..queued {
                queue.try_send(vec![frame]).expect("place");
            }
            let closing = Arc::new(AtomicBool::new(false));
            let published = Arc::new(AtomicU64::new(0));
            let (stop, count) = (Arc::clone(&closing), Arc::clone(&published));
            within_five_seconds(async move {
                let publication = tokio::spawn(async move {
                    publish_until(&mut to_publish, &stop, |_| {
                        count.fetch_add(1, Ordering::Relaxed);
                        tokio::time::sleep(Duration::from_millis(50))
                    })
                    .await;
                });
                tokio::task::yield_now().await;
                closing.store(true, Ordering::Relaxed);
                drop(queue);
                publication.await.expect("publication");
            });
            assert_eq!(published.load(Ordering::Relaxed), expected, "{queued}");
        }
    }

    #[test]
    fn an_open_that_does_not_answer_in_time_says_so() {
        let (ready, opening) = blocking::sync_channel(1);
        assert!(matches!(
            opened(&opening, Duration::ZERO),
            Err(OpenError::Timeout)
        ));
        ready.send(Ok(())).expect("place");
        assert!(opened(&opening, Duration::ZERO).is_ok());
        drop(ready);
        assert!(matches!(
            opened(&opening, Duration::ZERO),
            Err(OpenError::Session)
        ));
    }
}
