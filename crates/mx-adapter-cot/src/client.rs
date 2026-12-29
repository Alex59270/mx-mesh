//! Le fil du client : connexion, lecture, reconnexion et arrêt.

mod config;
mod link;
mod presentation;

use std::io::{self, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection};

pub use config::{ClientIdentity, ConfigError, CotClientConfig};

use self::link::{failure, is_pause, negotiate, Link, Timer, TlsLink};
use self::presentation::{wall_millis, Presentation};
use crate::backoff::Backoff;
use crate::output::Subscription;
use crate::{ConnectionId, CotInput, CotStream, PublicationCounts, Refusal, StreamError};

/// Où en est la connexion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ConnectionState {
    /// Résolution du nom et connexion TCP.
    #[default]
    Connecting,
    /// Négociation TLS.
    Negotiating,
    Connected,
    /// Entre deux essais.
    Waiting,
}

/// Pourquoi une connexion ou un essai a pris fin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ClientFailure {
    /// Résolution du nom ou connexion TCP.
    #[error("connexion impossible : {0:?}")]
    Connect(io::ErrorKind),
    #[error("négociation TLS trop longue")]
    HandshakeTimeout,
    #[error("certificat serveur d'une autorité inconnue")]
    UnknownAuthority,
    #[error("certificat serveur expiré")]
    Expired,
    #[error("certificat serveur d'un autre nom")]
    WrongName,
    /// Toute autre raison : pas encore valide, mauvais usage, signature fausse…
    #[error("certificat serveur refusé")]
    BadCertificate,
    /// Le serveur met fin à la session par une alerte, par exemple s'il refuse le certificat
    /// client ou son absence.
    #[error("alerte TLS du serveur")]
    ServerAlert,
    #[error("échange TLS invalide")]
    Tls,
    /// Avec ou sans `close_notify`.
    #[error("connexion fermée par le serveur")]
    Closed,
    /// Aucune donnée déchiffrée pendant le délai de silence : le client a fermé la connexion.
    #[error("aucune donnée pendant le délai de silence")]
    Silent,
    #[error("erreur réseau : {0:?}")]
    Io(io::ErrorKind),
    /// Le client a fermé la connexion.
    #[error("flux refusé : {0}")]
    Stream(StreamError),
}

/// État d'un [`CotClient`] et compteurs, depuis son démarrage sauf mention contraire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ClientStatus {
    pub state: ConnectionState,
    /// Négociations TLS réussies. En TLS 1.3, un serveur qui refuse le certificat client ne le
    /// dit qu'après : une telle connexion est comptée.
    pub connections: u64,
    /// Observations offertes à la file, celles qu'elle a perdues, pleine, comprises (voir
    /// [`crate::Refusals::queue_full`]).
    pub events: u64,
    /// Comme [`ClientStatus::events`], remis à 0 à chaque passage à
    /// [`ConnectionState::Connected`] : à 0 dans cet état, aucun événement lisible n'a été reçu
    /// sur cette connexion. Un message de service TAK (`t-x-…`), que l'adaptateur écarte ensuite,
    /// compte : il prouve que la réception est ouverte. Un événement refusé à la lecture ne compte
    /// pas ici, mais dans [`ClientStatus::rejected_events`], qui n'est pas remis à 0. Hors de cet
    /// état, garde le compte de la dernière connexion.
    pub events_since_connected: u64,
    /// Événements refusés à la lecture, la connexion restant ouverte.
    pub rejected_events: u64,
    /// Essais ratés et connexions finies, hors arrêt demandé.
    pub failures: u64,
    /// La dernière de ces fins, gardée après la reconnexion.
    pub last_failure: Option<ClientFailure>,
    /// Ce que la publication a fait ; à zéro sans [`CotClientConfig::with_publication`].
    pub publication: PublicationCounts,
}

/// Octets lus à la fois.
const BUFFER: usize = 16 * 1024;

/// Délai d'une connexion TCP, pour chaque adresse résolue.
const CONNECT: Duration = Duration::from_secs(10);

/// Au plus entre deux regards sur l'arrêt.
const WAKE: Duration = Duration::from_millis(250);

/// Seul [`CotClient::start`] doit créer le fil, avec TLS. Le bloc ci-dessous montre seulement
/// qu'on ne peut pas écrire cet appel d'ici : même `spawn_shared` publique, il échouerait encore,
/// faute de types inférables. La liste des fonctions publiques est surveillée par le test
/// `only_the_expected_functions_of_the_client_are_public` de `tests/config.rs`.
///
/// ```compile_fail
/// let _ = mx_adapter_cot::CotClient::spawn_shared::<std::net::TcpStream>;
/// ```
#[cfg(doctest)]
struct NoPlaintext;

/// Ce que le fil et son propriétaire se partagent.
#[derive(Debug, Default)]
struct Shared {
    status: Mutex<ClientStatus>,
    stop: AtomicBool,
    publication: Option<Subscription>,
}

impl Shared {
    fn status(&self) -> MutexGuard<'_, ClientStatus> {
        // Aucune section verrouillée n'appelle de code de l'hôte : l'état reste cohérent.
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
}

