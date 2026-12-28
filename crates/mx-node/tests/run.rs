//! La boucle, sur un transport, un stockage et des horloges injectés.

#![cfg(target_os = "linux")]

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[path = "common/peer.rs"]
mod peer;
#[path = "common/wire.rs"]
mod wire;

use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use common::{key, rights_text, signed, signer, trial, write, ADMIN, NODE_A, NODE_B};
use matrix::mx_core::{Hlc, Millis, NodeId, Operation, Priority, UnixMillis};
use matrix::mx_crypto::{open, seal};
use matrix::ports::{Destination, Frame, LocalWrite, Store, Transport, TransportError};
use matrix::HostTime;
use mx_adapter_cot::{ConnectionId, CotObservation, CotType, Latitude, Longitude, Uid};
use mx_node::{boot_time, run, Assembled, Config, Host, Paths, Report};
use mx_store_mem::MemStore;
use peer::{peer, Failing};
use wire::{Queue, Wire};

/// 2023-11-14T22:13:20Z.
const START: u64 = 1_700_000_000_000;

type Running = Assembled<Wire, MemStore, fn() -> UnixMillis>;

fn clock() -> UnixMillis {
    UnixMillis(START)
}

/// Le nœud `a` d'un essai neuf, sur un transport en mémoire.
fn node_a(wire: Wire) -> Running {
    let config = Config::from_file(trial().join("a/node.toml")).expect("configuration");
    config
        .assemble(wire, MemStore::new(), NodeId(key(NODE_B).0), clock as _)
        .expect("assemblage")
}

fn wire() -> Wire {
    Wire {
        me: NodeId(key(NODE_A).0),
        inbox: Queue::default(),
        outbox: Queue::default(),
    }
}

/// Horloges virtuelles, que seule l'attente fait avancer. `script` voit chaque attente et dit
/// s'il faut arrêter.
struct Virtual<F> {
    elapsed: u64,
    waits: Vec<Duration>,
    stop: bool,
    reads: usize,
    /// Tours de boucle : un par demande d'arrêt.
    turns: usize,
    script: F,
}

impl<F: FnMut(&[Duration]) -> bool> Virtual<F> {
    fn new(script: F) -> Self {
        Self {
            elapsed: 0,
            waits: Vec::new(),
            stop: false,
            reads: 0,
            turns: 0,
            script,
        }
    }

    /// Une boucle qui n'attend jamais ne fige pas le test.
    fn bounded(&mut self) {
        self.reads += 1;
        assert!(self.reads < 100_000, "la boucle tourne sans attendre");
    }
}

impl<F: FnMut(&[Duration]) -> bool> Host for Virtual<F> {
    fn now(&mut self) -> HostTime {
        self.bounded();
        HostTime::new(UnixMillis(START + self.elapsed), Millis(self.elapsed))
    }

    fn stop_requested(&mut self) -> bool {
        self.bounded();
        self.turns += 1;
        self.stop
    }

    fn wait(&mut self, duration: Duration) {
        self.elapsed += u64::try_from(duration.as_millis()).expect("durée");
        self.waits.push(duration);
        self.stop = (self.script)(&self.waits);
    }
}

fn paths() -> Paths<'static> {
    Paths {
        config: Path::new("node.toml"),
        journal: Path::new("journal.redb"),
    }
}

/// Fait tourner `running` sous `host` et rend ce qui a été dit.
fn said(running: &mut Running, host: &mut impl Host) -> String {
    let mut report = Vec::new();
    run(
        &mut running.node,
        &running.output,
        || {},
        &paths(),
        host,
        &mut report,
    )
    .expect("boucle");
    String::from_utf8(report).expect("UTF-8")
}

#[test]
fn step_is_called_at_least_every_20_ms() {
    let mut running = node_a(wire());
    let mut host = Virtual::new(|waits: &[Duration]| waits.len() == 250);
    said(&mut running, &mut host);
    assert_eq!(host.waits, vec![Duration::from_millis(20); 250]);
}

