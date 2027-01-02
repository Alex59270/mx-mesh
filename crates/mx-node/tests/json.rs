//! `mx-node run <configuration> --json`, le programme lui-même, en UDP local.

#![cfg(target_os = "linux")]

#[path = "common/chain.rs"]
mod chain;
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[path = "common/noise.rs"]
mod mode_noise;
#[path = "common/ports.rs"]
mod ports;
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
#[path = "common/program.rs"]
mod program;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Mutex, MutexGuard, PoisonError};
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

/// Un programme lancé par un fil voisin garde, jusqu'à son `exec`, le verrou d'un journal ouvert
/// ici : les lancements et les journaux ouverts par les tests s'excluent.
static SPAWN: Mutex<()> = Mutex::new(());

fn no_spawn() -> MutexGuard<'static, ()> {
    SPAWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Journal ouvert par un test : le champ `store`, déclaré le premier, est fermé avant que le
/// verrou des lancements soit rendu.
struct Journal {
    store: RedbStore,
    _no_spawn: MutexGuard<'static, ()>,
}

fn journal(path: &Path) -> Journal {
    let no_spawn = no_spawn();
    let store = RedbStore::open(path, "t1", key(NODE_A)).expect("journal");
    Journal {
        store,
        _no_spawn: no_spawn,
    }
}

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
        let no_spawn = no_spawn();
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("lancement");
        drop(no_spawn);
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
        let (code, said) =
            self::command(&[command.as_ref(), "absent.toml".as_ref(), flag.as_ref()]);
        assert_eq!(code, Some(2), "{command} {flag} : {said}");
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
    let mut journal = self::journal(&journal);
    journal.store.insert(op).expect("insertion");
    journal.store.commit().expect("validation");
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

/// Lance ce qui finit de soi-même, sans entrée, et l'attend hors du verrou des lancements.
fn finished(command: &mut Command) -> Output {
    let no_spawn = no_spawn();
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("lancement");
    drop(no_spawn);
    child.wait_with_output().expect("fin")
}

