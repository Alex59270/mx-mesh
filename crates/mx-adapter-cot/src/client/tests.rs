//! La boucle du fil, avec un connecteur en clair et une horloge factice : rien n'attend.

use std::cell::{Cell, RefCell};
use std::io::{self, Cursor, Read};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use mx_core::UnixMillis;
use mx_ports::Adapter;
use mx_store_mem::MemStore;
use rustls::ServerConnection;

use super::link::TlsLink;
use super::pki::SERVER_NAME;
use super::*;
use crate::{CotAdapter, CotLimits, EntityArea};

impl Link for Cursor<Vec<u8>> {}
impl Link for Faulty {}
impl Link for Endless {}
impl Link for Quiet<'_> {}

/// Horloge que seuls les sommeils avancent.
#[derive(Default)]
struct FakeTimer(Cell<Duration>);

impl Timer for FakeTimer {
    fn now(&self) -> Duration {
        self.0.get()
    }

    fn sleep(&self, duration: Duration) {
        assert!(duration <= Duration::from_millis(250), "{duration:?}");
        assert!(!duration.is_zero());
        self.0.set(self.0.get() + duration);
    }
}

fn input() -> CotInput {
    let area = EntityArea::new("t1", "c42").expect("espace");
    CotAdapter::new(
        area,
        || UnixMillis(0),
        CotLimits::default(),
        &MemStore::new(),
    )
    .expect("adaptateur")
    .input()
}

const EVENT: &[u8] = b"<event version=\"2.0\" uid=\"a\" type=\"a-f\" \
    time=\"2023-11-14T22:13:20Z\" stale=\"2023-11-14T23:13:20Z\">\
    <point lat=\"45\" lon=\"5\"/></event>";

/// Un délai de silence qu'aucun de ces tests n'atteint.
const FAR: Duration = Duration::from_secs(3_600);

/// Ce que donne un essai, en clair : ce chemin n'existe que dans les tests.
enum Attempt {
    Absent,
    Fails(ClientFailure),
    /// Envoie puis ferme la connexion.
    Sends(Vec<u8>),
    /// Établit la connexion puis se tait jusqu'au délai de silence.
    Mute,
}

/// Joue `attempts` puis arrête. Rend les secondes attendues avant chaque essai après le premier,
/// et l'état final.
fn play(attempts: Vec<Attempt>) -> (Vec<u64>, ClientStatus) {
    let shared = Shared::default();
    let timer = FakeTimer::default();
    let mut starts = Vec::new();
    let mut attempts = attempts.into_iter();
    let connector = |shared: &Shared| {
        starts.push(timer.now());
        let attempt = attempts.next().expect("un essai de trop");
        if attempts.len() == 0 {
            shared.stop.store(true, Ordering::SeqCst);
        }
        match attempt {
            Attempt::Absent => Err(ClientFailure::Connect(io::ErrorKind::ConnectionRefused)),
            Attempt::Fails(failure) => Err(failure),
            Attempt::Sends(bytes) => Ok(Faulty(None, Cursor::new(bytes))),
            Attempt::Mute => Ok(Faulty(
                Some(io::ErrorKind::WouldBlock),
                Cursor::new(Vec::new()),
            )),
        }
    };
    let connection = ConnectionId::new("tak").expect("connexion");
    // Délai nul : la première pause le dépasse, sans que l'horloge avance.
    let silence = Duration::ZERO;
    run(&shared, connector, &connection, &input(), &timer, silence);
    let waits = starts
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).as_secs())
        .collect();
    let status = *shared.status();
    (waits, status)
}

#[test]
fn an_absent_server_is_tried_again_after_a_growing_and_capped_delay() {
    let (waits, status) = play((0..10).map(|_| Attempt::Absent).collect());
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
    // Le dernier essai, interrompu par l'arrêt, n'est pas compté.
    assert_eq!(status.failures, 9);
    assert_eq!(
        status.last_failure,
        Some(ClientFailure::Connect(io::ErrorKind::ConnectionRefused))
    );
    assert_eq!(status.state, ConnectionState::Connecting);
}

