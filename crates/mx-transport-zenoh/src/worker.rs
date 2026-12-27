//! Le thread et le runtime de l'adaptateur : seul endroit où la session Zenoh est appelée.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc as blocking, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use mx_ports::TransportError;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{self, Receiver, Sender};
use tokio::sync::Semaphore;
use zenoh::qos::{CongestionControl, Priority, Reliability};
use zenoh::sample::Locality;

use crate::{Endpoint, LinkConfig, LinkStats, OpenError, UdpPayload};

const OPEN_TIMEOUT: Duration = Duration::from_secs(15);

const THREAD_NAME: &str = "mx-zenoh";

/// Plus grand message reçu que Zenoh réassemble, pour borner la mémoire de la file de réception.
const MAX_MESSAGE: usize = 65_536;

#[derive(Debug, Default)]
struct Dropped {
    outbound: AtomicU64,
    inbound: AtomicU64,
}

#[derive(Debug)]
pub(crate) struct Worker {
    outbound: Sender<Vec<u8>>,
    inbound: Receiver<Vec<u8>>,
    dropped: Arc<Dropped>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub(crate) fn start(config: &LinkConfig, payload: UdpPayload) -> Result<Self, OpenError> {
        let zenoh = zenoh_config(config.endpoint, payload)?;
        let key = config.key.as_str().to_owned();
        let depth = config.queue_frames.get().min(Semaphore::MAX_PERMITS);
        let (outbound, to_publish) = mpsc::channel(depth);
        let (received, inbound) = mpsc::channel(depth);
        let (ready, opened) = blocking::sync_channel(1);
        let dropped = Arc::new(Dropped::default());
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name(THREAD_NAME)
            .enable_time()
            .build()
            .map_err(OpenError::Runtime)?;
        let counters = Arc::clone(&dropped);
        let thread = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                runtime.block_on(run(zenoh, key, to_publish, received, counters, ready));
            })
            .map_err(OpenError::Runtime)?;
        match opened.recv_timeout(OPEN_TIMEOUT) {
            Ok(true) => Ok(Self {
                outbound,
                inbound,
                dropped,
                thread: Some(thread),
            }),
            _ => Err(OpenError::Session),
        }
    }

    pub(crate) fn offer(&self, frame: Vec<u8>) -> Result<(), TransportError> {
        offer(&self.outbound, frame, &self.dropped.outbound)
    }

    pub(crate) fn take(&mut self) -> Option<Vec<u8>> {
        self.inbound.try_recv().ok()
    }

    pub(crate) fn stats(&self) -> LinkStats {
        LinkStats {
            dropped_outbound: self.dropped.outbound.load(Ordering::Relaxed),
            dropped_inbound: self.dropped.inbound.load(Ordering::Relaxed),
        }
    }
}

impl Drop for Worker {
    /// La file d'émission fermée, le thread ferme la session (Zenoh borne cette fermeture) puis
    /// rend son runtime.
    fn drop(&mut self) {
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

fn zenoh_config(endpoint: Endpoint, payload: UdpPayload) -> Result<zenoh::Config, OpenError> {
    let (listen, connect) = match endpoint {
        Endpoint::Listen(local) => (format!(r#"["udp/{local}"]"#), "[]".to_owned()),
        Endpoint::Connect(remote) => ("[]".to_owned(), format!(r#"["udp/{remote}"]"#)),
    };
    let payload = payload.0.to_string();
    let max_message = MAX_MESSAGE.to_string();
    let mut config = zenoh::Config::default();
    for (key, value) in [
        ("mode", r#""peer""#),
        ("scouting/multicast/enabled", "false"),
        ("scouting/gossip/enabled", "false"),
        ("timestamping/enabled", "false"),
        ("listen/endpoints", listen.as_str()),
        ("connect/endpoints", connect.as_str()),
        ("transport/unicast/max_sessions", "1"),
        ("transport/link/tx/batch_size", payload.as_str()),
        ("transport/link/rx/max_message_size", max_message.as_str()),
    ] {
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
    dropped: Arc<Dropped>,
    ready: blocking::SyncSender<bool>,
) {
    let Ok(session) = zenoh::open(config).await else {
        let _ = ready.send(false);
        return;
    };
    // `Remote` des deux côtés : un nœud ne se rend pas ses propres trames.
    let subscriber = session
        .declare_subscriber(key.clone())
        .allowed_origin(Locality::Remote)
        .callback(move |sample| {
            let frame = sample.payload().to_bytes().into_owned();
            if let Err(TrySendError::Full(_)) = received.try_send(frame) {
                dropped.inbound.fetch_add(1, Ordering::Relaxed);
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
        let _ = ready.send(true);
        while let Some(frame) = to_publish.recv().await {
            // « Au mieux » : un échec de publication perd la trame, comme le réseau.
            let _ = publisher.put(frame).await;
        }
    } else {
        let _ = ready.send(false);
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
        let config =
            zenoh_config(Endpoint::Listen(local), crate::DEFAULT_PAYLOAD).expect("réglages");
        for (key, value) in [
            ("mode", r#""peer""#),
            ("scouting/multicast/enabled", "false"),
            ("scouting/gossip/enabled", "false"),
            ("connect/endpoints", "[]"),
        ] {
            assert_eq!(config.get_json(key).expect(key), value, "{key}");
        }
    }
}
