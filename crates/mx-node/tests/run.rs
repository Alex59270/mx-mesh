//! La boucle, sur un transport, un stockage et des horloges injectés.

#![cfg(target_os = "linux")]

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[path = "common/peer.rs"]
mod peer;
#[path = "common/wire.rs"]
mod wire;

use std::cell::Cell;
use std::io::{self, Write};
use std::net::UdpSocket;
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
use mx_adapter_cot::{
    ClientFailure, ClientStatus, ConnectionId, ConnectionState, CotObservation, CotType, Latitude,
    Longitude, Refusals, Uid,
};
use mx_node::text::{LineReader, TextAdapter};
use mx_node::{
    boot_time, run, run_with_headroom, Assembled, Bytes, Config, Counted, Disk, Headroom, Host,
    LinkCounters, Machine, Memory, Paths, Report, Sight, Status, SystemHost, Watched,
};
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
        .assemble(wire, MemStore::new(), [NodeId(key(NODE_B).0)], clock as _)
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
        rights: Path::new("rights.toml"),
    }
}

/// Lignes d'état d'un nœud sans serveur TAK, dont le transport n'est pas observé.
fn quiet_status() -> Status<'static> {
    Status::new(NodeId(key(NODE_B).0), Sight::default(), || None)
}

/// Fait tourner `running` sous `host` et rend ce qui a été dit.
fn said(running: &mut Running, host: &mut impl Host) -> String {
    let mut report = Vec::new();
    run(
        running,
        || {},
        &paths(),
        host,
        &mut quiet_status(),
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
        &mut running,
        || {
            for _ in 0..2 {
                input.offer(observation("dernier", START)).expect("file");
            }
        },
        &paths(),
        &mut host,
        &mut quiet_status(),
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
        unsynced: store.unsynced.clone(),
    };
    let config = Config::from_file(trial().join("a/node.toml")).expect("configuration");
    let running = config
        .assemble(wire(), store, [NodeId(key(NODE_B).0)], clock as _)
        .expect("assemblage");
    (running, handle)
}

/// Ce que le nœud dit, à toute panne du stockage, des observations qu'il ne nomme pas.
const OBS_UNNAMED: &str =
    "observations récemment écrites ici ou reçues : elles peuvent manquer au \
                           journal, même déjà affichées ou envoyées ; hors celles nommées par « \
                           écriture non confirmée », les autres ne sont pas nommées";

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
        let mut report = Vec::new();
        let mut host = Virtual::new(|_: &[Duration]| {
            if !at_shutdown {
                write();
            }
            at_shutdown
        });
        let failure = run(
            &mut running,
            || {
                stopped += 1;
                if at_shutdown {
                    write();
                }
            },
            &paths(),
            &mut host,
            &mut quiet_status(),
            &mut report,
        )
        .expect_err("panne")
        .to_string();
        assert_eq!(stopped, 1, "client TAK arrêté");
        assert_eq!(
            failure,
            "journal \"journal.redb\" : écriture impossible, nœud arrêté (erreur du moteur de stockage : disque \
             plein) ; libérer de la place ou réparer le disque, puis relancer mx-node"
        );
        // Ni « refusée », ni les droits des nœuds, ni l'heure.
        let report = String::from_utf8(report).expect("UTF-8");
        assert_eq!(lines(&report, "observations"), [OBS_UNNAMED], "{report}");
        let written = lines(&report, "écriture");
        assert_eq!(written.len(), 1, "{report}");
        assert!(
            written[0].starts_with("écriture non confirmée (/t1/c1/obs/cot/"),
            "{report}"
        );
        assert!(
            written[0].ends_with(
                ") : erreur du moteur de stockage : disque plein ; le nœud s'arrête : vérifier la \
                 place libre et les droits du dossier du journal \"journal.redb\""
            ),
            "{report}"
        );
    }
}