#[test]
fn only_a_valid_event_brings_the_delay_back_to_1_s() {
    let (waits, status) = play(vec![
        Attempt::Absent,
        Attempt::Absent,
        // Le serveur accepte puis coupe.
        Attempt::Sends(Vec::new()),
        // Un événement refusé ne prouve rien.
        Attempt::Sends(b"<event/>".to_vec()),
        Attempt::Sends(EVENT.to_vec()),
        Attempt::Absent,
        Attempt::Absent,
    ]);
    assert_eq!(waits, [1, 2, 4, 8, 1, 2]);
    assert_eq!(
        (status.connections, status.events, status.rejected_events),
        (3, 1, 1)
    );
}

#[test]
fn a_cut_by_silence_alone_is_tried_again_after_1_s_every_time() {
    let (waits, status) = play((0..11).map(|_| Attempt::Mute).collect());
    assert_eq!(waits, [1; 10]);
    assert_eq!(status.failures, 10);
    assert_eq!(status.last_failure, Some(ClientFailure::Silent));
}

#[test]
fn an_unreachable_server_after_a_silence_is_waited_for_longer_each_time() {
    let mut attempts = vec![Attempt::Mute];
    attempts.extend((0..8).map(|_| Attempt::Absent));
    let (waits, _) = play(attempts);
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
}

#[test]
fn a_silence_after_failures_brings_the_delay_back_to_1_s() {
    let (waits, _) = play(vec![
        Attempt::Absent,
        Attempt::Absent,
        Attempt::Absent,
        Attempt::Mute,
        Attempt::Absent,
        Attempt::Absent,
    ]);
    assert_eq!(waits, [1, 2, 4, 1, 2]);
}

#[test]
fn an_end_that_is_not_silence_and_read_no_event_is_waited_for_longer_each_time() {
    let ends: [fn() -> Attempt; 3] = [
        // Fermée par le serveur sans événement lu.
        || Attempt::Sends(Vec::new()),
        || Attempt::Fails(ClientFailure::HandshakeTimeout),
        || Attempt::Fails(ClientFailure::UnknownAuthority),
    ];
    for end in ends {
        let (waits, _) = play((0..9).map(|_| end()).collect());
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
    }
}

#[test]
fn what_was_received_on_the_current_connection_starts_again_at_each_one() {
    // Un message de service prouve autant que la réception est ouverte.
    let service = String::from_utf8_lossy(EVENT).replace("a-f", "t-x-c-t");
    for (mut attempts, since) in [
        (vec![Attempt::Sends(Vec::new())], 0),
        // Un événement refusé à la lecture n'y compte pas.
        (vec![Attempt::Sends(b"<event/>".to_vec())], 0),
        (vec![Attempt::Sends(EVENT.repeat(2))], 2),
        (vec![Attempt::Sends(service.into_bytes())], 1),
        (
            vec![Attempt::Sends(EVENT.to_vec()), Attempt::Sends(Vec::new())],
            0,
        ),
        // Un essai raté n'est pas une connexion : la dernière garde son compte.
        (vec![Attempt::Sends(EVENT.to_vec()), Attempt::Absent], 1),
    ] {
        // Le dernier essai demande l'arrêt : il n'est pas lu.
        attempts.push(Attempt::Absent);
        let (_, status) = play(attempts);
        assert_eq!(status.events_since_connected, since);
    }
}

/// Une lecture qui échoue une fois de `kind`, puis la suite.
struct Faulty(Option<io::ErrorKind>, Cursor<Vec<u8>>);

impl Read for Faulty {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.0.take() {
            Some(kind) => Err(kind.into()),
            None => self.1.read(buffer),
        }
    }
}

#[test]
fn a_read_pause_keeps_the_connection_and_a_read_error_ends_it() {
    for (kind, events, failure) in [
        (io::ErrorKind::WouldBlock, 1, ClientFailure::Closed),
        (io::ErrorKind::TimedOut, 1, ClientFailure::Closed),
        (io::ErrorKind::Interrupted, 1, ClientFailure::Closed),
        (io::ErrorKind::UnexpectedEof, 0, ClientFailure::Closed),
        (
            io::ErrorKind::ConnectionReset,
            0,
            ClientFailure::Io(io::ErrorKind::ConnectionReset),
        ),
    ] {
        let shared = Shared::default();
        let connection = ConnectionId::new("tak").expect("connexion");
        let link = Faulty(Some(kind), Cursor::new(EVENT.to_vec()));
        assert_eq!(
            read(
                &shared,
                link,
                &connection,
                &input(),
                &mut Backoff::new(),
                &FakeTimer::default(),
                FAR
            ),
            Some(failure),
            "{kind:?}"
        );
        assert_eq!(shared.status().events, events, "{kind:?}");
    }
}

