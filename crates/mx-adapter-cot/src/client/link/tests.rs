use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mx_core::UnixMillis;
use mx_store_mem::MemStore;
use rustls::{ClientConnection, ServerConnection};

use super::*;
use crate::{
    ClientFailure, ConnectionId, ConnectionState, CotAdapter, CotClient, CotClientConfig,
    CotLimits, EntityArea,
};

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
    TlsLink::new(tls, socket)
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
    drop(TlsLink::new(tls, socket));
    assert_eq!(writes.get(), 1);
}

/// Un serveur qui ne lit plus : la socket ne prend que `room` octets, 7 à la fois au plus, puis
/// ses écritures expirent. Toutes sont comptées.
struct Deaf {
    memory: Memory,
    room: usize,
    writes: usize,
    waits: Vec<Duration>,
}

impl Read for Deaf {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.memory.read(buffer)
    }
}

impl Write for Deaf {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writes += 1;
        assert!(self.writes <= 1_000, "boucle sans fin");
        let taken = bytes.len().min(self.room).min(7);
        if taken == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.room -= taken;
        self.memory.write(&bytes[..taken])
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Ce que le client doit envoyer après la négociation.
const PENDING: &[u8] = b"<event uid=\"presentation\"></event>";

/// Une session négociée dont [`PENDING`] attend, face à un serveur qui ne lit plus.
fn deaf() -> TlsLink<Deaf> {
    let (mut tls, memory) = pair();
    let mut socket = Deaf {
        memory,
        room: usize::MAX,
        writes: 0,
        waits: Vec::new(),
    };
    negotiate(&mut tls, &mut socket, &&FakeTimer::default(), || false).expect("négociation");
    while socket.memory.server.is_handshaking() {
        tls.write_tls(&mut socket).expect("fin de négociation");
    }
    (socket.room, socket.writes) = (0, 0);
    tls.writer().write_all(PENDING).expect("clair");
    TlsLink::new(tls, socket)
}

/// Fait arriver `count` enregistrements, un par lecture de la socket.
fn burst(server: &mut Memory, count: usize) {
    for index in 0..count {
        let text = format!("<event{index}/>");
        server
            .server
            .writer()
            .write_all(text.as_bytes())
            .expect("clair");
        let mut record = Vec::new();
        while server.server.wants_write() {
            server.server.write_tls(&mut record).expect("record");
        }
        server.script.push_back(Some(record));
    }
}

/// Le clair que le serveur a reçu depuis le dernier appel.
fn received(server: &mut ServerConnection) -> Vec<u8> {
    let mut clear = Vec::new();
    // Finit par `WouldBlock` : la session reste ouverte.
    let _ = server.reader().read_to_end(&mut clear);
    clear
}

#[test]
fn a_server_that_does_not_read_is_still_read_and_written_to_once_per_pause() {
    let mut link = deaf();
    let mut buffer = [0_u8; 64];
    burst(&mut link.socket.memory, 5);
    for index in 0..5 {
        let read = link.read(&mut buffer).expect("clair");
        assert_eq!(&buffer[..read], format!("<event{index}/>").as_bytes());
    }
    assert_eq!(link.socket.writes, 1);
    // Chaque pause de lecture donne un nouvel essai, et un seul.
    for writes in 2..=4 {
        assert_eq!(kind(link.read(&mut buffer)), io::ErrorKind::WouldBlock);
        assert_eq!(link.socket.writes, writes);
    }
    // La socket reprend une partie, puis le reste : l'événement arrive entier, une fois.
    link.socket.room = 10;
    assert_eq!(kind(link.read(&mut buffer)), io::ErrorKind::WouldBlock);
    assert_eq!(received(&mut link.socket.memory.server), b"");
    link.socket.room = usize::MAX;
    // Une écriture de 7 octets par lecture : sept pour ce qui reste de l'enregistrement.
    for _ in 0..7 {
        assert_eq!(kind(link.read(&mut buffer)), io::ErrorKind::WouldBlock);
    }
    assert_eq!(received(&mut link.socket.memory.server), PENDING);
    // Plus rien à écrire.
    let writes = link.socket.writes;
    assert_eq!(kind(link.read(&mut buffer)), io::ErrorKind::WouldBlock);
    assert_eq!(link.socket.writes, writes);
    // La socket n'est plus tenue pour bloquée : ce qui attend part sans attendre de pause.
    link.tls.writer().write_all(PENDING).expect("clair");
    burst(&mut link.socket.memory, 1);
    let writes = link.socket.writes;
    assert_eq!(link.read(&mut buffer).expect("clair"), "<event0/>".len());
    assert_eq!(link.socket.writes, writes + 1);
    for _ in 0..7 {
        assert_eq!(kind(link.read(&mut buffer)), io::ErrorKind::WouldBlock);
    }
    assert_eq!(received(&mut link.socket.memory.server), PENDING);
}

#[test]
fn the_close_notify_behind_a_pending_event_is_still_tried_once() {
    let (mut tls, mut memory) = pair();
    negotiate(&mut tls, &mut memory, &&FakeTimer::default(), || false).expect("négociation");
    tls.writer().write_all(PENDING).expect("clair");
    let writes = std::rc::Rc::new(Cell::new(0));
    drop(TlsLink::new(tls, Counting(writes.clone())));
    assert_eq!(writes.get(), 1);
}

/// Une socket rompue en écriture, muette en lecture.
struct Broken;

impl Read for Broken {
    fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::WouldBlock.into())
    }
}