/// L'observation est prise, puis la validation échoue, à l'échéance de 30 s ou à l'arrêt : rien
/// ne la nomme, une ligne le dit.
fn a_failed_commit_says_once_that_observations_may_be_missing(at_shutdown: bool) {
    let (mut running, store) = failing_node_a();
    let input = running.input.clone();
    let write = || {
        store.unsynced.set(true);
        input.offer(observation("perdu", START)).expect("file");
    };
    let mut report = Vec::new();
    let mut host = Virtual::new(|waits: &[Duration]| {
        if !at_shutdown && waits.len() == 1 {
            write();
        }
        at_shutdown
    });
    let failure = run(
        &mut running,
        || {
            if at_shutdown {
                write();
            }
        },
        &paths(),
        &mut host,
        &mut quiet_status(),
        &mut report,
    )
    .expect_err("panne")
    .to_string();
    assert_eq!(host.elapsed >= 30_000, !at_shutdown, "{}", host.elapsed);
    assert_eq!(
        failure,
        "journal \"journal.redb\" : écriture impossible, nœud arrêté (erreur du moteur de stockage : disque \
         plein) ; libérer de la place ou réparer le disque, puis relancer mx-node"
    );
    let report = String::from_utf8(report).expect("UTF-8");
    assert_eq!(lines(&report, "observations"), [OBS_UNNAMED], "{report}");
    assert!(lines(&report, "écriture").is_empty(), "{report}");
}

#[test]
fn a_failed_due_commit_says_once_that_observations_may_be_missing_from_the_journal() {
    a_failed_commit_says_once_that_observations_may_be_missing(false);
}

#[test]
fn a_failed_commit_at_shutdown_says_once_that_observations_may_be_missing_from_the_journal() {
    a_failed_commit_says_once_that_observations_may_be_missing(true);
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
        .assemble(Deaf, MemStore::new(), [NodeId(key(NODE_B).0)], clock as _)
        .expect("assemblage")
}

/// L'envoi refusé de la trame d'ouverture du lien est dit, et la boucle continue jusqu'à l'arrêt.
#[test]
fn a_failed_send_is_shown() {
    let mut running = deaf_a();
    let mut host = Virtual::new(|waits: &[Duration]| waits.len() == 100);
    let mut report = Vec::new();
    run(
        &mut running,
        || {},
        &paths(),
        &mut host,
        &mut quiet_status(),
        &mut report,
    )
    .expect("boucle");
    assert_eq!(
        String::from_utf8(report).expect("UTF-8"),
        format!(
            "mx-node : voisin {} : rien reçu depuis le démarrage (0 s)\n\
             mx-node : trame non envoyée au voisin {} : destinataire injoignable ; vérifier \
             `link.remote` dans \"node.toml\" et le réseau\n\
             mx-node : arrêt demandé : client TAK puis nœud\nmx-node : arrêté\n",
            b_short(),
            b_short()
        )
    );
}

/// Deux voisins dont les clés commencent pareil : chaque envoi refusé dit le rang de son lien.
#[test]
fn a_failed_send_names_the_link_of_a_neighbor_whose_key_starts_like_another() {
    let b = NodeId(key(NODE_B).0);
    let mut twin = b;
    twin.0[31] ^= 1;
    let config = Config::from_file(trial().join("a/node.toml")).expect("configuration");
    let mut running = config
        .assemble(
            Deaf,
            MemStore::new(),
            [b, twin],
            clock as fn() -> UnixMillis,
        )
        .expect("assemblage");
    let mut host = Virtual::new(|waits: &[Duration]| waits.len() == 100);
    let mut report = Vec::new();
    let mut status = Status::new(b, Sight::default(), || None).with_neighbor(twin);
    run(
        &mut running,
        || {},
        &paths(),
        &mut host,
        &mut status,
        &mut report,
    )
    .expect("boucle");
    let report = String::from_utf8(report).expect("UTF-8");
    let failed = lines(&report, "trame non envoyée au voisin ");
    let start = |rank| format!("trame non envoyée au voisin {} (lien {rank}) : ", b_short());
    for rank in [1, 2] {
        assert!(
            failed.iter().any(|line| line.starts_with(&start(rank))),
            "{report}"
        );
    }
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
            &mut running,
            || {},
            &paths(),
            &mut host,
            &mut quiet_status(),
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
        .assemble(link, store, [NodeId(key(NODE_B).0)], clock as _)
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

#[test]
fn the_system_host_gives_the_boot_time_clock() {
    let mut host = SystemHost::new().expect("signaux");
    let before = boot_time();
    let read = host.now().monotonic;
    assert!(
        (before..=boot_time()).contains(&read),
        "{before:?} {read:?}"
    );
}

impl Counted for Wire {
    fn each_counters(&self) -> impl Iterator<Item = (NodeId, LinkCounters)> + '_ {
        std::iter::empty()
    }
}