/// Au-delà, le test échoue.
const LIMIT: Duration = Duration::from_secs(10);

/// Horloge arrêtée qui dort vraiment : une attente n'y finit que par l'arrêt.
struct FrozenTimer;

impl Timer for FrozenTimer {
    fn now(&self) -> Duration {
        Duration::ZERO
    }

    fn sleep(&self, duration: Duration) {
        thread::sleep(duration);
    }
}

fn wait_until(done: impl Fn() -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !done() {
        assert!(Instant::now() < deadline, "état jamais atteint");
        thread::sleep(Duration::from_millis(5));
    }
}

fn client(
    connector: impl FnMut(&Shared) -> Result<Cursor<Vec<u8>>, ClientFailure> + Send + 'static,
) -> CotClient {
    let connection = ConnectionId::new("tak").expect("connexion");
    CotClient::spawn(connector, connection, input(), FrozenTimer, FAR).expect("fil")
}

/// Le fil possède le connecteur : `alive` n'est rendu que quand il est fini.
fn assert_stops_and_ends(client: CotClient, alive: &Arc<()>) {
    let (done, stopped) = mpsc::channel();
    let started = Instant::now();
    // Dans un fil à part : un arrêt cassé fait échouer le test au lieu de le figer.
    thread::spawn(move || {
        drop(client);
        let _ = done.send(());
    });
    stopped.recv_timeout(LIMIT).expect("l'arrêt ne revient pas");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(Arc::strong_count(alive), 1, "le fil tourne encore");
}

#[test]
fn a_stop_during_a_connection_attempt_does_not_wait_for_it() {
    let alive = Arc::new(());
    let held = Arc::clone(&alive);
    let started = Arc::new(AtomicBool::new(false));
    let entered = Arc::clone(&started);
    let (release, blocked) = mpsc::channel::<()>();
    let mut blocked = Some(blocked);
    let client = client(move |shared| {
        let _held = &held;
        let entered = Arc::clone(&entered);
        let blocked = blocked.take().expect("un seul essai");
        interruptible(shared, move || {
            entered.store(true, Ordering::SeqCst);
            // Une connexion qui ne répond pas, bornée pour le test.
            let _ = blocked.recv_timeout(LIMIT);
            Err::<Cursor<Vec<u8>>, _>(io::ErrorKind::TimedOut.into())
        })
        .map_err(|error| ClientFailure::Connect(error.kind()))
    });
    wait_until(|| started.load(Ordering::SeqCst));
    assert_stops_and_ends(client, &alive);
    drop(release);
}

#[test]
fn a_stop_during_the_wait_ends_the_thread() {
    let alive = Arc::new(());
    let held = Arc::clone(&alive);
    let client = client(move |_| {
        let _held = &held;
        Err(ClientFailure::Connect(io::ErrorKind::ConnectionRefused))
    });
    wait_until(|| client.status().state == ConnectionState::Waiting);
    assert_stops_and_ends(client, &alive);
}

#[test]
fn what_the_blocking_operation_gives_is_returned() {
    let shared = Shared::default();
    assert_eq!(interruptible(&shared, || Ok(7)).ok(), Some(7));
    let refused = interruptible(&shared, || {
        Err::<u8, _>(io::ErrorKind::ConnectionRefused.into())
    });
    assert_eq!(
        refused.expect_err("refus").kind(),
        io::ErrorKind::ConnectionRefused
    );
}

/// Le même événement en boucle, jusqu'à la limite du test.
struct Endless(usize, Instant);

impl Read for Endless {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if Instant::now() >= self.1 {
            return Ok(0);
        }
        let length = buffer.len().min(EVENT.len() - self.0);
        buffer[..length].copy_from_slice(&EVENT[self.0..self.0 + length]);
        self.0 = (self.0 + length) % EVENT.len();
        Ok(length)
    }
}

