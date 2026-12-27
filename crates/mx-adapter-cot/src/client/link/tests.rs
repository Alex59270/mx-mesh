use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::Arc;
use std::time::Duration;

use rustls::{ClientConnection, ServerConnection};

use super::*;
use crate::{ClientFailure, ConnectionId, CotClientConfig};

use super::super::pki::{Authority, SERVER_NAME};

/// Horloge que seul le test avance.
#[derive(Default)]
struct FakeTimer(Cell<u64>);

impl Timer for &FakeTimer {
    fn now(&self) -> Duration {
        Duration::from_secs(self.0.get())
    }

    fn sleep(&self, _duration: Duration) {
        panic!("la négociation ne dort pas");
    }
}

/// Au-delà de `calls` appels, la boucle qui les fait ne s'arrête pas : le test échoue au lieu de
/// se figer, l'horloge factice n'avançant pas seule.
fn bounded(calls: &mut usize) {
    *calls += 1;
    assert!(*calls <= 100, "boucle sans fin");
}

/// Socket en mémoire face à un vrai serveur TLS. `script` passe avant le serveur : des octets,
/// ou `None` pour une lecture qui expire.
struct Memory {
    server: ServerConnection,
    pending: VecDeque<u8>,
    script: VecDeque<Option<Vec<u8>>>,
    reads: usize,
    /// Le TCP est fermé, sans `close_notify`.
    closed: bool,
}

impl Read for Memory {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        bounded(&mut self.reads);
        if self.closed {
            return Ok(0);
        }
        match self.script.pop_front() {
            Some(None) => return Err(io::ErrorKind::WouldBlock.into()),
            Some(Some(bytes)) => self.pending.extend(bytes),
            None => {}
        }
        if self.pending.is_empty() {
            let mut records = Vec::new();
            while self.server.wants_write() {
                self.server.write_tls(&mut records)?;
            }
            self.pending.extend(records);
        }
        if self.pending.is_empty() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.pending.read(buffer)
    }
}

impl Write for Memory {
    fn write(&mut self, mut bytes: &[u8]) -> io::Result<usize> {
        let written = bytes.len();
        while !bytes.is_empty() {
            self.server.read_tls(&mut bytes)?;
            self.server
                .process_new_packets()
                .map_err(io::Error::other)?;
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Une session cliente neuve et le serveur en face.
fn pair() -> (ClientConnection, Memory) {
    let authority = Authority::new();
    let leaf = authority.server();
    #[expect(deprecated, reason = "`ring` seul est admis")]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(vec![leaf.der.clone()], leaf.key())
        .expect("certificat");
    let config = CotClientConfig::new(
        "tak.test:8089",
        SERVER_NAME,
        &authority.cert_pem(),
        None,
        ConnectionId::new("tak").expect("connexion"),
    )
    .expect("configuration");
    let client = ClientConnection::new(config.tls, config.server_name).expect("client");
    let memory = Memory {
        server: ServerConnection::new(Arc::new(server)).expect("serveur"),
        pending: VecDeque::new(),
        script: VecDeque::new(),
        reads: 0,
        closed: false,
    };
    (client, memory)
}

fn negotiated() -> TlsLink<Memory> {
    let (mut tls, mut socket) = pair();
    negotiate(&mut tls, &mut socket, &&FakeTimer::default(), || false).expect("négociation");
    while socket.server.is_handshaking() {
        tls.write_tls(&mut socket).expect("fin de négociation");
    }
    TlsLink { tls, socket }
}

fn kind(read: io::Result<usize>) -> io::ErrorKind {
    read.expect_err("rien à lire encore").kind()
}

#[test]
fn a_record_split_by_a_read_timeout_loses_nothing() {
    let mut link = negotiated();
    let mut buffer = [0_u8; 64];
    // Vide les tickets de session que TLS 1.3 envoie après la négociation.
    assert_eq!(kind(link.read(&mut buffer)), io::ErrorKind::WouldBlock);
    link.socket
        .server
        .writer()
        .write_all(b"<event/>")
        .expect("clair");
    let mut record = Vec::new();
    link.socket.server.write_tls(&mut record).expect("record");
    let rest = record.split_off(record.len() / 2);
    link.socket.script = VecDeque::from([Some(record), None, Some(rest)]);
    for _ in 0..2 {
        assert_eq!(kind(link.read(&mut buffer)), io::ErrorKind::WouldBlock);
    }
    assert_eq!(link.read(&mut buffer).expect("clair"), 8);
    assert_eq!(&buffer[..8], b"<event/>");
}

/// Un serveur qui envoie un octet par seconde d'un grand enregistrement.
struct Trickle<'a> {
    timer: &'a FakeTimer,
    reads: usize,
}

impl Read for Trickle<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // En-tête d'un enregistrement de négociation de 16 Kio.
        const HEADER: [u8; 5] = [0x16, 0x03, 0x03, 0x40, 0x00];
        buffer[0] = HEADER.get(self.reads).copied().unwrap_or(0);
        self.reads += 1;
        assert!(self.reads <= 100, "la négociation n'est pas bornée");
        self.timer.0.set(self.timer.0.get() + 1);
        Ok(1)
    }
}