/// Les lignes de `report` qui commencent par `mx-node : {start}`, sans ce préfixe.
fn lines<'a>(report: &'a str, start: &str) -> Vec<&'a str> {
    report
        .lines()
        .filter_map(|line| line.strip_prefix("mx-node : "))
        .filter(|line| line.starts_with(start))
        .collect()
}

/// Les 8 premiers chiffres de la clé du nœud `b`.
fn b_short() -> String {
    common::hex(&key(NODE_B).0)[..8].to_owned()
}

/// Fait tourner le nœud `a` sur `link`, observé, pendant `seconds` ; `each` voit le temps écoulé
/// après chaque attente.
fn watched<T: Counted>(link: T, seconds: u64, mut each: impl FnMut(u64)) -> String {
    let (link, sight) = Watched::new(link);
    let mut running = Config::from_file(trial().join("a/node.toml"))
        .expect("configuration")
        .assemble(
            link,
            MemStore::new(),
            [NodeId(key(NODE_B).0)],
            clock as fn() -> UnixMillis,
        )
        .expect("assemblage");
    let mut host = Virtual::new(|waits: &[Duration]| {
        let elapsed = waits.iter().map(Duration::as_millis).sum::<u128>();
        let elapsed = u64::try_from(elapsed).expect("durée");
        each(elapsed);
        elapsed > seconds * 1_000
    });
    let mut report = Vec::new();
    run(
        &mut running,
        || {},
        &paths(),
        &mut host,
        &mut Status::new(NodeId(key(NODE_B).0), sight, || None),
        &mut report,
    )
    .expect("boucle");
    String::from_utf8(report).expect("UTF-8")
}

/// Le silence est compté depuis le démarrage, puis depuis la dernière trame.
#[test]
fn a_neighbor_is_silent_at_90_s_and_not_at_89() {
    let link = wire();
    let inbox = link.inbox.clone();
    let mut sent = false;
    let report = watched(link, 130, |elapsed| {
        if elapsed >= 30_000 && !sent {
            sent = true;
            let frame = Frame { bytes: vec![1] };
            inbox.borrow_mut().push_back((NodeId(key(NODE_B).0), frame));
        }
    });
    let b = b_short();
    let mut expected: Vec<String> = [0, 10, 20]
        .map(|s| format!("voisin {b} : rien reçu depuis le démarrage ({s} s)"))
        .to_vec();
    expected.extend((0..9).map(|n| format!("voisin {b} : reçu il y a {} s", n * 10)));
    expected.extend([90, 100].map(|s| format!("voisin {b} : silencieux depuis {s} s")));
    assert_eq!(lines(&report, "voisin"), expected, "{report}");
}

#[test]
fn five_quiet_minutes_show_no_false_silence() {
    let dir = trial();
    let link = wire();
    let neighbor = Wire {
        me: NodeId(key(NODE_B).0),
        inbox: link.outbox.clone(),
        outbox: link.inbox.clone(),
    };
    let (mut b, _writes) = peer(
        &dir.join("b/identity.key"),
        &dir.join("b/rights.toml"),
        key(NODE_A),
        neighbor,
        MemStore::new(),
    );
    let report = watched(link, 300, |elapsed| {
        b.step(HostTime::new(UnixMillis(START + elapsed), Millis(elapsed)))
            .expect("voisin");
    });
    assert!(!report.contains("silencieux"), "{report}");
    let ages: Vec<u64> = lines(&report, "voisin")
        .iter()
        .filter_map(|line| {
            line.split_once("reçu il y a ")?
                .1
                .split_once(" s")?
                .0
                .parse()
                .ok()
        })
        .collect();
    assert!(ages.len() >= 30, "{report}");
    assert!(ages.iter().all(|&age| age <= 31), "{ages:?}");
}

