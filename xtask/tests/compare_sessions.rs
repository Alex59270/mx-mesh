//! `compare-sessions` jugé par le binaire : tableau comparatif entre séances, calculé sur des
//! fichiers de sortie de banc écrits à la main (valeurs choisies, attendus donnés en littéraux).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

fn session(name: &str, content: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("compare-sessions");
    fs::create_dir_all(&dir).expect("création du dossier d'essai");
    let path = dir.join(name);
    fs::write(&path, content).expect("écriture de la séance");
    path
}

fn run(files: &[&PathBuf]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("compare-sessions")
        .args(files)
        .output()
        .expect("lancement de xtask")
}

const S1: &str = "bruit de cargo sans mesure\n\
obs forme 0 N=1 base                 médiane    50.00 us  p99    60.00 us | ops/s médiane 20000 p99 16666 | par exécution\n\
obs forme 0 N=1 moteur               médiane    53.00 us  p99    64.00 us | ops/s médiane 18867 p99 15625 | par exécution\n";
const S2: &str =
    "obs forme 0 N=1 moteur               médiane    56.50 us  p99    61.00 us | ops/s\n\
obs forme 0 N=1 base                 médiane    51.00 us  p99    66.00 us | ops/s\n";

#[test]
fn table_gives_median_and_p99_per_session_and_the_spread_between_sessions() {
    let (a, b) = (session("s1.txt", S1), session("s2.txt", S2));
    let output = run(&[&a, &b]);
    assert!(output.status.success(), "{output:?}");
    let table = String::from_utf8_lossy(&output.stdout);
    let expected = "\
| mesure | méd S1 | méd S2 | écart méd | p99 S1 | p99 S2 | écart p99 |
|---|---|---|---|---|---|---|
| obs forme 0 N=1 base | 50.00 | 51.00 | 1.00 | 60.00 | 66.00 | 6.00 |
| obs forme 0 N=1 moteur | 53.00 | 56.50 | 3.50 | 64.00 | 61.00 | 3.00 |
";
    assert_eq!(table, expected);
}

#[test]
fn fewer_than_two_sessions_is_a_usage_error() {
    let a = session("seule.txt", S1);
    let output = run(&[&a]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("compare-sessions"));
}

#[test]
fn a_measure_missing_from_a_session_fails_and_names_it() {
    let a = session("complete.txt", S1);
    let b = session(
        "partielle.txt",
        "obs forme 0 N=1 base médiane 51.00 us  p99 66.00 us | x\n",
    );
    let output = run(&[&a, &b]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("obs forme 0 N=1 moteur"), "{stderr}");
}

#[test]
fn a_session_without_any_measure_fails() {
    let a = session("pleine.txt", S1);
    let b = session("vide.txt", "rien\n");
    assert_eq!(run(&[&a, &b]).status.code(), Some(1));
}
