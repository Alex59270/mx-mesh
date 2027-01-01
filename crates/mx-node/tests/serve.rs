//! Le mode texte branché au nœud : les fils, la boucle et l'arrêt, sur des tubes en mémoire.

#![cfg(target_os = "linux")]

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
#[path = "common/peer.rs"]
mod peer;
#[path = "common/wire.rs"]
mod wire;

use std::io::{self, Cursor, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::{key, trial, NODE_A, NODE_B};
use matrix::mx_core::NodeId;
use matrix::ports::Store;
use matrix::{HostTime, Node};
use mx_node::text::{Reply, TextAdapter, TextHandle};
use mx_node::{
    boot_time, run_text, wall_time, Config, Host, Paths, RunError, Sight, Status, STEP_PERIOD,
};
use mx_store_mem::MemStore;
use peer::Failing;
use wire::{Queue, Wire};

/// Au-delà, le test échoue au lieu de pendre : court, pour que la mutation le voie comme un échec
/// et non comme un dépassement de sa propre durée.
const LIMIT: Duration = Duration::from_secs(15);

/// Horloges du système. `stop_after_waits` demande l'arrêt comme le ferait un signal, après tant
/// d'attentes de la boucle.
struct Real {
    started: Instant,
    stop_after_waits: Option<usize>,
    /// De même, quand le test le dit.
    stop_when: Arc<AtomicBool>,
    waits: usize,
}

impl Real {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            stop_after_waits: None,
            stop_when: Arc::default(),
            waits: 0,
        }
    }
}

impl Host for Real {
    fn now(&mut self) -> HostTime {
        // Ici aussi : la boucle lit l'heure même si elle ne demande plus l'arrêt.
        assert!(self.started.elapsed() < LIMIT, "le mode texte ne finit pas");
        HostTime::new(wall_time(), boot_time())
    }

    fn stop_requested(&mut self) -> bool {
        assert!(self.started.elapsed() < LIMIT, "le mode texte ne finit pas");
        self.stop_when.load(Ordering::SeqCst)
            || self
                .stop_after_waits
                .is_some_and(|after| self.waits >= after)
    }

    fn wait(&mut self, duration: Duration) {
        assert!(duration <= Duration::from_millis(STEP_PERIOD.0));
        self.waits += 1;
        thread::sleep(duration);
    }
}

/// La sortie standard, gardée en mémoire.
#[derive(Clone, Default)]
struct Out {
    bytes: Arc<Mutex<Vec<u8>>>,
    /// Temps mis à écrire chaque ligne.
    slow: Duration,
}

