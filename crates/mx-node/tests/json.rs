//! `mx-node run <configuration> --json`, le programme lui-même, en UDP local.

#![cfg(target_os = "linux")]

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[path = "common/ports.rs"]
mod ports;

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use common::{key, signer, trial, write, ADMIN, NODE_A, NODE_B};
use matrix::mx_core::{Hlc, Operation, Priority};
use matrix::mx_crypto::{open, seal};
use matrix::mx_registry;
use matrix::ports::Store;
use mx_node::{wall_time, Config};
use mx_store_redb::RedbStore;
use ports::free_port;
use rustix::process::{kill_process, Pid, Signal};

/// Court, pour que la mutation voie un programme qui ne répond pas comme un échec.
const LIMIT: Duration = Duration::from_secs(15);

/// L'exemple du dépôt.
const EXAMPLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/echange.py");

/// Le programme lancé, tué s'il reste à la fin du test.
struct Program {
    child: Child,
    input: Option<ChildStdin>,
    output: Receiver<String>,
    errors: Receiver<String>,
}

fn lines_of(from: impl Read + Send + 'static) -> Receiver<String> {
    let (send, received) = channel();
    thread::spawn(move || {
        for line in BufReader::new(from).lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    received
}

impl Program {
    fn run(config: &Path) -> Self {
        Self::spawn(
            Command::new(env!("CARGO_BIN_EXE_mx-node"))
                .arg("run")
                .arg(config)
                .arg("--json"),
        )
    }

    fn spawn(command: &mut Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("lancement");
        let input = child.stdin.take();
        let output = lines_of(child.stdout.take().expect("sortie"));
        let errors = lines_of(child.stderr.take().expect("erreurs"));
        Self {
            child,
            input,
            output,
            errors,
        }
    }

    fn send(&mut self, line: &str) {
        let input = self.input.as_mut().expect("entrée");
        writeln!(input, "{line}").expect("écriture");
    }

    /// La prochaine ligne de la sortie standard qui contient `part`. Toute ligne est du JSON.
    fn next(&self, part: &str) -> String {
        let started = Instant::now();
        loop {
            let left = LIMIT.saturating_sub(started.elapsed());
            let line = self
                .output
                .recv_timeout(left)
                .unwrap_or_else(|error| panic!("{part} attendu ({error}) : {}", self.said()));
            assert!(line.starts_with(r#"{"v":1,"type":""#), "{line}");
            if line.contains(part) {
                return line;
            }
        }
    }

    fn said(&self) -> String {
        self.errors.try_iter().collect::<Vec<_>>().join("\n")
    }

    fn signal(&self, signal: Signal) {
        let pid = i32::try_from(self.child.id()).expect("pid");
        kill_process(Pid::from_raw(pid).expect("pid"), signal).expect("signal");
    }

    /// Son code et le reste de sa sortie d'erreur.
    fn end(mut self) -> (ExitStatus, String) {
        let started = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().expect("état") {
                let said = self.errors.iter().collect::<Vec<_>>().join("\n");
                return (status, said);
            }
            assert!(started.elapsed() < LIMIT, "le programme ne finit pas");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn change(file: &Path, from: &str, to: &str) {
    let text = std::fs::read_to_string(file).expect("lecture");
    assert!(text.contains(from), "{from} absent");
    write(file, text.replace(from, to));
}

/// Un essai neuf sur des ports libres : son dossier, et les configurations de `a` et de `b`.
fn essai() -> (PathBuf, [PathBuf; 2]) {
    let dir = trial();
    let [a, b] = [(); 2].map(|()| free_port());
    let files = ["a", "b"].map(|node| dir.join(node).join("node.toml"));
    for (file, defaults, ports) in [
        (&files[0], [7400, 7401], [a, b]),
        (&files[1], [7401, 7400], [b, a]),
    ] {
        for (name, (default, port)) in ["listen", "remote"]
            .into_iter()
            .zip(defaults.into_iter().zip(ports))
        {
            change(
                file,
                &format!("{name} = \"127.0.0.1:{default}\""),
                &format!("{name} = \"127.0.0.1:{port}\""),
            );
        }
    }
    (dir, files)
}

fn write_line(id: &str, entity: &str, priority: &str, text: &str) -> String {
    format!(
        r#"{{"v":1,"op":"write","id":"{id}","entity":"/t1/c1/{entity}","priority":"{priority}","text":"{text}"}}"#
    )
}

fn stops_cleanly(signal: Signal) {
    let (_, [a, _]) = essai();
    let program = Program::run(&a);
    program.next(r#""type":"ready""#);
    program.signal(signal);
    let (status, said) = program.end();
    assert_eq!(status.code(), Some(0), "{said}");
    assert!(said.contains("mx-node : arrêté"), "{said}");
}

#[test]
fn sigterm_stops_the_text_mode_with_code_0() {
    stops_cleanly(Signal::TERM);
}

#[test]
fn sigint_stops_the_text_mode_with_code_0() {
    stops_cleanly(Signal::INT);
}

/// Chaque drapeau ne vaut que pour sa commande : autre chose affiche l'usage, sans rien faire.
#[test]
fn a_flag_given_to_another_command_shows_the_usage() {
    for (command, flag) in [
        ("autre", "--json"),
        ("run", "--autre"),
        ("check", "--autre"),
        ("autre", "--new-key"),
        ("autre", "--accept-loss"),
        ("reset-epoch", "--autre"),
        ("reset-journal", "--autre"),
    ] {
        let refused = Command::new(env!("CARGO_BIN_EXE_mx-node"))
            .args([command, "absent.toml", flag])
            .stdin(Stdio::null())
            .output()
            .expect("lancement");
        assert_eq!(refused.status.code(), Some(2), "{command} {flag}");
    }
}

#[test]
fn a_closed_input_stops_the_node_once_its_requests_are_done() {
    let (_, [a, _]) = essai();
    let mut program = Program::run(&a);
    program.send(&write_line("s", "state/mode/a", "routine", "patrouille"));
    program.input = None;
    assert!(program.next("").contains(r#""type":"ready""#));
    program.next(r#""type":"written","id":"s","durable":true"#);
    let (status, said) = program.end();
    assert_eq!(status.code(), Some(0), "{said}");
    assert!(said.contains("entrée standard fermée"), "{said}");
    assert!(said.contains("mx-node : nœud lancé"), "{said}");
}

/// Décommente la section `[tak]`, `publish = true` comprise.
fn enable_tak(config: &Path) {
    change(config, "# [tak]", "[tak]");
    for name in [
        "connection",
        "address",
        "server_name",
        "authorities",
        "presentation",
        "publish",
    ] {
        change(config, &format!("# {name} ="), &format!("{name} ="));
    }
}

#[test]
fn a_tak_section_is_refused_with_json() {
    let (_, [a, _]) = essai();
    enable_tak(&a);
    let (status, said) = Program::run(&a).end();
    assert_eq!(status.code(), Some(1), "{said}");
    assert!(
        said.contains("`--json` et une section [tak] s'excluent"),
        "{said}"
    );
}

#[test]
fn json_needs_the_cell_of_the_cot_section_and_says_so() {
    let (_, [a, _]) = essai();
    change(&a, "[cot]\ncell = \"c1\"\n", "");
    let tak = Config::from_file(&a).expect_err("refus").to_string();
    assert!(tak.contains("missing field `cot`"), "{tak}");
    let (status, said) = Program::run(&a).end();
    assert_eq!(status.code(), Some(1), "{said}");
    assert!(said.contains("section [cot] absente"), "{said}");
}

/// Donne à `a` le seul droit d'écrire les `state` : ni `obs`, ni donc objets CoT.
fn only_state_right(dir: &Path) {
    let grant = |prefix: &str| {
        let prefix = prefix.parse().expect("préfixe");
        common::signed(
            mx_registry::acl_grant("t1", &key(NODE_A), &prefix).expect("octroi"),
            &signer(ADMIN),
        )
    };
    let enrolment = common::signed(
        mx_registry::enrolment("t1", &key(NODE_A)).expect("enrôlement"),
        &signer(ADMIN),
    );
    write(
        &dir.join("a/rights.toml"),
        common::rights_text(&[key(ADMIN)], &[enrolment, grant("c1/state")]),
    );
}

#[test]
fn json_does_not_require_the_right_to_write_cot_objects() {
    let (dir, [a, _]) = essai();
    only_state_right(&dir);
    assert!(Config::from_file(&a).is_err(), "le mode TAK l'exige encore");
    let mut program = Program::run(&a);
    program.send(&write_line("o", "obs/pos/a", "routine", "x"));
    program.next(r#""type":"refused","id":"o","reason":"access""#);
    program.send(&write_line("s", "state/mode/a", "routine", "x"));
    program.next(r#""type":"written","id":"s""#);
}

/// Inscrit au journal de `a`, arrêté, la révocation de sa propre clé signée par l'administration :
/// le mode texte ne peut pas l'écrire.
fn revoke_in_the_journal(config: &Path) {
    let journal = Config::from_file(config)
        .expect("configuration")
        .journal()
        .to_owned();
    let horizon = Hlc::from_raw((wall_time().0 - 60_000) << 16);
    let (entity, payload) =
        mx_registry::revocation("t1", &key(NODE_A), horizon).expect("révocation");
    let admin = signer(ADMIN);
    let op = Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(wall_time().0 << 16),
        key(ADMIN),
        Priority::Flash,
        payload,
    )
    .expect("opération");
    let op = open(seal(&op, &admin).expect("scellement")).expect("ouverture");
    let mut store = RedbStore::open(&journal, "t1", key(NODE_A)).expect("journal");
    store.insert(op).expect("insertion");
    store.commit().expect("validation");
}

#[test]
fn what_one_node_writes_comes_out_of_the_other_and_a_revocation_retracts_it() {
    let (_, [a, b]) = essai();
    let reader = Program::run(&b);
    reader.next(r#""type":"ready""#);
    let mut writer = Program::run(&a);
    writer.next(r#""type":"ready""#);
    writer.send(&write_line("s", "state/mode/a", "routine", "patrouille"));
    writer.send(&write_line("f", "obs/alert/a-1", "flash", "batterie"));
    writer.send(&write_line("o", "obs/pos/a", "routine", "ici"));
    for id in ["s", "f", "o"] {
        writer.next(&format!(r#""type":"written","id":"{id}""#));
    }
    let mut seen = Vec::new();
    while seen.len() < 3 {
        seen.push(reader.next(r#""type":"data""#));
    }
    for (entity, text) in [
        ("/t1/c1/state/mode/a", "patrouille"),
        ("/t1/c1/obs/alert/a-1", "batterie"),
        ("/t1/c1/obs/pos/a", "ici"),
    ] {
        let line = seen
            .iter()
            .find(|line| line.contains(&format!(r#""entity":"{entity}""#)))
            .unwrap_or_else(|| panic!("{entity} : {seen:?}"));
        assert!(line.contains(&format!(r#""text":"{text}""#)), "{line}");
    }
    writer.signal(Signal::TERM);
    let (status, said) = writer.end();
    assert_eq!(status.code(), Some(0), "{said}");

    revoke_in_the_journal(&a);
    let _writer = Program::run(&a);
    reader.next(r#""type":"retracted""#);
}

/// Lance une commande qui finit d'elle-même et rend son code, sa sortie et ses erreurs.
fn command(arguments: &[&std::ffi::OsStr]) -> (Option<i32>, String) {
    let done = Command::new(env!("CARGO_BIN_EXE_mx-node"))
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .expect("lancement");
    let said = [done.stdout, done.stderr].concat();
    (
        done.status.code(),
        String::from_utf8_lossy(&said).into_owned(),
    )
}

#[test]
fn check_with_json_judges_as_run_with_json_does() {
    let (dir, [a, _]) = essai();
    only_state_right(&dir);
    let check = ["check".as_ref(), a.as_os_str()];
    let (code, said) = command(&check);
    assert_eq!(code, Some(1), "sans `--json`, rien ne change : {said}");
    assert!(said.contains("c1/obs/cot"), "{said}");
    let (code, said) = command(&[check[0], check[1], "--json".as_ref()]);
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("Configuration acceptée"), "{said}");
    enable_tak(&a);
    let (code, said) = command(&[check[0], check[1], "--json".as_ref()]);
    assert_eq!(code, Some(1), "{said}");
    assert!(said.contains("s'excluent"), "{said}");
}

#[test]
fn reset_journal_does_not_require_the_right_to_write_cot_objects() {
    let (dir, [a, _]) = essai();
    only_state_right(&dir);
    std::fs::write(dir.join("a/journal.redb"), b"abime").expect("journal");
    let reset = [
        "reset-journal".as_ref(),
        a.as_os_str(),
        "--accept-loss".as_ref(),
    ];
    let (code, said) = command(&reset);
    assert_eq!(code, Some(0), "{said}");
}

#[test]
fn reset_epoch_does_not_require_the_right_to_write_cot_objects() {
    let (dir, [a, _]) = essai();
    only_state_right(&dir);
    std::fs::write(dir.join("a/journal.redb"), b"journal").expect("journal");
    let reset = ["reset-epoch".as_ref(), a.as_os_str(), "--new-key".as_ref()];
    let (code, said) = command(&reset);
    assert_eq!(code, Some(0), "{said}");
    assert!(dir.join("a/link.epoch").exists());
}

/// L'exemple du dépôt, tel quel, sur un nœud ; `python3` est tué à la fin, et `mx-node` s'arrête
/// avec son entrée.
fn example(config: &Path) -> (Program, Receiver<String>) {
    let mut program = Program::spawn(
        Command::new("python3")
            .arg(EXAMPLE)
            .arg(env!("CARGO_BIN_EXE_mx-node"))
            .arg(config),
    );
    let output = std::mem::replace(&mut program.output, channel().1);
    (program, output)
}

#[test]
fn the_python_example_exchanges_an_observation_a_state_and_an_alert() {
    let (_, [a, b]) = essai();
    let nodes = [example(&a), example(&b)];
    for ((program, output), other) in nodes.iter().zip([NODE_B, NODE_A]) {
        let other: String = common::hex(&key(other).0[..4]);
        let mut wanted = vec![
            (format!("/t1/c1/obs/pos/{other} "), "routine"),
            (format!("/t1/c1/state/mode/{other} "), ""),
            (format!("/t1/c1/obs/alert/{other}-"), "flash"),
        ];
        let started = Instant::now();
        while !wanted.is_empty() {
            let left = LIMIT.saturating_sub(started.elapsed());
            let line = output
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("{wanted:?} attendus : {}", program.said()));
            wanted.retain(|(entity, priority)| {
                !(line.starts_with(entity.as_str()) && line.ends_with(priority))
            });
        }
    }
}

#[test]
fn the_python_example_says_so_when_the_node_refuses_to_start() {
    let (dir, _) = essai();
    let done = Command::new("python3")
        .arg(EXAMPLE)
        .arg(env!("CARGO_BIN_EXE_mx-node"))
        .arg(dir.join("absent.toml"))
        .stdin(Stdio::null())
        .output()
        .expect("lancement");
    let said = String::from_utf8_lossy(&done.stderr);
    assert_eq!(done.status.code(), Some(1), "{said}");
    assert!(said.contains("mx-node n'a pas démarré"), "{said}");
    assert!(!said.contains("Traceback"), "{said}");
}

/// Lit la sortie de `program` jusqu'à ce que chaque texte attendu soit venu sur une ligne `data`.
fn data_lines(program: &Program, mut wanted: Vec<(&str, bool)>) {
    while !wanted.is_empty() {
        let line = program.next(r#""type":"data""#);
        wanted.retain(|(text, replay)| {
            let found = line.contains(&format!(r#""text":"{text}""#))
                && line.contains(r#""replay":true"#) == *replay;
            !found
        });
    }
}

#[test]
fn after_a_kill_what_was_known_is_replayed_and_what_was_missed_arrives() {
    let (_, [a, b]) = essai();
    let mut neighbor = Program::run(&b);
    neighbor.next(r#""type":"ready""#);
    let mut node = Program::run(&a);
    node.send(&write_line("m", "state/mode/a", "routine", "avant"));
    node.next(r#""type":"written","id":"m","durable":true"#);
    neighbor.send(&write_line("n", "state/mode/b", "routine", "connu"));
    data_lines(&node, vec![("connu", false)]);
    node.signal(Signal::KILL);
    let (status, _) = node.end();
    assert_eq!(status.code(), None, "tué, sans arrêt propre");

    for (id, entity, priority, text) in [
        ("s", "state/task/b", "routine", "ordre du jour"),
        ("f", "obs/alert/b-1", "flash", "alerte manquée"),
        ("o", "obs/pos/b", "routine", "position manquée"),
    ] {
        neighbor.send(&write_line(id, entity, priority, text));
        neighbor.next(&format!(r#""type":"written","id":"{id}""#));
    }
    let node = Program::run(&a);
    data_lines(
        &node,
        vec![
            ("avant", true),
            ("connu", true),
            ("ordre du jour", false),
            ("alerte manquée", false),
            ("position manquée", false),
        ],
    );
}

/// Un nœud dont personne ne lit la sortie.
fn unread(config: &Path) -> Program {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mx-node"))
        .arg("run")
        .arg(config)
        .arg("--json")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("lancement");
    Program {
        input: child.stdin.take(),
        output: channel().1,
        errors: channel().1,
        child,
    }
}

const NAMES: usize = 8;
const ROUNDS: usize = 200;

/// Le programme de `a` ne lit rien pendant que le voisin réécrit les mêmes noms : le nœud prend
/// encore une écriture, et ne garde à écrire que la dernière valeur de chaque nom.
#[test]
fn a_program_that_does_not_read_does_not_stop_the_node_which_keeps_the_latest_values_only() {
    let (_, [a, b]) = essai();
    let mut neighbor = Program::run(&b);
    neighbor.next(r#""type":"ready""#);
    let mut node = unread(&a);
    let padding = "x".repeat(900);
    for number in 0..ROUNDS {
        for name in 0..NAMES {
            let text = format!("{number:04}-{name}-{padding}");
            neighbor.send(&write_line(
                "w",
                &format!("obs/big/{name}"),
                "routine",
                &text,
            ));
        }
        for _ in 0..NAMES {
            neighbor.next(r#""type":"written""#);
        }
        thread::sleep(Duration::from_millis(20));
    }

    node.send(&write_line(
        "alive",
        "state/mode/a",
        "routine",
        "toujours là",
    ));
    data_lines(&neighbor, vec![("toujours là", false)]);

    let output = lines_of(node.child.stdout.take().expect("sortie"));
    let mut read = Vec::new();
    while let Ok(line) = output.recv_timeout(Duration::from_secs(3)) {
        if line.contains("/obs/big/") {
            read.push(line);
        }
    }
    let last = ROUNDS - 1;
    for name in 0..NAMES {
        let value = format!(r#""text":"{last:04}-{name}-"#);
        assert!(read.iter().any(|line| line.contains(&value)), "{value}");
    }
    // Le tube retient une soixantaine de ces lignes, la file une par nom.
    assert!(read.len() < NAMES * ROUNDS / 4, "{} lignes", read.len());
}