impl Write for Broken {
    fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_write_error_ends_the_session() {
    let (mut tls, mut memory) = pair();
    negotiate(&mut tls, &mut memory, &&FakeTimer::default(), || false).expect("négociation");
    tls.writer().write_all(PENDING).expect("clair");
    let mut link = TlsLink::new(tls, Broken);
    let error = link.read(&mut [0_u8; 64]).expect_err("rupture");
    assert_eq!(
        failure(&error),
        ClientFailure::Io(io::ErrorKind::BrokenPipe)
    );
}

/// La liaison, dont les pauses de lecture durent, comme celles d'une socket.
struct Slow(TlsLink<Deaf>);

impl Read for Slow {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.socket.memory.reads = 0;
        let read = self.0.read(buffer);
        if read.is_err() {
            // Remis à 0 à chaque pause : la borne de `Deaf` ne vise qu'une boucle sans pause.
            self.0.socket.writes = 0;
            std::thread::sleep(Duration::from_millis(20));
        }
        read
    }
}

struct Sleeping(Instant);

impl Timer for Sleeping {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

#[test]
fn a_client_whose_server_does_not_read_still_receives_and_stops_promptly() {
    const LIMIT: Duration = Duration::from_secs(10);
    const EVENT: &[u8] = b"<event version=\"2.0\" uid=\"a\" type=\"a-f\" \
        time=\"2023-11-14T22:13:20Z\" stale=\"2023-11-14T23:13:20Z\">\
        <point lat=\"45\" lon=\"5\"/></event>";
    let mut link = deaf();
    let server = &mut link.socket.memory;
    server.server.writer().write_all(EVENT).expect("clair");
    let area = EntityArea::new("t1", "c42").expect("espace");
    let input = CotAdapter::new(
        area,
        || UnixMillis(0),
        CotLimits::default(),
        &MemStore::new(),
    )
    .expect("adaptateur")
    .input();
    let connection = ConnectionId::new("tak").expect("connexion");
    let mut link = Some(Slow(link));
    let connector = move |_: &_| link.take().ok_or(ClientFailure::Closed);
    let client = CotClient::spawn(
        connector,
        connection,
        input,
        Sleeping(Instant::now()),
        LIMIT,
    )
    .expect("fil");
    let deadline = Instant::now() + LIMIT;
    while client.status().events == 0 {
        assert!(Instant::now() < deadline, "rien n'est reçu");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(client.status().state, ConnectionState::Connected);
    let (done, stopped) = std::sync::mpsc::channel();
    // Dans un fil à part : un arrêt cassé fait échouer le test au lieu de le figer.
    std::thread::spawn(move || {
        client.stop();
        let _ = done.send(());
    });
    stopped
        .recv_timeout(Duration::from_secs(2))
        .expect("l'arrêt ne revient pas");
}

impl Socket for Memory {}

impl Socket for Counting {}

impl Socket for Broken {}

impl Socket for Deaf {
    fn wait_at_most(&mut self, wait: Duration) {
        self.waits.push(wait);
    }
}

impl Link for Slow {}

/// Une socket qui reçoit mais ne peut plus écrire.
struct ReadOnly(Memory);

impl Read for ReadOnly {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

impl Write for ReadOnly {
    fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Socket for ReadOnly {}

#[test]
fn a_write_that_fails_right_after_a_read_gives_what_was_read_first() {
    for length in [1, 64] {
        let (mut tls, mut memory) = pair();
        negotiate(&mut tls, &mut memory, &&FakeTimer::default(), || false).expect("négociation");
        burst(&mut memory, 1);
        tls.writer().write_all(PENDING).expect("clair");
        let mut link = TlsLink::new(tls, ReadOnly(memory));
        let mut buffer = vec![0_u8; length];
        let mut clear = Vec::new();
        let error = loop {
            match link.read(&mut buffer) {
                Ok(read) => clear.extend_from_slice(&buffer[..read]),
                Err(error) => break error,
            }
            assert!(clear.len() <= 64, "lecture sans fin");
        };
        assert_eq!(clear, b"<event0/>");
        assert_eq!(
            failure(&error),
            ClientFailure::Io(io::ErrorKind::BrokenPipe)
        );
    }
}

/// Une socket qui prend 7 octets à la fois : une seule écriture par lecture de la socket, donc
/// au plus un délai d'écriture.
#[test]
fn each_read_of_the_socket_writes_it_once_at_most() {
    let mut link = deaf();
    let mut buffer = [0_u8; 64];
    link.socket.room = usize::MAX;
    burst(&mut link.socket.memory, 1);
    assert_eq!(link.read(&mut buffer).expect("clair"), "<event0/>".len());
    assert_eq!(link.socket.writes, 1);
    for writes in 2..=4 {
        assert_eq!(kind(link.read(&mut buffer)), io::ErrorKind::WouldBlock);
        assert_eq!(link.socket.writes, writes);
    }
}

#[test]
fn a_stalled_write_is_tried_again_after_one_second_without_a_read_pause() {
    let mut link = deaf();
    let mut buffer = [0_u8; 64];
    let mut read_at = |link: &mut TlsLink<Deaf>, millis: u64| {
        link.at(Duration::from_millis(millis));
        burst(&mut link.socket.memory, 1);
        assert_eq!(link.read(&mut buffer).expect("clair"), "<event0/>".len());
        link.socket.writes
    };
    assert_eq!(read_at(&mut link, 5_000), 1);
    assert_eq!(read_at(&mut link, 5_999), 1);
    assert_eq!(read_at(&mut link, 6_000), 2);
    assert_eq!(read_at(&mut link, 6_999), 2);
    assert_eq!(read_at(&mut link, 7_000), 3);
}

#[test]
fn an_event_queued_is_written_and_the_link_says_when_it_is_gone() {
    let mut link = negotiated();
    let mut buffer = [0_u8; 64];
    assert_eq!(kind(link.read(&mut buffer)), io::ErrorKind::WouldBlock);
    assert!(link.is_idle());
    link.queue(PENDING).expect("file");
    assert!(!link.is_idle());
    assert_eq!(kind(link.read(&mut buffer)), io::ErrorKind::WouldBlock);
    assert!(link.is_idle());
    assert_eq!(received(&mut link.socket.server), PENDING);
}

/// Tant qu'il reste à écrire à une socket qui prend, la lecture n'attend presque pas.
#[test]
fn the_socket_is_waited_on_briefly_while_something_can_be_written() {
    const BRIEF: Duration = Duration::from_millis(1);
    const WAKE: Duration = Duration::from_millis(250);
    let mut link = deaf();
    let mut buffer = [0_u8; 64];
    let mut wait = |link: &mut TlsLink<Deaf>| {
        link.socket.waits.clear();
        assert_eq!(kind(link.read(&mut buffer)), io::ErrorKind::WouldBlock);
        link.socket.waits.clone()
    };
    link.socket.room = usize::MAX;
    assert_eq!(wait(&mut link), [BRIEF]);
    // Écrit à moitié, par morceaux de 7 : la socket ne prend pas tout, elle n'est plus pressée.
    assert_eq!(wait(&mut link), [WAKE]);
}

/// Les attentes de lecture que `link` demande à sa socket en une lecture sans rien à recevoir.
fn waits(link: &mut TlsLink<Deaf>) -> Vec<Duration> {
    link.socket.waits.clear();
    assert_eq!(kind(link.read(&mut [0_u8; 64])), io::ErrorKind::WouldBlock);
    link.socket.waits.clone()
}

/// Laisse partir ce qui attend, par écritures de 7 octets.
fn drain(link: &mut TlsLink<Deaf>) {
    link.socket.room = usize::MAX;
    for _ in 0..20 {
        if link.is_idle() {
            return;
        }
        waits(link);
    }
    panic!("rien ne part");
}

#[test]
fn a_publishing_link_waits_20_ms_only_when_nothing_is_to_be_written() {
    let mut link = deaf().publishing();
    // La socket prend : une écriture est possible.
    link.socket.room = usize::MAX;
    assert_eq!(waits(&mut link), [Duration::from_millis(1)]);
    // Elle n'a pas tout pris : l'attente reste celle d'un client qui ne publie pas, et la cadence
    // des essais vers un serveur qui ne lit pas avec elle.
    assert_eq!(waits(&mut link), [Duration::from_millis(250)]);
    link.socket.room = 0;
    assert_eq!(waits(&mut link), [Duration::from_millis(250)]);
    drain(&mut link);
    assert_eq!(waits(&mut link), [Duration::from_millis(20)]);
}

#[test]
fn a_link_without_publication_still_waits_250_ms_at_rest() {
    let mut link = deaf();
    drain(&mut link);
    assert_eq!(waits(&mut link), [Duration::from_millis(250)]);
}

#[test]
fn a_write_that_takes_nothing_after_the_handshake_ends_the_session() {
    let (mut tls, mut memory) = pair();
    negotiate(&mut tls, &mut memory, &&FakeTimer::default(), || false).expect("négociation");
    tls.writer().write_all(PENDING).expect("clair");
    let writes = std::rc::Rc::new(Cell::new(0));
    let mut link = TlsLink::new(tls, Counting(writes));
    let error = link.read(&mut [0_u8; 64]).expect_err("rien n'est pris");
    assert_eq!(failure(&error), ClientFailure::Io(io::ErrorKind::WriteZero));
}
