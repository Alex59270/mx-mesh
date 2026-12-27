//! Client TLS d'un serveur CoT.

mod config;
mod link;

use std::io::{self, Read};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection};

pub use config::{ClientIdentity, ConfigError, CotClientConfig};

use self::link::{failure, is_pause, negotiate, Timer, TlsLink};
use crate::{ConnectionId, CotInput, CotStream, StreamError};

/// Où en est la connexion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ConnectionState {
    #[default]
    Connecting,
    Negotiating,
    Connected,
    Waiting,
}

/// Pourquoi une connexion ou un essai a pris fin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ClientFailure {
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
    #[error("certificat serveur refusé")]
    BadCertificate,
    #[error("alerte TLS du serveur")]
    ServerAlert,
    #[error("échange TLS invalide")]
    Tls,
    #[error("connexion fermée par le serveur")]
    Closed,
    #[error("erreur réseau : {0:?}")]
    Io(io::ErrorKind),
    #[error("flux refusé : {0}")]
    Stream(StreamError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ClientStatus {
    pub state: ConnectionState,
    pub connections: u64,
    pub events: u64,
    pub rejected_events: u64,
    pub failures: u64,
    pub last_failure: Option<ClientFailure>,
}

/// Octets lus à la fois.
const BUFFER: usize = 16 * 1024;

/// Délai d'une connexion TCP, pour chaque adresse résolue.
const CONNECT: Duration = Duration::from_secs(10);

/// Ce que le fil et son propriétaire se partagent.
#[derive(Debug, Default)]
struct Shared {
    status: Mutex<ClientStatus>,
}

impl Shared {
    fn status(&self) -> MutexGuard<'_, ClientStatus> {
        // Aucune section verrouillée n'appelle de code de l'hôte : l'état reste cohérent.
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct SystemTimer(Instant);

impl Timer for SystemTimer {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

#[derive(Debug)]
pub struct CotClient {
    shared: Arc<Shared>,
}

impl CotClient {
    /// # Errors
    ///
    /// Si le fil ne peut pas être créé.
    pub fn start(config: CotClientConfig, input: CotInput) -> io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let thread_shared = Arc::clone(&shared);
        let connector = tls_connector(config.address, config.server_name, config.tls);
        let connection = config.connection;
        thread::Builder::new()
            .name("mx-cot-client".into())
            .spawn(move || run(&thread_shared, connector, &connection, &input))?;
        Ok(Self { shared })
    }

    #[must_use]
    pub fn status(&self) -> ClientStatus {
        *self.shared.status()
    }
}

fn tls_connector(
    address: String,
    server_name: ServerName<'static>,
    config: Arc<ClientConfig>,
) -> impl FnMut(&Shared) -> Result<TlsLink<TcpStream>, ClientFailure> + Send + 'static {
    move |shared| {
        let mut socket = connect(&address).map_err(|error| ClientFailure::Connect(error.kind()))?;
        shared.status().state = ConnectionState::Negotiating;
        let mut tls = ClientConnection::new(Arc::clone(&config), server_name.clone())
            .map_err(|_| ClientFailure::Tls)?;
        negotiate(&mut tls, &mut socket, &SystemTimer(Instant::now()))?;
        Ok(TlsLink { tls, socket })
    }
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

/// Le fil : une connexion, puis sa lecture.
fn run<L: Read>(
    shared: &Shared,
    mut connector: impl FnMut(&Shared) -> Result<L, ClientFailure>,
    connection: &ConnectionId,
    input: &CotInput,
) {
    let failure = match connector(shared) {
        Ok(link) => {
            let mut status = shared.status();
            status.state = ConnectionState::Connected;
            status.connections = status.connections.saturating_add(1);
            drop(status);
            read(shared, link, connection, input)
        }
        Err(failure) => failure,
    };
    let mut status = shared.status();
    status.failures = status.failures.saturating_add(1);
    status.last_failure = Some(failure);
}

/// Lit une connexion jusqu'à sa fin.
fn read(
    shared: &Shared,
    mut link: impl Read,
    connection: &ConnectionId,
    input: &CotInput,
) -> ClientFailure {
    let mut stream = CotStream::new(connection.clone());
    let mut buffer = vec![0; BUFFER];
    loop {
        let bytes = match link.read(&mut buffer) {
            Ok(0) => return ClientFailure::Closed,
            Ok(read) => buffer.get(..read).unwrap_or_default(),
            Err(error) if is_pause(&error) => continue,
            Err(error) => return failure(&error),
        };
        for item in stream.push(bytes) {
            if let Ok(observation) = item {
                // Une file pleine est comptée par `input`.
                let _ = input.offer(observation);
                let mut status = shared.status();
                status.events = status.events.saturating_add(1);
            }
        }
    }
}