#[test]
fn a_due_deadline_is_not_waited_for() {
    let link = wire();
    let (inbox, outbox) = (link.inbox.clone(), link.outbox.clone());
    // Trois pas sont nécessaires pour les lire : au plus 1 024 trames par pas.
    let stranger = (NodeId([9; 32]), Frame { bytes: vec![1] });
    inbox
        .borrow_mut()
        .extend(std::iter::repeat_n(stranger, 2_500));
    let mut running = node_a(link);
    let mut first = None;
    let mut host = Virtual::new(|_: &[Duration]| {
        first = Some((inbox.borrow().len(), outbox.borrow().len()));
        true
    });
    said(&mut running, &mut host);
    let (unread, sent) = first.expect("une attente");
    assert_eq!(unread, 0, "attente avec des trames à lire");
    assert!(sent > 0, "attente avant le premier pas");
}

fn observation(uid: &str, time: u64) -> CotObservation {
    CotObservation {
        uid: Uid::new(uid).expect("UID"),
        connection: ConnectionId::new("ailleurs").expect("connexion"),
        cot_type: CotType::new("a-f-G").expect("type"),
        time: UnixMillis(time),
        stale: UnixMillis(time + 3_600_000),
        lat: Latitude::from_e7(450_000_000).expect("latitude"),
        lon: Longitude::from_e7(50_000_000).expect("longitude"),
        hae: None,
        ce: None,
        le: None,
    }
}

/// Une observation offerte à l'arrêt du client est écrite par l'arrêt du nœud : deux fois
/// la même, la seconde est alors refusée.
#[test]
fn the_tak_client_stops_before_the_node() {
    let mut running = node_a(wire());
    let input = running.input.clone();
    let mut host = Virtual::new(|_: &[Duration]| true);
    run(
        &mut running.node,
        &running.output,
        || {
            for _ in 0..2 {
                input.offer(observation("dernier", START)).expect("file");
            }
        },
        &paths(),
        &mut host,
        &mut Vec::new(),
    )
    .expect("boucle");
    assert_eq!(running.input.refusals().not_newer, 1);
}

type Failed = Assembled<Wire, Failing, fn() -> UnixMillis>;

/// Le nœud `a`, dont le journal obéit à la valeur rendue.
fn failing_node_a() -> (Failed, Failing) {
    let store = Failing::default();
    let handle = Failing {
        inner: MemStore::new(),
        left: store.left.clone(),
    };
    let config = Config::from_file(trial().join("a/node.toml")).expect("configuration");
    let running = config
        .assemble(wire(), store, NodeId(key(NODE_B).0), clock as _)
        .expect("assemblage");
    (running, handle)
}

/// Panne pendant un pas, puis pendant les dernières écritures de l'arrêt.
#[test]
fn a_storage_failure_stops_the_loop_and_says_what_to_do() {
    for at_shutdown in [false, true] {
        let (mut running, store) = failing_node_a();
        let input = running.input.clone();
        let write = || {
            store.left.set(Some(0));
            input.offer(observation("perdu", START)).expect("file");
        };
        let mut stopped = 0;
        let mut host = Virtual::new(|_: &[Duration]| {
            if !at_shutdown {
                write();
            }
            at_shutdown
        });
        let failure = run(
            &mut running.node,
            &running.output,
            || {
                stopped += 1;
                if at_shutdown {
                    write();
                }
            },
            &paths(),
            &mut host,
            &mut Vec::new(),
        )
        .expect_err("panne")
        .to_string();
        assert_eq!(stopped, 1, "client TAK arrêté");
        assert_eq!(
            failure,
            "journal \"journal.redb\" : écriture impossible, nœud arrêté (erreur du moteur de stockage : disque \
             plein) ; libérer de la place ou réparer le disque, puis relancer mx-node"
        );
    }
}

/// Transport qui refuse toute trame.
struct Deaf;

impl Transport for Deaf {
    fn send(&mut self, _to: &Destination, _frame: Frame) -> Result<(), TransportError> {
        Err(TransportError::Unreachable)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        None
    }
}

/// Le nœud `a`, dont aucune trame ne part.
fn deaf_a() -> Assembled<Deaf, MemStore, fn() -> UnixMillis> {
    let config = Config::from_file(trial().join("a/node.toml")).expect("configuration");
    config
        .assemble(Deaf, MemStore::new(), NodeId(key(NODE_B).0), clock as _)
        .expect("assemblage")
}