struct SystemTimer(Instant);

impl Timer for SystemTimer {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    fn sleep(&self, duration: Duration) {
        thread::sleep(duration);
    }
}

/// Client TLS d'un serveur CoT, dans son propre fil : règles dans la section « Client » du crate.
/// Le lâcher l'arrête.
#[derive(Debug)]
pub struct CotClient {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl CotClient {
    /// Démarre le fil, qui offre à `input` les observations reçues et, sur réglage, publie vers
    /// le serveur.
    ///
    /// `Ok` ne dit rien de la connexion : elle se suit par [`CotClient::status`].
    ///
    /// # Errors
    ///
    /// Si le fil ne peut pas être créé.
    pub fn start(config: CotClientConfig, input: CotInput) -> io::Result<Self> {
        let connector = tls_connector(
            config.address,
            config.server_name,
            config.tls,
            config.presentation,
        );
        let timer = SystemTimer(Instant::now());
        // Dès maintenant, pour que les compteurs couvrent ce qui est publié avant la première
        // connexion, qui refait la file depuis les objets présents.
        let publication = config
            .publication
            .map(|output| output.subscribe(config.connection.clone()));
        let shared = Shared {
            publication,
            ..Shared::default()
        };
        Self::spawn_shared(
            shared,
            connector,
            config.connection,
            input,
            timer,
            config.silence,
        )
    }

    #[cfg(test)]
    fn spawn<L: Link>(
        connector: impl FnMut(&Shared) -> Result<L, ClientFailure> + Send + 'static,
        connection: ConnectionId,
        input: CotInput,
        timer: impl Timer + Send + 'static,
        silence: Duration,
    ) -> io::Result<Self> {
        Self::spawn_shared(
            Shared::default(),
            connector,
            connection,
            input,
            timer,
            silence,
        )
    }

    fn spawn_shared<L: Link>(
        shared: Shared,
        connector: impl FnMut(&Shared) -> Result<L, ClientFailure> + Send + 'static,
        connection: ConnectionId,
        input: CotInput,
        timer: impl Timer + Send + 'static,
        silence: Duration,
    ) -> io::Result<Self> {
        let shared = Arc::new(shared);
        let thread_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("mx-cot-client".into())
            .spawn(move || {
                run(
                    &thread_shared,
                    connector,
                    &connection,
                    &input,
                    &timer,
                    silence,
                );
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// Arrête le client et attend la fin de son fil, comme le `Drop` : sans attendre la fin
    /// d'une connexion, d'une négociation ni d'une attente entre essais.
    ///
    /// La résolution de nom et la connexion TCP ne s'interrompent pas : un fil auxiliaire peut
    /// leur survivre, le temps de la résolution puis de 10 s au plus par adresse, et il ferme
    /// alors la connexion obtenue.
    pub fn stop(self) {
        drop(self);
    }

    #[must_use]
    pub fn status(&self) -> ClientStatus {
        let mut status = *self.shared.status();
        if let Some(publication) = &self.shared.publication {
            status.publication = publication.counts();
        }
        status
    }
}

impl Drop for CotClient {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            // Le fil ne panique pas : rien à faire de son résultat.
            let _ = thread.join();
        }
    }
}

fn tls_connector(
    address: String,
    server_name: ServerName<'static>,
    config: Arc<ClientConfig>,
    presentation: Option<Presentation>,
) -> impl FnMut(&Shared) -> Result<TlsLink<TcpStream>, ClientFailure> + Send + 'static {
    move |shared| {
        let target = address.clone();
        let mut socket = interruptible(shared, move || connect(&target))
            .and_then(|socket| {
                socket.set_read_timeout(Some(WAKE))?;
                socket.set_write_timeout(Some(WAKE))?;
                Ok(socket)
            })
            .map_err(|error| ClientFailure::Connect(error.kind()))?;
        shared.status().state = ConnectionState::Negotiating;
        let mut tls = ClientConnection::new(Arc::clone(&config), server_name.clone())
            .map_err(|_| ClientFailure::Tls)?;
        let timer = SystemTimer(Instant::now());
        negotiate(&mut tls, &mut socket, &timer, || shared.stopping())?;
        // Après la négociation, donc vers un serveur vérifié : mis dans le tampon TLS, que la
        // liaison écrit sans que la réception attende son départ.
        if let Some(presentation) = &presentation {
            let event = presentation.event(wall_millis(SystemTime::now()));
            tls.writer()
                .write_all(event.as_bytes())
                .map_err(|error| ClientFailure::Io(error.kind()))?;
        }
        let link = TlsLink::new(tls, socket);
        Ok(if shared.publication.is_some() {
            link.publishing()
        } else {
            link
        })
    }
}

/// Fait `operation`, qui ne s'interrompt pas, sans que l'arrêt l'attende.
fn interruptible<T: Send + 'static>(
    shared: &Shared,
    operation: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("mx-cot-connect".into())
        .spawn(move || {
            // Personne n'attend plus : le résultat, et sa connexion, sont fermés ici.
            let _ = sender.send(operation());
        })?;
    while !shared.stopping() {
        match receiver.recv_timeout(WAKE) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err(io::ErrorKind::Other.into()),
        }
    }
    Err(io::ErrorKind::Interrupted.into())
}