#[test]
fn a_stop_ends_the_thread_while_the_server_keeps_sending() {
    let alive = Arc::new(());
    let held = Arc::clone(&alive);
    let connection = ConnectionId::new("tak").expect("connexion");
    let connector = move |_: &Shared| {
        let _held = &held;
        Ok::<_, ClientFailure>(Endless(0, Instant::now() + LIMIT))
    };
    let client = CotClient::spawn(connector, connection, input(), FrozenTimer, FAR).expect("fil");
    wait_until(|| client.status().events > 1_000);
    assert_stops_and_ends(client, &alive);
}

#[test]
fn a_blocking_operation_that_dies_is_an_error_and_not_an_endless_wait() {
    let (done, result) = mpsc::channel();
    thread::spawn(move || {
        let died = interruptible::<u8>(&Shared::default(), || panic!("panique voulue"));
        let _ = done.send(died.map_err(|error| error.kind()));
    });
    assert_eq!(
        result.recv_timeout(LIMIT).expect("attente sans fin"),
        Err(io::ErrorKind::Other)
    );
}

/// Une liaison dont chaque lecture dure une seconde et expire, sauf celle de rang `byte`, qui
/// rend un octet.
struct Quiet<'a> {
    timer: &'a FakeTimer,
    reads: &'a Cell<u64>,
    byte: Option<u64>,
}

impl Read for Quiet<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reads.set(self.reads.get() + 1);
        assert!(
            self.reads.get() <= 100,
            "la liaison muette n'est pas fermée"
        );
        self.timer.sleep_read();
        if self.byte == Some(self.reads.get()) {
            // Un blanc : aucun événement.
            buffer[0] = b' ';
            return Ok(1);
        }
        Err(io::ErrorKind::WouldBlock.into())
    }
}

impl FakeTimer {
    fn sleep_read(&self) {
        self.0.set(self.0.get() + Duration::from_secs(1));
    }
}

#[test]
fn a_dead_link_ends_at_the_silence_limit_and_is_tried_again() {
    for limit in [1, 10] {
        let shared = Shared::default();
        let timer = FakeTimer::default();
        let reads = Cell::new(0);
        let mut starts = Vec::new();
        let connector = |shared: &Shared| {
            starts.push(timer.now().as_secs());
            if starts.len() == 2 {
                shared.stop.store(true, Ordering::SeqCst);
            }
            assert!(starts.len() <= 2, "un essai de trop");
            Ok(Quiet {
                timer: &timer,
                reads: &reads,
                byte: None,
            })
        };
        let connection = ConnectionId::new("tak").expect("connexion");
        let silence = Duration::from_secs(limit);
        run(&shared, connector, &connection, &input(), &timer, silence);
        // Une lecture de moins et le délai n'est pas atteint ; puis 1 s d'attente.
        assert_eq!((reads.get(), starts), (limit, vec![0, limit + 1]));
        let status = *shared.status();
        assert_eq!(status.failures, 1);
        assert_eq!(status.last_failure, Some(ClientFailure::Silent));
    }
}

#[test]
fn a_byte_received_just_before_the_limit_starts_the_silence_again() {
    let timer = FakeTimer::default();
    let reads = Cell::new(0);
    let link = Quiet {
        timer: &timer,
        reads: &reads,
        byte: Some(9),
    };
    let connection = ConnectionId::new("tak").expect("connexion");
    let failure = read(
        &Shared::default(),
        link,
        &connection,
        &input(),
        &mut Backoff::new(),
        &timer,
        Duration::from_secs(10),
    );
    assert_eq!(failure, Some(ClientFailure::Silent));
    assert_eq!(reads.get(), 19);
}

#[test]
fn the_silence_limit_is_5_minutes_unless_set() {
    let authority = pki::Authority::new().cert_pem();
    let connection = ConnectionId::new("tak").expect("connexion");
    let config = CotClientConfig::new("tak.test:1", "tak.test", &authority, None, connection)
        .expect("configuration");
    assert_eq!(config.silence, Duration::from_secs(300));
    let set = config.with_silence_limit(Duration::from_nanos(1));
    assert_eq!(set.expect("délai").silence, Duration::from_nanos(1));
}

/// Une liaison muette qui met deux lectures à écrire un événement, ou refuse de le prendre.
struct Slowly {
    queued: Arc<Mutex<Vec<usize>>>,
    /// Lectures avant que ce qui attend soit parti.
    pending: usize,
    refuses: bool,
    reads: usize,
    status: Arc<Shared>,
    /// Compte « publiés » vu à chaque lecture.
    published: Arc<Mutex<Vec<u64>>>,
}