/// L'envoi refusé de la trame d'ouverture du lien est dit, et la boucle continue jusqu'à l'arrêt.
#[test]
fn a_failed_send_is_shown() {
    let mut running = deaf_a();
    let mut host = Virtual::new(|waits: &[Duration]| waits.len() == 100);
    let mut report = Vec::new();
    run(
        &mut running.node,
        &running.output,
        || {},
        &paths(),
        &mut host,
        &mut report,
    )
    .expect("boucle");
    assert_eq!(
        String::from_utf8(report).expect("UTF-8"),
        "mx-node : trame non envoyée au voisin : destinataire injoignable ; vérifier \
         `link.remote` dans \"node.toml\" et le réseau\n\
         mx-node : arrêt demandé : client TAK puis nœud\nmx-node : arrêté\n"
    );
}

const STATE: &str = "/t1/c1/state/unit/a";

/// Sortie dont chaque écriture attend que `full` soit libre : un tube plein que personne ne lit.
#[derive(Clone, Default)]
struct Pipe {
    full: Arc<Mutex<()>>,
    said: Arc<Mutex<Vec<u8>>>,
    writes: Arc<AtomicUsize>,
}

impl Write for Pipe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        let _read = self.full.lock().expect("tube");
        self.said.lock().expect("lu").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_blocked_output_neither_stalls_the_loop_nor_the_stop() {
    let pipe = Pipe::default();
    let unread = Arc::clone(&pipe.full);
    let _held = unread.lock().expect("tube");
    let (end, ended) = mpsc::channel();
    thread::spawn(move || {
        let mut running = deaf_a();
        let mut report = Report::new(pipe);
        report.detach().expect("fil");
        let mut host = Virtual::new(|waits: &[Duration]| waits.len() == 2_000);
        run(
            &mut running.node,
            &running.output,
            || {},
            &paths(),
            &mut host,
            &mut report,
        )
        .expect("boucle");
        report.finish();
        end.send(host.waits.len()).expect("fin");
    });
    let waits = ended.recv_timeout(Duration::from_secs(10));
    assert_eq!(waits, Ok(2_000), "boucle ou arrêt figé");
}

/// Sortie qui refuse tout.
struct Closed;

impl Write for Closed {
    fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
}

/// Le démarrage en dépend : un avertissement n'est confirmé qu'une fois vraiment écrit.
#[test]
fn only_a_detached_report_hides_what_its_output_does() {
    let pipe = Pipe::default();
    let mut report = Report::new(pipe.clone());
    writeln!(report, "direct").expect("ligne");
    assert_eq!(*pipe.said.lock().expect("lu"), b"direct\n");
    let mut report = Report::new(Closed);
    assert!(writeln!(report, "perdue").is_err() && report.flush().is_err());
    report.detach().expect("fil");
    assert!(writeln!(report, "perdue").is_ok() && report.flush().is_ok());
    report.finish();
}

#[test]
fn the_end_waits_for_a_slow_output() {
    let pipe = Pipe::default();
    let full = Arc::clone(&pipe.full);
    let (locked, wait) = mpsc::channel();
    let slow = thread::spawn(move || {
        let _held = full.lock().expect("tube");
        locked.send(()).expect("pris");
        thread::sleep(Duration::from_millis(300));
    });
    wait.recv().expect("pris");
    let mut report = Report::new(pipe.clone());
    report.detach().expect("fil");
    writeln!(report, "dernière").expect("ligne");
    report.finish();
    assert_eq!(*pipe.said.lock().expect("lu"), "dernière\n".as_bytes());
    slow.join().expect("fil");
}