impl Out {
    fn lines(&self) -> Vec<String> {
        String::from_utf8(self.bytes.lock().expect("verrou").clone())
            .expect("UTF-8")
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn count(&self, part: &str) -> usize {
        self.lines()
            .iter()
            .filter(|line| line.contains(part))
            .count()
    }
}

impl Write for Out {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        thread::sleep(self.slow);
        self.bytes.lock().expect("verrou").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn node<S: Store>(store: S) -> (Node<TextAdapter, Wire, S>, TextHandle) {
    let config = Config::from_file(trial().join("a/node.toml")).expect("configuration");
    let adapter = TextAdapter::new();
    let text = adapter.handle();
    let wire = Wire {
        me: NodeId(key(NODE_A).0),
        inbox: Queue::default(),
        outbox: Queue::default(),
    };
    let node = config
        .assemble_over(adapter, wire, store, [NodeId(key(NODE_B).0)])
        .expect("assemblage");
    (node, text)
}

/// Fait tourner le mode texte et rend son résultat et ce qu'il a dit sur la sortie d'erreur.
fn serve<S: Store>(
    store: S,
    input: impl Read + Send + 'static,
    output: impl Write + Send + 'static,
    host: &mut Real,
) -> (Result<(), RunError>, String) {
    let (mut node, text) = node(store);
    let ready = Reply::Ready {
        node: key(NODE_A),
        theatre: "t1".to_owned(),
        cell: "c1".to_owned(),
    };
    let paths = Paths {
        config: Path::new("node.toml"),
        journal: Path::new("journal.redb"),
        rights: Path::new("rights.toml"),
    };
    let mut status = Status::new(NodeId(key(NODE_B).0), Sight::default(), || None);
    let mut report = Vec::new();
    let ran = run_text(
        &mut node,
        &text,
        ready,
        input,
        output,
        &paths,
        host,
        &mut status,
        None,
        &mut report,
    );
    (ran, String::from_utf8(report).expect("UTF-8"))
}

fn write_line(id: impl std::fmt::Display, entity: &str, text: &str) -> String {
    format!(r#"{{"v":1,"op":"write","id":"{id}","entity":"/t1/c1/{entity}","text":"{text}"}}"#)
        + "\n"
}

#[test]
fn ready_comes_first_and_bad_lines_are_answered_without_stopping() {
    let mut input = b"pas du JSON\n".to_vec();
    input.extend(vec![b'x'; 20_000]);
    input.extend(b"\n\xff\n");
    input.extend(write_line("good", "obs/pos/a", "ici").bytes());
    input.extend(br#"{"v":1"#);
    let out = Out::default();
    let (ran, said) = serve(
        MemStore::new(),
        Cursor::new(input),
        out.clone(),
        &mut Real::new(),
    );
    ran.expect("arrêt propre");
    assert!(!said.contains("sortie standard non lue"), "{said}");
    let lines = out.lines();
    assert!(lines[0].contains(r#""type":"ready""#), "{lines:?}");
    // Le nœud publie aussi sa propre écriture, après la réponse.
    assert_eq!(lines.len(), 7, "{lines:?}");
    assert!(lines[5].contains(r#""type":"written""#), "{lines:?}");
    assert!(lines[6].contains(r#""type":"data""#), "{lines:?}");
    assert_eq!(out.count(r#""reason":"malformed""#), 3, "{lines:?}");
    assert_eq!(out.count(r#""reason":"too_long""#), 1, "{lines:?}");
    assert_eq!(out.count(r#""type":"written","id":"good""#), 1, "{lines:?}");
}

#[test]
fn the_requests_read_before_the_end_of_the_input_are_all_done_without_pausing() {
    let input: String = (0..200)
        .map(|n| write_line(n, "obs/pos/a", "same"))
        .collect();
    let out = Out::default();
    let mut host = Real::new();
    let (ran, _) = serve(MemStore::new(), Cursor::new(input), out.clone(), &mut host);
    ran.expect("arrêt propre");
    assert_eq!(out.count(r#""type":"written""#), 200);
    // 200 écritures identiques avancent d'une par pas : à 20 ms chacun, il faudrait 200 attentes.
    assert!(host.waits < 40, "{} attentes", host.waits);
}

/// Des demandes distinctes, et le compte de ce qui en a été lu.
struct Requests {
    rest: Cursor<Vec<u8>>,
    read: Arc<AtomicUsize>,
}

impl Read for Requests {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.rest.read(into)?;
        self.read.fetch_add(read, Ordering::SeqCst);
        Ok(read)
    }
}

/// Une sortie qui ne prend rien tant que la porte est fermée.
struct Gated {
    open: Arc<(Mutex<bool>, Condvar)>,
    out: Out,
}

impl Write for Gated {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let (open, opened) = &*self.open;
        let mut open = open.lock().expect("verrou");
        while !*open {
            open = opened.wait(open).expect("verrou");
        }
        self.out.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_input_is_no_longer_read_when_256_answers_wait_and_is_read_again_afterwards() {
    let input: String = (0..2_000)
        .map(|n| write_line(n, "obs/pos/a", &n.to_string()))
        .collect();
    let longest = input.lines().map(str::len).max().expect("ligne") + 1;
    let read = Arc::new(AtomicUsize::new(0));
    let requests = Requests {
        rest: Cursor::new(input.into_bytes()),
        read: Arc::clone(&read),
    };
    let open = Arc::new((Mutex::new(false), Condvar::new()));
    let out = Out::default();
    let gated = Gated {
        open: Arc::clone(&open),
        out: out.clone(),
    };
    let seen = thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        let seen = read.load(Ordering::SeqCst);
        *open.0.lock().expect("verrou") = true;
        open.1.notify_all();
        seen
    });
    let (ran, _) = serve(MemStore::new(), requests, gated, &mut Real::new());
    ran.expect("arrêt propre");
    let seen = seen.join().expect("fil");
    // 256 demandes, plus ce que le lecteur prend d'avance (8 Kio).
    assert!(seen <= 256 * longest + 16_384, "{seen} octets lus");
    assert_eq!(out.count(r#""type":"written""#), 2_000);
}

/// Une sortie que le programme ferme après la première ligne.
struct Broken(usize);

impl Write for Broken {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.0 == 0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.0 -= 1;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_closed_output_stops_the_node_cleanly_while_the_input_stays_open() {
    let (input, mut program) = UnixStream::pair().expect("tube");
    program
        .write_all(write_line("w", "obs/pos/a", "ici").as_bytes())
        .expect("écriture");
    let mut host = Real::new();
    let (ran, said) = serve(MemStore::new(), input, Broken(1), &mut host);
    ran.expect("arrêt propre");
    assert!(said.contains("sortie standard fermée"), "{said}");
    assert!(said.contains("arrêté"), "{said}");
    drop(program);
}

#[test]
fn a_stop_request_ends_the_text_mode_while_the_input_stays_open() {
    let (input, program) = UnixStream::pair().expect("tube");
    let mut host = Real::new();
    // Une boucle inactive attend : sans attente, l'arrêt ne vient jamais.
    host.stop_after_waits = Some(5);
    let out = Out::default();
    let (ran, said) = serve(MemStore::new(), input, out.clone(), &mut host);
    ran.expect("arrêt propre");
    assert_eq!(out.lines().len(), 1);
    assert!(said.contains("arrêté"), "{said}");
    drop(program);
}

#[test]
fn an_output_that_is_never_read_does_not_hold_the_stop() {
    let open = Arc::new((Mutex::new(false), Condvar::new()));
    let gated = Gated {
        open: Arc::clone(&open),
        out: Out::default(),
    };
    let input = write_line("w", "obs/pos/a", "ici");
    let started = Instant::now();
    let (ran, said) = serve(MemStore::new(), Cursor::new(input), gated, &mut Real::new());
    ran.expect("arrêt propre");
    assert!(said.contains("sortie standard non lue"), "{said}");
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn every_request_has_its_storage_reply_written_before_a_storage_failure_returns() {
    let store = Failing::default();
    store.left.set(Some(0));
    let input: String = (0..3)
        .map(|n| write_line(n, "state/mode/a", &n.to_string()))
        .collect();
    let out = Out {
        slow: Duration::from_millis(50),
        ..Out::default()
    };
    let (ran, _) = serve(store, Cursor::new(input), out.clone(), &mut Real::new());
    assert!(matches!(ran, Err(RunError::Storage { .. })), "{ran:?}");
    assert_eq!(out.count(r#""reason":"storage""#), 3, "{:?}", out.lines());
    assert_eq!(out.count("stockage en échec, nœud arrêté"), 3);
}

/// 200 demandes par seconde, sans fin : la centième demande l'arrêt.
struct Steady {
    sent: usize,
    line: Cursor<Vec<u8>>,
    stop: Arc<AtomicBool>,
    asked: Arc<Mutex<Option<Instant>>>,
}

impl Read for Steady {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.line.position() == self.line.get_ref().len() as u64 {
            thread::sleep(Duration::from_millis(5));
            self.sent += 1;
            let line = write_line(self.sent, "obs/pos/a", &self.sent.to_string());
            self.line = Cursor::new(line.into_bytes());
            if self.sent == 100 {
                *self.asked.lock().expect("verrou") = Some(Instant::now());
                self.stop.store(true, Ordering::SeqCst);
            }
        }
        self.line.read(into)
    }
}

#[test]
fn a_stop_request_takes_no_new_request_and_ends_within_a_second_of_a_steady_input() {
    let mut host = Real::new();
    let asked = Arc::new(Mutex::new(None));
    let input = Steady {
        sent: 0,
        line: Cursor::default(),
        stop: Arc::clone(&host.stop_when),
        asked: Arc::clone(&asked),
    };
    let out = Out::default();
    let (ran, _) = serve(MemStore::new(), input, out.clone(), &mut host);
    ran.expect("arrêt propre");
    let asked = asked.lock().expect("verrou").expect("arrêt demandé");
    let stopped_in = asked.elapsed();
    let written = out.count(r#""type":"written""#);
    eprintln!("arrêt en {stopped_in:?}, {written} écritures");
    assert!(stopped_in < Duration::from_secs(1), "{stopped_in:?}");
    // Les 100 d'avant la demande, et au plus ce qui arrive avant que la boucle la voie.
    assert!((99..=110).contains(&written), "{written}");
}