impl Read for Slowly {
    fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
        let publication = self.status.publication.as_ref().expect("publication");
        let published = publication.counts().published;
        self.published.lock().expect("liste").push(published);
        self.reads += 1;
        self.pending = self.pending.saturating_sub(1);
        if self.reads == 6 {
            return Ok(0);
        }
        Err(io::ErrorKind::WouldBlock.into())
    }
}

impl Link for Slowly {
    fn is_idle(&self) -> bool {
        self.pending == 0
    }

    fn queue(&mut self, event: &[u8]) -> io::Result<()> {
        if self.refuses {
            return Err(io::ErrorKind::WriteZero.into());
        }
        assert_eq!(self.pending, 0, "deux événements à la fois");
        self.queued.lock().expect("liste").push(event.len());
        self.pending = 2;
        Ok(())
    }
}

/// Joue une connexion où deux objets attendent, et rend les événements mis en file et le compte
/// « publiés » à chaque lecture.
fn write_slowly(refuses: bool) -> (Option<ClientFailure>, usize, Vec<u64>) {
    let area = EntityArea::new("t1", "c42").expect("espace");
    let mut adapter = CotAdapter::new(
        area.clone(),
        || UnixMillis(0),
        CotLimits::default(),
        &MemStore::new(),
    )
    .expect("adaptateur");
    let connection = ConnectionId::new("tak").expect("connexion");
    let shared = Arc::new(Shared {
        publication: Some(adapter.output().subscribe(connection.clone())),
        ..Shared::default()
    });
    for uid in ["a", "b"] {
        let event = String::from_utf8_lossy(EVENT)
            .replace("uid=\"a\"", &format!("uid=\"{uid}\""))
            .replace("2023-11-14T23:13:20Z", "2099-01-01T00:00:00Z");
        let mut observation = CotStream::new(ConnectionId::new("autre").expect("connexion"))
            .push(event.as_bytes())
            .remove(0)
            .expect("observation");
        observation.cot_type = crate::CotType::new("a-f").expect("type");
        adapter.publish(mx_ports::EntityUpdate {
            entity: area.entity(&observation.uid).expect("nom"),
            hlc: mx_core::Hlc::from_raw(1),
            value: observation.encode().expect("contenu"),
        });
    }
    shared
        .publication
        .as_ref()
        .expect("publication")
        .connected(wall_millis(SystemTime::now()));
    let queued = Arc::new(Mutex::new(Vec::new()));
    let published = Arc::new(Mutex::new(Vec::new()));
    let link = Slowly {
        queued: Arc::clone(&queued),
        pending: 0,
        refuses,
        reads: 0,
        status: Arc::clone(&shared),
        published: Arc::clone(&published),
    };
    let failure = read(
        &shared,
        link,
        &connection,
        &input(),
        &mut Backoff::new(),
        &FakeTimer::default(),
        FAR,
    );
    let queued = queued.lock().expect("liste").len();
    let published = published.lock().expect("liste").clone();
    (failure, queued, published)
}

#[test]
fn one_event_is_written_at_a_time_and_counted_once_gone() {
    let (failure, queued, published) = write_slowly(false);
    assert_eq!(failure, Some(ClientFailure::Closed));
    assert_eq!(queued, 2);
    // Compté après la deuxième lecture de chacun, pas à la mise en file.
    assert_eq!(published, [0, 0, 1, 1, 2, 2]);
}

#[test]
fn an_event_the_link_cannot_take_ends_the_connection() {
    let (failure, queued, published) = write_slowly(true);
    assert_eq!(failure, Some(ClientFailure::Io(io::ErrorKind::WriteZero)));
    assert_eq!((queued, published), (0, Vec::new()));
}

/// Un client qui publie vers un serveur que rien ne désigne.
fn publishing() -> Shared {
    let area = EntityArea::new("t1", "c42").expect("espace");
    let clock = || UnixMillis(0);
    let adapter =
        CotAdapter::new(area, clock, CotLimits::default(), &MemStore::new()).expect("adaptateur");
    let connection = ConnectionId::new("tak").expect("connexion");
    Shared {
        publication: Some(adapter.output().subscribe(connection)),
        ..Shared::default()
    }
}