impl Write for Trickle<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_handshake_fed_one_byte_at_a_time_ends_after_10_s() {
    let timer = FakeTimer::default();
    let (mut tls, _) = pair();
    let mut socket = Trickle {
        timer: &timer,
        reads: 0,
    };
    assert_eq!(
        negotiate(&mut tls, &mut socket, &&timer, || false),
        Err(ClientFailure::HandshakeTimeout)
    );
    assert_eq!(socket.reads, 10);
}

#[test]
fn a_stop_ends_a_handshake_still_being_fed() {
    let timer = FakeTimer::default();
    let (mut tls, _) = pair();
    let mut socket = Trickle {
        timer: &timer,
        reads: 0,
    };
    // Le temps avance d'une seconde à chaque lecture.
    let failure = negotiate(&mut tls, &mut socket, &&timer, || timer.0.get() >= 3);
    assert_eq!(failure, Err(ClientFailure::Io(io::ErrorKind::Interrupted)));
    assert_eq!(socket.reads, 3);
}

/// Un serveur qui ferme dès la première lecture.
#[derive(Default)]
struct Hangup(usize);

impl Read for Hangup {
    fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
        bounded(&mut self.0);
        Ok(0)
    }
}

impl Write for Hangup {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_connection_closed_during_the_handshake_is_not_waited_for() {
    let (mut tls, _) = pair();
    let failure = negotiate(
        &mut tls,
        &mut Hangup::default(),
        &&FakeTimer::default(),
        || false,
    );
    assert_eq!(failure, Err(ClientFailure::Closed));
}

/// Une socket qui n'accepte plus rien.
#[derive(Default)]
struct Full(usize);

impl Read for Full {
    fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::WouldBlock.into())
    }
}

impl Write for Full {
    fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
        bounded(&mut self.0);
        Ok(0)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_write_that_takes_nothing_ends_the_handshake() {
    let (mut tls, _) = pair();
    let failure = negotiate(
        &mut tls,
        &mut Full::default(),
        &&FakeTimer::default(),
        || false,
    );
    assert_eq!(failure, Err(ClientFailure::Io(io::ErrorKind::WriteZero)));
}

#[test]
fn a_tcp_end_without_close_notify_ends_the_session() {
    let mut link = negotiated();
    link.socket.closed = true;
    let mut buffer = [0_u8; 64];
    let error = link.read(&mut buffer).expect_err("fin");
    assert_eq!(failure(&error), ClientFailure::Closed);
}

/// Compte les écritures, sans rien prendre.
struct Counting(std::rc::Rc<Cell<usize>>);

impl Read for Counting {
    fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::WouldBlock.into())
    }
}

impl Write for Counting {
    fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
        self.0.set(self.0.get() + 1);
        assert!(self.0.get() <= 100, "boucle sans fin");
        Ok(0)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_close_notify_is_tried_once_on_a_socket_that_takes_nothing() {
    let (mut tls, mut memory) = pair();
    negotiate(&mut tls, &mut memory, &&FakeTimer::default(), || false).expect("négociation");
    let writes = std::rc::Rc::new(Cell::new(0));
    let socket = Counting(writes.clone());
    drop(TlsLink { tls, socket });
    assert_eq!(writes.get(), 1);
}