#[test]
fn lines_beyond_64_queued_are_lost_and_their_number_is_said_when_writing_resumes() {
    for beyond in [0, 1, 3] {
        let pipe = Pipe::default();
        let mut report = Report::new(io::BufWriter::new(pipe.clone()));
        report.detach().expect("fil");
        let held = pipe.full.lock().expect("tube");
        writeln!(report, "ligne 0").expect("ligne");
        // Le fil tient la première : la file est vide.
        for _ in 0..10_000 {
            if pipe.writes.load(Ordering::SeqCst) > 0 {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        for line in 1..=64 + beyond {
            writeln!(report, "ligne {line}").expect("ligne");
        }
        drop(held);
        report.finish();
        let mut expected = vec!["ligne 0".to_owned()];
        if beyond > 0 {
            expected.push(format!(
                "mx-node : sortie d'erreur pleine, lignes perdues : {beyond}"
            ));
        }
        expected.extend((1..=64).map(|line| format!("ligne {line}")));
        let said = pipe.said.lock().expect("lu").clone();
        let said = String::from_utf8(said).expect("UTF-8");
        assert_eq!(said.lines().collect::<Vec<_>>(), expected, "{beyond}");
    }
}

/// Le voisin écrit un `state` que le journal porte illisible : le moteur refuse le pas, que la
/// boucle reprend après une attente.
#[test]
fn an_engine_error_is_shown_and_the_loop_goes_on() {
    let dir = trial();
    let rights = dir.join("a/rights.toml");
    let admin = signer(ADMIN);
    let mut operations: Vec<String> = Vec::new();
    for node in [NODE_A, NODE_B] {
        let enrolment = matrix::mx_registry::enrolment("t1", &key(node)).expect("enrôlement");
        operations.push(signed(enrolment, &admin));
        for prefix in ["c1/obs", "c1/state"] {
            let prefix = prefix.parse().expect("préfixe");
            let grant = matrix::mx_registry::acl_grant("t1", &key(node), &prefix).expect("octroi");
            operations.push(signed(grant, &admin));
        }
    }
    write(&rights, rights_text(&[key(ADMIN)], &operations));
    let unreadable = Operation::new(
        STATE.parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw(1_000),
        key(NODE_B),
        Priority::Routine,
        vec![0xff],
    )
    .expect("opération");
    let mut store = MemStore::new();
    store
        .insert(open(seal(&unreadable, &signer(NODE_B)).expect("scellement")).expect("ouverture"))
        .expect("insertion");
    let link = wire();
    let neighbor = Wire {
        me: NodeId(key(NODE_B).0),
        inbox: link.outbox.clone(),
        outbox: link.inbox.clone(),
    };
    let (mut b, writes) = peer(
        &dir.join("b/identity.key"),
        &rights,
        key(NODE_A),
        neighbor,
        MemStore::new(),
    );
    let mut running = Config::from_file(dir.join("a/node.toml"))
        .expect("configuration")
        .assemble(link, store, NodeId(key(NODE_B).0), clock as _)
        .expect("assemblage");
    let mut host = Virtual::new(|waits: &[Duration]| {
        let elapsed = waits.iter().map(Duration::as_millis).sum::<u128>();
        let elapsed = u64::try_from(elapsed).expect("durée");
        if waits.len() == 20 {
            writes.0.borrow_mut().push_back(LocalWrite {
                entity: STATE.parse().expect("nom"),
                priority: Priority::Flash,
                payload: Vec::new(),
            });
        }
        b.step(HostTime::new(UnixMillis(START + elapsed), Millis(elapsed)))
            .expect("voisin");
        waits.len() == 100
    });
    let report = said(&mut running, &mut host);
    // Le tour de l'erreur attend comme les autres : un tour par attente, et celui de l'arrêt.
    assert_eq!(host.turns, host.waits.len() + 1);
    assert_eq!(
        report
            .matches("erreur du moteur, le nœud continue : ")
            .count(),
        1,
        "{report}"
    );
}

/// `/proc/uptime` compte depuis le démarrage de la machine, veilles comprises, au centième.
#[test]
fn the_monotonic_time_is_the_boot_time_clock() {
    let uptime = || {
        let text = std::fs::read_to_string("/proc/uptime").expect("uptime");
        let (seconds, hundredths) = text
            .split_whitespace()
            .next()
            .and_then(|first| first.split_once('.'))
            .expect("secondes");
        let number = |text: &str| text.parse::<u64>().expect("nombre");
        number(seconds) * 1_000 + number(hundredths) * 10
    };
    let (before, read, after) = (uptime(), boot_time().0, uptime());
    assert!(
        (before.saturating_sub(10)..=after + 10).contains(&read),
        "{before} {read} {after}"
    );
}