/// Le nœud `a` sur un vrai lien chiffré, en boucle locale, et ses lignes sur `b` pendant 100 s.
/// `other_key` : `b` tourne avec une autre clé partagée ; sinon il est absent.
fn over_udp(other_key: bool) -> String {
    let dir = trial();
    let sockets = [(); 2].map(|()| UdpSocket::bind("127.0.0.1:0").expect("port"));
    let [to_a, to_b] = sockets.each_ref().map(|s| s.local_addr().expect("adresse"));
    for (node, default, remote) in [("a", 7401, to_b), ("b", 7400, to_a)] {
        let file = dir.join(node).join("node.toml");
        let text = std::fs::read_to_string(&file).expect("configuration");
        let line = format!("remote = \"127.0.0.1:{default}\"");
        assert!(text.contains(&line));
        write(
            &file,
            text.replace(&line, &format!("remote = \"{remote}\"")),
        );
    }
    if other_key {
        write(&dir.join("b/link.key"), common::seed(7));
    }
    let open = |node: &str, socket| {
        let config = Config::from_file(dir.join(node).join("node.toml")).expect("configuration");
        let link = config.open_link_on(socket, &mut Vec::new()).expect("lien");
        (config, link)
    };
    let [socket_a, socket_b] = sockets;
    let (config_a, link_a) = open("a", socket_a);
    let mut b = other_key.then(|| {
        let (config, link) = open("b", socket_b);
        config
            .assemble(
                link,
                MemStore::new(),
                [NodeId(key(NODE_A).0)],
                clock as fn() -> UnixMillis,
            )
            .expect("assemblage")
    });
    let (link, sight) = Watched::new(link_a);
    let mut a = config_a
        .assemble(
            link,
            MemStore::new(),
            [NodeId(key(NODE_B).0)],
            clock as fn() -> UnixMillis,
        )
        .expect("assemblage");
    let mut host = Virtual::new(|waits: &[Duration]| {
        let elapsed = waits.iter().map(Duration::as_millis).sum::<u128>();
        let elapsed = u64::try_from(elapsed).expect("durée");
        if let Some(b) = &mut b {
            b.node
                .step(HostTime::new(UnixMillis(START + elapsed), Millis(elapsed)))
                .expect("voisin");
        }
        elapsed > 100_000
    });
    let mut report = Vec::new();
    run(
        &mut a,
        || {},
        &paths(),
        &mut host,
        &mut Status::new(NodeId(key(NODE_B).0), sight, || None),
        &mut report,
    )
    .expect("boucle");
    String::from_utf8(report).expect("UTF-8")
}

#[test]
fn a_wrong_key_is_told_apart_from_an_absent_neighbor() {
    let hint = "(quelqu'un émet depuis link.remote : comparer link.key, key_id et link.neighbor des deux nœuds)";
    let b = b_short();

    let absent = over_udp(false);
    assert_eq!(
        lines(&absent, "voisin").last().copied(),
        Some(format!("voisin {b} : silencieux depuis 100 s").as_str()),
        "{absent}"
    );

    let wrong = over_udp(true);
    let said = lines(&wrong, "voisin");
    let last = said.last().expect("ligne");
    assert!(
        last.starts_with(&format!(
            "voisin {b} : silencieux depuis 100 s ; sceau faux "
        )),
        "{wrong}"
    );
    assert!(last.ends_with(hint), "{wrong}");
    // Avant 90 s, les refus se voient sans la conclusion.
    let early = said
        .iter()
        .find(|line| line.contains("(80 s)"))
        .expect("80 s");
    assert!(early.contains(" ; sceau faux "), "{wrong}");
    assert!(!early.contains(hint), "{wrong}");
}

type Tak = (ClientStatus, Refusals);

