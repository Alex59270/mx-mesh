//! Un processus qui écrit dans le journal est tué pour de bon, sur le vrai disque. Le fils
//! n'annonce une opération qu'après sa validation : tout ce qu'il a annoncé se retrouve.
//!
//! `kill` laisse intact le cache du système : ce n'est pas une coupure de courant.

mod common;

use std::io::{self, BufRead, BufReader, Lines, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use common::{open, Scratch};
use mx_core::{splitmix64, Hlc, Operation, Priority, UnixMillis, VerifiedOp};
use mx_crypto::{seal, Ed25519Signer};
use mx_ports::{Inserted, Signer, Store};

const JOURNAL: &str = "MX_STORE_REDB_CHILD";
const FIRST: &str = "MX_STORE_REDB_CHILD_FIRST";
/// Écritures d'un fils que personne ne tue.
const WRITES: u64 = 10_000;
/// Tours toujours joués.
const ROUNDS: u64 = 40;
/// Morts exigées pendant l'écriture de la reprise.
const RECOVERY_KILLS: u32 = 3;
/// Tours au plus, quand les premiers n'ont pas donné ces morts.
const MOST_ROUNDS: u64 = 400;

fn operation(number: u64) -> VerifiedOp {
    let signer = Ed25519Signer::from_seed([1; 32]);
    let op = Operation::new(
        format!("/t1/c1/state/track/{number}").parse().expect("nom"),
        Vec::new(),
        Hlc::default()
            .local_write(UnixMillis(number + 1))
            .expect("horloge"),
        signer.public_key(),
        Priority::Routine,
        b"v".to_vec(),
    )
    .expect("opération");
    mx_crypto::open(seal(&op, &signer).expect("scellement")).expect("ouverture")
}

fn say(line: &str) {
    let mut out = io::stdout();
    // Le saut initial détache la ligne de ce que le harnais a pu écrire.
    writeln!(out, "\n{line}").expect("sortie");
    out.flush().expect("sortie");
}

/// Le processus que les autres tests lancent et tuent.
#[test]
#[ignore = "processus fils d'un autre test"]
fn child_writes_operations() {
    let Some(path) = std::env::var_os(JOURNAL) else {
        return;
    };
    let first: u64 = std::env::var(FIRST)
        .expect("premier numéro")
        .parse()
        .expect("numéro");
    say("opening");
    let mut store = open(Path::new(&path));
    say("opened");
    for number in first..first + WRITES {
        assert_eq!(store.insert(operation(number)), Ok(Inserted::New));
        store.commit().expect("validation");
        say(&format!("op {number}"));
    }
}

struct Writer {
    process: Child,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Writer {
    fn spawn(path: &Path, first: u64) -> Self {
        let mut process = Command::new(std::env::current_exe().expect("binaire de test"))
            .args(["--exact", "child_writes_operations"])
            .args(["--ignored", "--nocapture"])
            .env(JOURNAL, path)
            .env(FIRST, first.to_string())
            .stdout(Stdio::piped())
            // Sa panique doit se voir quand le test échoue.
            .stderr(Stdio::inherit())
            .spawn()
            .expect("fils");
        let lines = BufReader::new(process.stdout.take().expect("sortie")).lines();
        Self { process, lines }
    }

    /// Lit jusqu'à la ligne `wanted` comprise, ou jusqu'à la fin du fils.
    fn read_until(&mut self, mut wanted: impl FnMut(&str) -> bool) -> Vec<String> {
        let mut read = Vec::new();
        for line in self.lines.by_ref().map_while(Result::ok) {
            let done = wanted(&line);
            read.push(line);
            if done {
                break;
            }
        }
        read
    }

    /// Tue le fils et rend tout ce qu'il avait encore écrit.
    fn kill(mut self) -> Vec<String> {
        self.process.kill().expect("arrêt");
        let rest = self.lines.map_while(Result::ok).collect();
        self.process.wait().expect("fin");
        rest
    }
}

fn announced(lines: &[String]) -> impl Iterator<Item = u64> + '_ {
    lines
        .iter()
        .filter_map(|line| line.strip_prefix("op ")?.parse().ok())
}

/// Ouvre le journal de `path`, vérifie qu'il porte chaque opération annoncée, et rend la durée de
/// l'ouverture.
fn check(path: &Path, numbers: &[u64], round: u64) -> Duration {
    let started = Instant::now();
    let store = open(path);
    let opening = started.elapsed();
    for number in numbers {
        let held = store.get(&operation(*number).id()).expect("lecture");
        assert!(
            held.is_some(),
            "tour {round} : l'opération {number}, annoncée, est perdue"
        );
    }
    opening
}

/// Lance un fils, le tue après `writes` annonces, et rend les numéros annoncés.
fn killed_after(path: &Path, first: u64, writes: usize, round: u64) -> Vec<u64> {
    let mut writer = Writer::spawn(path, first);
    let mut seen = 0;
    let mut lines = writer.read_until(|line| {
        seen += usize::from(line.starts_with("op "));
        seen == writes
    });
    lines.extend(writer.kill());
    let numbers: Vec<u64> = announced(&lines).collect();
    assert!(
        numbers.len() >= writes,
        "tour {round} : le fils n'a pas écrit : {lines:?}"
    );
    numbers
}

/// Les tours pairs tuent pendant l'écriture ; les impairs visent l'ouverture qui suit, à un instant
/// tiré au sort dans la durée qu'a prise la même reprise sur une copie. Le contrôle après un tour
/// pair se fait sur cette copie : ouvrir le journal lui-même achèverait la reprise avant qu'on la
/// coupe. Une mort « en pleine reprise » laisse un fichier changé et pas d'annonce d'ouverture. Elle
/// dépend de la charge de la machine : au-delà de `ROUNDS`, les tours continuent jusqu'à en avoir
/// `RECOVERY_KILLS`, sans dépasser `MOST_ROUNDS`.
#[test]
fn a_killed_process_never_loses_a_committed_operation() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let mut numbers = Vec::new();
    let mut recovery = Duration::ZERO;
    let mut killed_in_recovery = 0;
    let mut round = 0;
    while round < ROUNDS || (killed_in_recovery < RECOVERY_KILLS && round < MOST_ROUNDS) {
        let first = round * WRITES;
        if round % 2 == 0 {
            let writes = 1 + usize::try_from(round / 2 % 7).expect("nombre");
            numbers.extend(killed_after(&path, first, writes, round));
            let copy = scratch.path();
            std::fs::copy(&path, &copy).expect("copie");
            recovery = check(&copy, &numbers, round);
        } else {
            let before = std::fs::read(&path).expect("lecture");
            let mut writer = Writer::spawn(&path, first);
            let mut lines = writer.read_until(|line| line == "opening");
            assert_eq!(
                lines.last().map(String::as_str),
                Some("opening"),
                "tour {round}"
            );
            let thousandths = u32::try_from(splitmix64(round) % 1_000).expect("millièmes");
            std::thread::sleep(recovery * thousandths / 1_000);
            lines.extend(writer.kill());
            let opened = lines.iter().any(|line| line == "opened");
            let changed = std::fs::read(&path).expect("lecture") != before;
            killed_in_recovery += u32::from(!opened && changed);
            numbers.extend(announced(&lines));
            check(&path, &numbers, round);
        }
        round += 1;
    }
    // Sans cela, la machine aurait tué chaque fils avant la première écriture de la reprise, ou
    // après la fin de l'ouverture, et la reprise ne serait pas éprouvée.
    assert!(
        killed_in_recovery >= RECOVERY_KILLS,
        "{killed_in_recovery} morts pendant l'écriture de la reprise en {round} tours, \
         {RECOVERY_KILLS} exigées"
    );
}

#[test]
fn the_first_committed_operation_survives_a_kill_right_after_the_creation() {
    let scratch = Scratch::new();
    for round in 0..8 {
        let path = scratch.path();
        let numbers = killed_after(&path, 0, 1, round);
        assert!(path.exists(), "tour {round}");
        check(&path, &numbers, round);
    }
}
