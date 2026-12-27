//! La boucle du fil, avec un connecteur en clair et une horloge factice : rien n'attend.

use std::cell::Cell;
use std::io::{self, Cursor, Read};
use std::sync::atomic::Ordering;
use std::time::Duration;

use mx_core::UnixMillis;
use mx_store_mem::MemStore;

use super::*;
use crate::{CotAdapter, CotLimits, EntityArea};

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

/// Ce que donne un essai, en clair : ce chemin n'existe que dans les tests.
enum Attempt {
    Absent,
    Sends(Vec<u8>),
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
            Attempt::Sends(bytes) => Ok(Cursor::new(bytes)),
        }
    };
    let connection = ConnectionId::new("tak").expect("connexion");
    run(&shared, connector, &connection, &input(), &timer);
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

/// Une lecture qui échoue une fois de `kind`, puis la suite.
struct Faulty(Option<io::ErrorKind>, Cursor<&'static [u8]>);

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
        let link = Faulty(Some(kind), Cursor::new(EVENT));
        assert_eq!(
            read(&shared, link, &connection, &input(), &mut Backoff::new()),
            Some(failure),
            "{kind:?}"
        );
        assert_eq!(shared.status().events, events, "{kind:?}");
    }
}