/// Les lignes `serveur TAK` dites à chacun des états `states`, tenus 10 s chacun.
fn tak_lines(states: &[Tak]) -> Vec<String> {
    let current = Cell::new(states[0]);
    let mut running = node_a(wire());
    let mut host = Virtual::new(|waits: &[Duration]| {
        let elapsed = waits.iter().map(Duration::as_millis).sum::<u128>();
        let at = usize::try_from(elapsed / 10_000).expect("rang");
        match states.get(at) {
            Some(state) => current.set(*state),
            None => return true,
        }
        false
    });
    let mut report = Vec::new();
    run(
        &mut running,
        || {},
        &paths(),
        &mut host,
        &mut Status::new(NodeId(key(NODE_B).0), Sight::default(), || {
            Some(current.get())
        }),
        &mut report,
    )
    .expect("boucle");
    let report = String::from_utf8(report).expect("UTF-8");
    let mut said: Vec<String> = lines(&report, "serveur TAK")
        .into_iter()
        .map(str::to_owned)
        .collect();
    said.dedup();
    said
}

fn tak(state: ConnectionState) -> Tak {
    let mut client = ClientStatus::default();
    client.state = state;
    (client, Refusals::default())
}

#[test]
fn the_status_shows_connection_received_published_and_refusals_by_reason() {
    let mut connected = tak(ConnectionState::Connected);
    connected.0.events = 12;
    connected.0.publication.published = 34;
    // Une fin passée ne se dit plus une fois reconnecté.
    connected.0.last_failure = Some(ClientFailure::Closed);
    let mut refused = connected;
    let input = &mut refused.1;
    (input.service, input.expired, input.future) = (1, 2, 3);
    (input.not_newer, input.other_uid, input.uid_collision) = (4, 5, 6);
    input.queue_full = 7;
    let out = &mut refused.0.publication;
    (out.replaced, out.not_cot, out.outside_area) = (1, 2, 3);
    (out.other_uid, out.other_type, out.own_origin) = (4, 5, 6);
    (out.expired, out.future, out.already_known, out.unwritable) = (7, 8, 9, 10);
    let mut waiting = tak(ConnectionState::Waiting);
    waiting.0.last_failure = Some(ClientFailure::UnknownAuthority);

    assert_eq!(
        tak_lines(&[
            tak(ConnectionState::Connecting),
            tak(ConnectionState::Negotiating),
            connected,
            refused,
            waiting,
        ]),
        [
            "serveur TAK : connexion ; reçus 0, publiés 0",
            "serveur TAK : négociation TLS ; reçus 0, publiés 0",
            "serveur TAK : connecté ; reçus 12, publiés 34",
            "serveur TAK : connecté ; reçus 12, publiés 34 ; refusés : service TAK 1, périmés 2, \
             datés dans le futur 3, pas plus récents 4, autre UID 5, collision d'UID 6, file \
             pleine 7 ; non publiés : remplacés 1, contenu illisible 2, hors de l'espace 3, autre \
             UID 4, type non publié 5, venus de ce serveur 6, périmés 7, datés dans le futur 8, \
             déjà connus 9, non écrivables 10",
            "serveur TAK : attente ; reçus 0, publiés 0 ; dernière fin : certificat serveur d'une \
             autorité inconnue",
        ]
    );
}

/// Tous les événements refusés à la lecture : sans ce motif, le serveur passerait pour calme.
#[test]
fn the_status_counts_the_unreadable_events_of_a_connected_server_as_refused() {
    let mut unreadable = tak(ConnectionState::Connected);
    unreadable.0.rejected_events = 3;
    assert_eq!(
        tak_lines(&[unreadable]),
        ["serveur TAK : connecté ; reçus 0, publiés 0 ; refusés : illisibles 3"]
    );
}