/// La première adresse de `address` qui répond.
fn connect(address: &str) -> io::Result<TcpStream> {
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for resolved in address.to_socket_addrs()? {
        match TcpStream::connect_timeout(&resolved, CONNECT) {
            Ok(socket) => return Ok(socket),
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// Le fil : une connexion après l'autre, jusqu'à l'arrêt.
fn run<L: Link>(
    shared: &Shared,
    mut connector: impl FnMut(&Shared) -> Result<L, ClientFailure>,
    connection: &ConnectionId,
    input: &CotInput,
    timer: &impl Timer,
    silence: Duration,
) {
    let mut backoff = Backoff::new();
    while !shared.stopping() {
        shared.status().state = ConnectionState::Connecting;
        let failure = match connector(shared) {
            Ok(link) => {
                let mut status = shared.status();
                status.state = ConnectionState::Connected;
                status.events_since_connected = 0;
                status.connections = status.connections.saturating_add(1);
                drop(status);
                if let Some(publication) = &shared.publication {
                    publication.connected(timer.wall());
                }
                read(
                    shared,
                    link,
                    connection,
                    input,
                    &mut backoff,
                    timer,
                    silence,
                )
            }
            Err(failure) => Some(failure),
        };
        let Some(failure) = failure.filter(|_| !shared.stopping()) else {
            return;
        };
        let mut status = shared.status();
        status.state = ConnectionState::Waiting;
        status.failures = status.failures.saturating_add(1);
        status.last_failure = Some(failure);
        drop(status);
        // Un serveur calme n'envoie rien : le silence seul ne justifie pas d'espacer les essais.
        if failure == ClientFailure::Silent {
            backoff.reset();
        }
        wait(shared, timer, backoff.delay());
    }
}

/// Attend `delay`, en regardant l'arrêt toutes les [`WAKE`] au plus.
fn wait(shared: &Shared, timer: &impl Timer, delay: Duration) {
    let deadline = timer.now().saturating_add(delay);
    while !shared.stopping() {
        let left = deadline.saturating_sub(timer.now());
        if left.is_zero() {
            return;
        }
        timer.sleep(left.min(WAKE));
    }
}

/// Lit une connexion jusqu'à sa fin, avec un [`CotStream`] neuf, `silence` au plus sans donnée
/// déchiffrée. `None` : arrêt demandé.
fn read(
    shared: &Shared,
    mut link: impl Link,
    connection: &ConnectionId,
    input: &CotInput,
    backoff: &mut Backoff,
    timer: &impl Timer,
    silence: Duration,
) -> Option<ClientFailure> {
    let mut stream = CotStream::new(connection.clone());
    let mut buffer = vec![0; BUFFER];
    let mut deadline = timer.now().saturating_add(silence);
    // L'événement publié qui n'est pas encore parti en entier.
    let mut writing = false;
    while !shared.stopping() {
        // Un événement à la fois : le suivant quand le précédent est parti.
        if let Some(publication) = &shared.publication {
            if !writing && link.is_idle() {
                if let Some(event) = publication.next(timer.wall()) {
                    if let Err(error) = link.queue(event.as_bytes()) {
                        return Some(ClientFailure::Io(error.kind()));
                    }
                    writing = true;
                }
            }
        }
        link.at(timer.now());
        let read = link.read(&mut buffer);
        if let Some(publication) = &shared.publication {
            if writing && link.is_idle() {
                publication.sent();
                writing = false;
            }
        }
        let bytes = match read {
            Ok(0) => return Some(ClientFailure::Closed),
            Ok(read) => buffer.get(..read).unwrap_or_default(),
            // Une liaison morte ne se voit qu'ainsi : sans fin ni erreur, des pauses sans fin.
            Err(error) if is_pause(&error) => {
                if timer.now() >= deadline {
                    return Some(ClientFailure::Silent);
                }
                continue;
            }
            Err(error) => return Some(failure(&error)),
        };
        deadline = timer.now().saturating_add(silence);
        for item in stream.push(bytes) {
            match item {
                Ok(observation) => {
                    backoff.reset();
                    // Avant la file : même refusé ou perdu, le serveur l'a.
                    if let Some(publication) = &shared.publication {
                        publication.received(&observation, timer.wall());
                    }
                    // Une file pleine est comptée par `input`.
                    let _ = input.offer(observation);
                    let mut status = shared.status();
                    status.events = status.events.saturating_add(1);
                    status.events_since_connected = status.events_since_connected.saturating_add(1);
                }
                Err(Refusal::Event(_)) => {
                    let mut status = shared.status();
                    status.rejected_events = status.rejected_events.saturating_add(1);
                }
                Err(Refusal::Stream(error)) => return Some(ClientFailure::Stream(error)),
            }
        }
    }
    None
}

#[cfg(test)]
#[expect(
    dead_code,
    reason = "certificats partagés avec les tests d'intégration"
)]
#[path = "../tests/common/pki.rs"]
mod pki;
#[cfg(test)]
mod tests;