/// La liaison que le connecteur du client rend face à un serveur local, et la session du serveur,
/// à garder ouverte.
fn connected(shared: &Shared) -> (TlsLink<TcpStream>, ServerConnection, TcpStream) {
    let authority = pki::Authority::new();
    let leaf = authority.server();
    #[expect(deprecated, reason = "`ring` seul est admis")]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(vec![leaf.der.clone()], leaf.key())
        .expect("certificat");
    let listener = TcpListener::bind("127.0.0.1:0").expect("écoute");
    let config = CotClientConfig::new(
        &listener.local_addr().expect("adresse").to_string(),
        SERVER_NAME,
        &authority.cert_pem(),
        None,
        ConnectionId::new("tak").expect("connexion"),
    )
    .expect("configuration");
    let accepted = thread::spawn(move || {
        let (mut socket, _) = listener.accept().expect("connexion");
        socket.set_read_timeout(Some(LIMIT)).expect("borne");
        let mut tls = ServerConnection::new(Arc::new(server)).expect("serveur");
        while tls.is_handshaking() {
            tls.complete_io(&mut socket).expect("négociation");
        }
        (tls, socket)
    });
    let mut connector = tls_connector(
        config.address,
        config.server_name,
        config.tls,
        config.presentation,
    );
    let link = connector(shared).expect("liaison");
    let (tls, socket) = accepted.join().expect("serveur");
    (link, tls, socket)
}

/// Vrai si le noyau a arrondi `wait` en `set`, au plus d'un de ses pas.
fn set_to(set: Option<Duration>, wait: u64) -> bool {
    let wait = Duration::from_millis(wait);
    set.is_some_and(|set| set >= wait && set < wait + Duration::from_millis(10))
}

/// Seule la lecture d'une session ouverte, au repos et avec publication, attend moins : la
/// négociation et le délai d'écriture gardent 250 ms.
#[test]
fn only_the_read_of_an_open_publishing_session_is_shortened() {
    for (shared, at_rest) in [(publishing(), 20), (Shared::default(), 250)] {
        let (mut link, _tls, _socket) = connected(&shared);
        // La négociation s'est faite avec ce délai de lecture.
        let read = link.socket.read_timeout().expect("délai");
        assert!(set_to(read, 250), "{read:?}");
        for _ in 0..3 {
            let pause = link.read(&mut [0_u8; 64]).expect_err("rien à lire");
            assert!(is_pause(&pause), "{pause}");
        }
        let read = link.socket.read_timeout().expect("délai");
        assert!(set_to(read, at_rest), "{at_rest} : {read:?}");
        let write = link.socket.write_timeout().expect("délai");
        assert!(set_to(write, 250), "{write:?}");
    }
}

/// Horloge qui note ses sommeils.
#[derive(Default)]
struct Sleeps(Cell<Duration>, RefCell<Vec<Duration>>);

impl Timer for Sleeps {
    fn now(&self) -> Duration {
        self.0.get()
    }

    fn sleep(&self, duration: Duration) {
        self.0.set(self.0.get() + duration);
        self.1.borrow_mut().push(duration);
    }
}

#[test]
fn a_publishing_client_wakes_every_250_ms_between_two_attempts() {
    let timer = Sleeps::default();
    wait(&publishing(), &timer, Duration::from_secs(1));
    assert_eq!(timer.1.into_inner(), [Duration::from_millis(250); 4]);
}

/// Les mises en sommeil du fil appelant, comptées par le noyau.
#[cfg(target_os = "linux")]
fn sleeps_of_this_thread() -> u64 {
    std::fs::read_to_string("/proc/thread-self/status")
        .expect("état du fil")
        .lines()
        .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))
        .and_then(|count| count.trim().parse().ok())
        .expect("compteur")
}

/// En une seconde de connexion sans réponse : 4 réveils à 250 ms, 50 à 20 ms.
#[cfg(target_os = "linux")]
#[test]
fn a_publishing_client_does_not_wake_more_often_while_connecting() {
    let shared = publishing();
    let before = sleeps_of_this_thread();
    interruptible(&shared, || {
        thread::sleep(Duration::from_secs(1));
        Ok(())
    })
    .expect("opération");
    let woken = sleeps_of_this_thread() - before;
    assert!(woken < 15, "{woken}");
}