/// L'arrêt vient 40 ms après la première ligne : retenu jusque-là, le changement serait perdu.
#[test]
fn a_change_just_before_the_stop_is_still_said() {
    let current = Cell::new(tak(ConnectionState::Connecting));
    let mut running = node_a(wire());
    let mut host = Virtual::new(|waits: &[Duration]| {
        current.set(tak(ConnectionState::Connected));
        waits.len() == 2
    });
    let mut report = Vec::new();
    run(
        &mut running,
        || {},
        &paths(),
        &mut host,
        &mut Status::new(NodeId(key(NODE_B).0), Sight::default(), || {
            Some(current.get())
        }),
        &mut report,
    )
    .expect("boucle");
    let report = String::from_utf8(report).expect("UTF-8");
    assert_eq!(
        lines(&report, "serveur TAK"),
        [
            "serveur TAK : connexion ; reçus 0, publiés 0",
            "serveur TAK : connecté ; reçus 0, publiés 0",
        ]
    );
}

#[test]
fn the_status_says_when_the_object_limit_is_reached() {
    let full = |received, to_publish| {
        let mut state = tak(ConnectionState::Connected);
        state.1.too_many_uids = received;
        state.0.publication.too_many_uids = to_publish;
        state
    };
    let limit = |count| {
        format!(
            "serveur TAK : {count} refus d'objets neufs, 1024 objets déjà suivis ; ceux dont la \
             validité est longue gardent leur place, même après un redémarrage"
        )
    };
    let connected = "serveur TAK : connecté ; reçus 0, publiés 0".to_owned();
    assert_eq!(tak_lines(&[full(0, 0)]), std::slice::from_ref(&connected));
    for (received, to_publish, count) in [(2, 0, 2), (0, 3, 3), (2, 3, 5)] {
        assert_eq!(
            tak_lines(&[full(received, to_publish)]),
            [connected.clone(), limit(count)]
        );
    }
}

/// Le journal porte la révocation du nœud `a` : son écriture est refusée. La trame d'ouverture
/// ne part pas.
#[test]
fn a_rejected_write_and_a_failed_send_are_shown() {
    let horizon = Hlc::from_raw((START - 60_000) << 16);
    let (entity, payload) =
        matrix::mx_registry::revocation("t1", &key(NODE_A), horizon).expect("révocation");
    let revocation = Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw((START - 1_000) << 16),
        key(ADMIN),
        Priority::Flash,
        payload,
    )
    .expect("opération");
    let mut store = MemStore::new();
    let sealed = seal(&revocation, &signer(ADMIN)).expect("scellement");
    store
        .insert(open(sealed).expect("ouverture"))
        .expect("insertion");
    let mut running = Config::from_file(trial().join("a/node.toml"))
        .expect("configuration")
        .assemble(
            Deaf,
            store,
            [NodeId(key(NODE_B).0)],
            clock as fn() -> UnixMillis,
        )
        .expect("assemblage");
    running
        .input
        .offer(observation("refuse", START))
        .expect("file");
    let mut host = Virtual::new(|_: &[Duration]| true);
    let mut report = Vec::new();
    run(
        &mut running,
        || {},
        &paths(),
        &mut host,
        &mut quiet_status(),
        &mut report,
    )
    .expect("boucle");
    let report = String::from_utf8(report).expect("UTF-8");
    let rejected = lines(&report, "écriture refusée (/t1/c1/obs/cot/");
    assert_eq!(rejected.len(), 1, "{report}");
    assert!(
        rejected[0].ends_with(
            " ; vérifier le droit de ce nœud (son fichier des droits, et une révocation ou un retrait \
             reçu d'un voisin), le théâtre et l'heure"
        ),
        "{report}"
    );
    assert_eq!(lines(&report, "trame non envoyée").len(), 1, "{report}");
}

/// Une machine sans place ni mémoire, ou dont rien ne se lit.
struct Starved {
    readable: bool,
}

impl Machine for Starved {
    fn disk(&mut self, _journal: &Path) -> io::Result<Disk> {
        if !self.readable {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Disk {
            free: Bytes(0),
            journal: Bytes(0),
        })
    }

    fn memory(&mut self) -> io::Result<Memory> {
        if !self.readable {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Memory {
            total: Bytes(2),
            available: Bytes(0),
        })
    }
}