/// Lance une commande qui finit d'elle-même et rend son code, sa sortie et ses erreurs.
fn command(arguments: &[&std::ffi::OsStr]) -> (Option<i32>, String) {
    let done = finished(Command::new(env!("CARGO_BIN_EXE_mx-node")).args(arguments));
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
    let done = finished(
        Command::new("python3")
            .arg(EXAMPLE)
            .arg(env!("CARGO_BIN_EXE_mx-node"))
            .arg(dir.join("absent.toml")),
    );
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
    let no_spawn = no_spawn();
    let mut child = Command::new(env!("CARGO_BIN_EXE_mx-node"))
        .arg("run")
        .arg(config)
        .arg("--json")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("lancement");
    drop(no_spawn);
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

/// Met des ports libres à la place de ceux de `create_chain`, les mêmes dans tous les dossiers.
fn on_free_ports(dirs: &[&Path], nodes: &[&str]) -> Vec<u16> {
    let ports: Vec<u16> = (0..8).map(|_| free_port()).collect();
    for dir in dirs {
        for node in nodes {
            let path = dir.join(node).join("node.toml");
            let Ok(mut text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for (default, port) in (7400..).zip(&ports) {
                text = text.replace(&format!(":{default}\""), &format!(":{port}\""));
            }
            write(&path, text);
        }
    }
    ports
}

fn started(dir: &Path, node: &str) -> Program {
    let program = Program::run(&dir.join(node).join("node.toml"));
    program.next(r#""type":"ready""#);
    program
}

fn stopped(program: Program) {
    program.signal(Signal::TERM);
    let (status, said) = program.end();
    assert_eq!(status.code(), Some(0), "{said}");
}

/// Écrit un `state` propre à `node` et attend que chaque lecteur le rende. `flash` : seul relayé
/// aussitôt au-delà du voisin.
fn read_by(writer: &mut Program, node: &str, readers: &[&Program]) {
    let entity = format!("state/mode/{node}");
    writer.send(&write_line(node, &entity, "flash", node));
    writer.next(&format!(r#""type":"written","id":"{node}""#));
    for reader in readers {
        reader.next(&format!(r#""entity":"/t1/c1/{entity}""#));
    }
}

/// Le robot neuf `d` n'est connu que de son propre fichier des droits.
#[test]
fn a_new_node_with_its_own_complete_file_is_read_by_three_and_reads_them() {
    let before = chain::trial(3);
    let after = chain::trial(4);
    on_free_ports(&[&before, &after], &chain::NAMES);
    let [mut a, mut b, c] = ["a", "b", "c"].map(|node| started(&before, node));
    stopped(c);
    // `c` relancé avec le lien vers `d`, son fichier des droits inchangé.
    let rights = std::fs::read(before.join("c/rights.toml")).expect("droits");
    write(
        &before.join("c/node.toml"),
        std::fs::read(after.join("c/node.toml")).expect("configuration"),
    );
    let mut c = started(&before, "c");
    let mut d = started(&after, "d");
    assert_eq!(
        std::fs::read(before.join("c/rights.toml")).expect("droits"),
        rights
    );

    read_by(&mut d, "d", &[&a, &b, &c]);
    read_by(&mut a, "a", &[&d]);
    read_by(&mut b, "b", &[&d]);
    read_by(&mut c, "c", &[&d]);
}

/// Signe l'exclusion de `node` comme le dit le mode d'emploi, avec `revoke --sign` sur une copie
/// des droits, et rend le fichier d'exclusion.
fn exclusion_of(dir: &Path, node: u8) -> PathBuf {
    let copy = dir.join("admin/rights.toml");
    write(
        &copy,
        std::fs::read(dir.join("a/rights.toml")).expect("droits"),
    );
    let admin = dir.join("admin/anchor.key");
    let exclusion = dir.join("admin/exclusion.toml");
    let target = common::hex(&key(node).0);
    let (code, said) = command(&[
        "revoke".as_ref(),
        copy.as_os_str(),
        admin.as_os_str(),
        target.as_ref(),
        // Avant toute écriture de l'essai.
        "2026-01-01T00:00:00Z".as_ref(),
        exclusion.as_os_str(),
        "--sign".as_ref(),
    ]);
    assert_eq!(code, Some(0), "{said}");
    exclusion
}

/// Ajoute les lignes de `exclusion` au fichier des droits du nœud `node`.
fn add_to_rights(dir: &Path, node: &str, exclusion: &Path) {
    let file = dir.join(node).join("rights.toml");
    let table = |file: &Path| {
        let text = std::fs::read_to_string(file).expect("lecture");
        toml::from_str::<toml::Table>(&text).expect("TOML")
    };
    let mut rights = table(&file);
    let added = table(exclusion)["operations"]
        .as_array()
        .expect("liste")
        .clone();
    let operations = rights["operations"].as_array_mut().expect("liste");
    operations.extend(added);
    write(&file, rights.to_string());
}

/// Relais d'un lien : passe au port `to_b` ce qui vient de `from_c` ; tout autre datagramme est
/// perdu.
fn one_way(relay: u16, from_c: u16, to_b: u16) {
    let socket = UdpSocket::bind(("127.0.0.1", relay)).expect("relais");
    socket
        .set_read_timeout(Some(Duration::from_millis(100)))
        .expect("délai");
    thread::spawn(move || {
        let started = Instant::now();
        let mut datagram = [0; 2048];
        while started.elapsed() < 4 * LIMIT {
            if let Ok((length, from)) = socket.recv_from(&mut datagram) {
                if from.port() == from_c {
                    let _ = socket.send_to(&datagram[..length], ("127.0.0.1", to_b));
                }
            }
        }
    });
}

/// Chaîne `a`, `b`, `c` où `c` ne reçoit rien : il garde son ancien fichier et n'apprend jamais
/// sa révocation. `a`, relancé, la porte si `revoked` ; `b` est ensuite relancé avec son fichier
/// d'avant, puis `c` écrit.
fn a_write_after_the_relaunch_of_a(revoked: bool) {
    let dir = chain::trial(3);
    let ports = on_free_ports(&[&dir], &chain::NAMES);
    let relay = free_port();
    let (to_b, from_c) = (ports[2], ports[3]);
    for (node, remote) in [("b", from_c), ("c", to_b)] {
        change(
            &dir.join(node).join("node.toml"),
            &format!("remote = \"127.0.0.1:{remote}\""),
            &format!("remote = \"127.0.0.1:{relay}\""),
        );
    }
    one_way(relay, from_c, to_b);
    let [a, b, mut c] = ["a", "b", "c"].map(|node| started(&dir, node));
    read_by(&mut c, "c", &[&a, &b]);

    stopped(a);
    if revoked {
        add_to_rights(&dir, "a", &exclusion_of(&dir, chain::NODES[2]));
    }
    let mut a = started(&dir, "a");
    if revoked {
        // `b`, jamais relancé et au fichier inchangé, retire l'écriture postérieure à l'horizon.
        b.next(r#""type":"retracted""#);
    }
    // Le fichier de `b`, resté sans la révocation, ne la défait pas.
    let rights = std::fs::read(dir.join("b/rights.toml")).expect("droits");
    stopped(b);
    let b = started(&dir, "b");
    assert_eq!(
        std::fs::read(dir.join("b/rights.toml")).expect("droits"),
        rights
    );
    c.send(&write_line("apres", "state/mode/apres", "flash", "x"));
    // `c` l'accepte : il ne sait rien de sa révocation.
    c.next(r#""type":"written","id":"apres""#);
    if !revoked {
        b.next("state/mode/apres");
        return;
    }
    // Un repère parti après : quand `b` le rend, il a traité ce que `c` avait envoyé avant, sauf si
    // le relais l'a doublé, ce que rien n'exclut.
    a.send(&write_line("repere", "state/mode/repere", "flash", "x"));
    loop {
        let line = b.next("");
        assert!(!line.contains("state/mode/apres"), "{line}");
        if line.contains("state/mode/repere") {
            break;
        }
    }
}

#[test]
fn a_revocation_added_to_one_file_reaches_the_others() {
    a_write_after_the_relaunch_of_a(true);
}

#[test]
fn without_the_revocation_the_later_write_is_read() {
    a_write_after_the_relaunch_of_a(false);
}

/// `reader` rend le repère que `writer` écrit maintenant sans avoir rendu `absent` avant lui,
/// sauf si le repère a doublé ce qui était parti plus tôt, ce que rien n'exclut.
fn not_read_before_a_mark(writer: &mut Program, mark: &str, reader: &Program, absent: &str) {
    let entity = format!("state/mode/{mark}");
    writer.send(&write_line(mark, &entity, "flash", "x"));
    loop {
        let line = reader.next("");
        assert!(!line.contains(absent), "{line}");
        if line.contains(&entity) {
            break;
        }
    }
}

/// Chaîne `a` à `e`, `c` exclue et ne recevant plus rien : elle reliait seule les deux côtés. Les
/// lignes ajoutées à `a` ne valent que de son côté ; ajoutées aussi à `d`, plus personne ne lit
/// `c`.
#[test]
fn an_excluded_middle_of_a_chain_needs_the_lines_on_each_side() {
    let dir = chain::trial(5);
    let ports = on_free_ports(&[&dir], &chain::NAMES);
    // Ce que `b` puis `d` envoient à `c` est perdu ; l'autre sens passe.
    for (neighbour, of_c, of_neighbour) in [("b", 3, 2), ("d", 4, 5)] {
        let relay = free_port();
        for (node, remote) in [("c", ports[of_neighbour]), (neighbour, ports[of_c])] {
            change(
                &dir.join(node).join("node.toml"),
                &format!("remote = \"127.0.0.1:{remote}\""),
                &format!("remote = \"127.0.0.1:{relay}\""),
            );
        }
        one_way(relay, ports[of_c], ports[of_neighbour]);
    }
    let [mut a, b, mut c, d, mut e] = chain::NAMES.map(|node| started(&dir, node));
    let exclusion = exclusion_of(&dir, chain::NODES[2]);

    stopped(a);
    add_to_rights(&dir, "a", &exclusion);
    a = started(&dir, "a");
    c.send(&write_line("un", "state/mode/un", "flash", "x"));
    c.next(r#""type":"written","id":"un""#);
    d.next("state/mode/un");
    e.next("state/mode/un");
    not_read_before_a_mark(&mut a, "repere-a", &b, "state/mode/un");

    stopped(d);
    add_to_rights(&dir, "d", &exclusion);
    let mut d = started(&dir, "d");
    e.next(r#""type":"retracted""#);
    c.send(&write_line("deux", "state/mode/deux", "flash", "x"));
    c.next(r#""type":"written","id":"deux""#);
    not_read_before_a_mark(&mut a, "repere-b", &b, "state/mode/deux");
    not_read_before_a_mark(&mut d, "repere-d", &e, "state/mode/deux");
    not_read_before_a_mark(&mut e, "repere-e", &d, "state/mode/deux");
}

/// Nombre d'opérations de registre au journal de `a`.
fn registry_operations(journal: &Journal) -> usize {
    let keys = journal.store.sync_keys(None, 100).expect("lecture");
    keys.iter()
        .filter_map(|key| journal.store.get(&key.id).expect("lecture"))
        .filter(|op| op.op().id().cell() == "_mx")
        .count()
}

fn journal_of_a(dir: &Path) -> Journal {
    journal(&dir.join("a/journal.redb"))
}

/// Les trois droits de chacun des deux nœuds d'un essai.
fn assert_journal_holds_the_rights(dir: &Path) {
    assert_eq!(registry_operations(&journal_of_a(dir)), 6);
}

/// `run` sans section `[tak]` : le démarrage commun aux deux modes.
fn run_once(config: &Path) {
    let no_spawn = no_spawn();
    let mut program = program::Program::run(config);
    drop(no_spawn);
    program.wait_for("nœud lancé");
    let ended = program.stop(Signal::TERM);
    assert_eq!(ended.code, Some(0), "{}", ended.said);
}

/// Un journal déjà garni, sans les droits, comme en laissait la version d'avant.
#[test]
fn rights_are_added_to_a_journal_that_already_holds_data() {
    let (dir, [a, _]) = essai();
    // Le premier lancement laisse le fichier d'époque, sans lequel un journal est refusé.
    run_once(&a);
    std::fs::remove_file(dir.join("a/journal.redb")).expect("retrait");
    let (entity, payload) = (
        "/t1/c1/state/mode/a".parse().expect("nom"),
        b"avant".to_vec(),
    );
    let op = Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(wall_time().0 << 16),
        key(NODE_A),
        Priority::Routine,
        payload,
    )
    .expect("opération");
    let op = open(seal(&op, &signer(NODE_A)).expect("scellement")).expect("ouverture");
    let id = op.id();
    let mut journal = journal_of_a(&dir);
    journal.store.insert(op).expect("insertion");
    journal.store.commit().expect("validation");
    drop(journal);
    run_once(&a);

    assert_journal_holds_the_rights(&dir);
    let journal = journal_of_a(&dir);
    assert!(journal.store.get(&id).expect("lecture").is_some());
}

#[test]
fn the_rights_come_back_after_reset_journal() {
    let (dir, [a, _]) = essai();
    run_once(&a);
    std::fs::write(dir.join("a/journal.redb"), b"abime").expect("journal");
    let reset = [
        "reset-journal".as_ref(),
        a.as_os_str(),
        "--accept-loss".as_ref(),
    ];
    let (code, said) = command(&reset);
    assert_eq!(code, Some(0), "{said}");
    run_once(&a);
    assert_journal_holds_the_rights(&dir);
}

/// L'avertissement que rien ne peut afficher arrête le démarrage avant que les droits soient
/// rangés.
#[test]
fn the_reset_warning_comes_before_the_rights() {
    let (dir, [a, _]) = essai();
    run_once(&a);
    let path = dir.join("a/journal.redb");
    std::fs::write(&path, b"abime").expect("écriture");
    let no_spawn = no_spawn();
    drop(RedbStore::reset(&path, "t1", key(NODE_A)).expect("remise à zéro"));
    let full = std::fs::File::options()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full");
    let program = program::Program::with_errors_to(&a, full);
    drop(no_spawn);
    assert_eq!(program.end().code, Some(1));
    let journal = journal_of_a(&dir);
    assert!(journal.store.pending_reset().is_some());
    assert_eq!(registry_operations(&journal), 0);
}

/// Un essai de trois nœuds `a`, `b`, `c` en chaîne, en mode `noise`, sur des ports libres.
fn noise_chain() -> (PathBuf, [PathBuf; 3]) {
    let dir = chain::trial(3);
    on_free_ports(&[&dir], &chain::NAMES);
    let files = ["a", "b", "c"].map(|node| dir.join(node).join("node.toml"));
    for file in &files {
        mode_noise::to_noise(file);
    }
    (dir, files)
}

fn ready(config: &Path) -> Program {
    let program = Program::run(config);
    program.next(r#""type":"ready""#);
    program
}

/// `from` écrit `text` sous `entity`, et `to` le lit.
fn crosses(from: &mut Program, to: &Program, entity: &str, text: &str) {
    from.send(&write_line(text, entity, "routine", text));
    from.next(&format!(r#""type":"written","id":"{text}""#));
    to.next(&format!(r#""text":"{text}""#));
}

#[test]
fn in_noise_mode_each_of_two_programs_reads_what_the_other_writes() {
    let (_, [a, b]) = essai();
    mode_noise::to_noise(&a);
    mode_noise::to_noise(&b);
    let mut writer = ready(&a);
    let mut reader = ready(&b);
    crosses(&mut writer, &reader, "state/mode/a", "de-a");
    crosses(&mut reader, &writer, "state/mode/b", "de-b");
}

#[test]
fn in_noise_mode_two_nodes_exchange_beside_a_neighbor_that_is_absent() {
    let (_, [a, b, _]) = noise_chain();
    let mut a = ready(&a);
    let mut b = ready(&b);
    crosses(&mut a, &b, "state/mode/a", "de-a");
    crosses(&mut b, &a, "state/mode/b", "de-b");
}

#[test]
fn in_noise_mode_a_neighbor_given_a_wrong_key_does_not_stop_the_two_others() {
    let (_, [a, b, c]) = noise_chain();
    // `c` attend à la place de `b` une clé qui n'est pas la sienne.
    change(&c, &common::hex(&key(NODE_B).0), &common::hex(&key(0x99).0));
    let _wrong = ready(&c);
    let mut a = ready(&a);
    let mut b = ready(&b);
    crosses(&mut a, &b, "state/mode/a", "de-a");
    crosses(&mut b, &a, "state/mode/b", "de-b");
}

#[test]
fn in_noise_mode_a_restarted_node_gets_the_link_back_and_misses_nothing() {
    let (_, [a, b]) = essai();
    mode_noise::to_noise(&a);
    mode_noise::to_noise(&b);
    let mut writer = ready(&a);
    let reader = ready(&b);
    crosses(&mut writer, &reader, "state/mode/a", "avant");
    reader.signal(Signal::TERM);
    let (status, said) = reader.end();
    assert_eq!(status.code(), Some(0), "{said}");
    for (entity, text) in [("state/mode/x", "pendant-1"), ("state/mode/y", "pendant-2")] {
        writer.send(&write_line(text, entity, "routine", text));
        writer.next(&format!(r#""type":"written","id":"{text}""#));
    }
    let reader = ready(&b);
    let mut wanted = vec!["pendant-1", "pendant-2"];
    while !wanted.is_empty() {
        let line = reader.next(r#""type":"data""#);
        wanted.retain(|text| !line.contains(&format!(r#""text":"{text}""#)));
    }
    let mut reader = reader;
    crosses(&mut reader, &writer, "state/mode/b", "apres");
}