/// Une minute et demie de boucle avec une observation écrite : ce qui est dit, les trames émises
/// et le journal.
fn ninety_seconds(machine: Option<Starved>) -> (String, Vec<Vec<u8>>, String) {
    let link = wire();
    let outbox = link.outbox.clone();
    let mut running = node_a(link);
    let input = running.input.clone();
    input.offer(observation("vu", START)).expect("file");
    let mut headroom = machine.map(|machine| Headroom::new(machine, MemStore::len));
    let mut host = Virtual::new(|waits: &[Duration]| waits.len() == 4_500);
    let mut report = Vec::new();
    run_with_headroom(
        &mut running,
        || {},
        &paths(),
        &mut host,
        &mut quiet_status(),
        headroom.as_mut(),
        &mut report,
    )
    .expect("boucle");
    let frames = outbox
        .borrow()
        .iter()
        .map(|(_, frame)| frame.bytes.clone())
        .collect();
    let journal = format!(
        "{:?}",
        running
            .node
            .store()
            .sync_keys(None, usize::MAX)
            .expect("clés")
    );
    (String::from_utf8(report).expect("UTF-8"), frames, journal)
}

/// Les avis sont dits dès le démarrage puis à 60 s, et ne changent ni les trames ni le journal ;
/// une machine illisible est dite une fois et la boucle va à son terme.
#[test]
fn the_shortage_notices_change_neither_the_frames_nor_the_journal() {
    let (quiet, frames, journal) = ninety_seconds(None);
    assert!(lines(&quiet, "AVIS").is_empty(), "{quiet}");
    assert!(!frames.is_empty());
    let (said, frames_said, journal_said) = ninety_seconds(Some(Starved { readable: true }));
    assert_ne!(journal, "[]", "rien au journal à comparer");
    assert_eq!(frames_said, frames);
    assert_eq!(journal_said, journal);
    assert!(
        said.starts_with("mx-node : voisin "),
        "les lignes d'état d'abord : {said}"
    );
    for kind in ["AVIS disque", "AVIS mémoire", "AVIS redémarrage"] {
        assert_eq!(lines(&said, kind).len(), 2, "{said}");
    }
    let first = said.lines().nth(1).expect("ligne");
    assert!(
        first.starts_with("mx-node : AVIS disque : 0 octets libres"),
        "{said}"
    );
    assert!(first.contains("journal \"journal.redb\", "), "{said}");

    let (unreadable, frames_unreadable, journal_unreadable) =
        ninety_seconds(Some(Starved { readable: false }));
    assert_eq!(frames_unreadable, frames);
    assert_eq!(journal_unreadable, journal);
    assert_eq!(
        lines(&unreadable, "place libre illisible").len(),
        1,
        "{unreadable}"
    );
    assert_eq!(
        lines(&unreadable, "mémoire de la machine").len(),
        1,
        "{unreadable}"
    );
    assert!(unreadable.ends_with("mx-node : arrêté\n"), "{unreadable}");
}

/// Le même assemblage avec un autre adaptateur que celui de TAK : le nœud créé par `create`
/// écrit un `state`.
#[test]
fn a_node_assembled_over_the_text_adapter_writes_a_state() {
    let config = Config::from_file(trial().join("a/node.toml")).expect("configuration");
    let adapter = TextAdapter::new();
    let text = adapter.handle();
    let neighbors = [NodeId(key(NODE_B).0)];
    let mut node = config
        .assemble_over(adapter, wire(), MemStore::new(), neighbors)
        .expect("assemblage");
    let line = br#"{"v":1,"op":"write","id":"e","entity":"/t1/c1/state/mode/a","text":"x"}
"#;
    let read = LineReader::new(&line[..])
        .read_request()
        .expect("lecture")
        .expect("ligne");
    text.accept(read).expect("place");
    let notices = node
        .step(HostTime::new(UnixMillis(START), Millis(0)))
        .expect("pas");
    text.stepped(&notices, |_, _| None);
    let reply = text.next_line().expect("réponse").to_line().expect("ligne");
    assert!(reply.contains(r#""type":"written","id":"e""#), "{reply}");
}
