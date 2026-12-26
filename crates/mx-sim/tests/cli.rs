//! Programme `mx-sim` : arguments, fichier de trace et messages d'erreur.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use mx_sim::scenario::Scenario;

const REFERENCE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/scenarios/reference-3-noeuds.toml"
);

fn mx_sim(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mx-sim"))
        .args(args)
        .output()
        .expect("lancement")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn scratch(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)
}

fn library_trace(seed: u64) -> Vec<u8> {
    let toml = std::fs::read_to_string(REFERENCE).expect("scénario");
    let mut bytes = Vec::new();
    Scenario::parse(&toml)
        .expect("lu")
        .run_traced(seed, &mut bytes)
        .expect("trace");
    bytes
}

#[test]
fn trace_writes_what_the_library_writes_for_the_asked_seed() {
    let file = scratch("seed-4.ndjson");
    let path = file.to_str().expect("chemin");
    let output = mx_sim(&[REFERENCE, "--seed", "4", "--trace", path]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(std::fs::read(&file).expect("trace"), library_trace(4));
    assert!(text(&output.stdout).contains("graine 4"));
}

#[test]
fn without_a_seed_the_first_one_of_the_scenario_runs() {
    let file = scratch("seed-default.ndjson");
    let path = file.to_str().expect("chemin");
    let output = mx_sim(&["--trace", path, REFERENCE]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(std::fs::read(&file).expect("trace"), library_trace(1));
}

#[test]
fn without_trace_only_the_summary_is_printed() {
    let output = mx_sim(&[REFERENCE]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let summary = text(&output.stdout);
    for expected in [
        "reference-3-noeuds",
        "graine 1",
        "journaux identiques : oui",
        "états identiques : oui",
        "t_converge : ",
    ] {
        assert!(summary.contains(expected), "{expected} : {summary}");
    }
}

#[test]
fn a_bad_call_is_refused_with_a_message_and_without_panic() {
    let invalid = scratch("invalid.toml");
    std::fs::write(&invalid, "format_version = 1").expect("écriture");
    let invalid = invalid.to_str().expect("chemin");
    let no_dir = scratch("absent/trace.ndjson");
    let no_dir = no_dir.to_str().expect("chemin");
    let cases: [(&[&str], &str); 9] = [
        (&[], "usage"),
        (&["absent.toml"], "absent.toml"),
        (&[invalid], "scénario illisible"),
        (&[REFERENCE, "--seed", "abc"], "graine illisible : abc"),
        (&[REFERENCE, "--seed", "-1"], "graine illisible : -1"),
        (&[REFERENCE, "--seed"], "--seed : valeur attendue"),
        (&[REFERENCE, "--trace"], "--trace : valeur attendue"),
        (&[REFERENCE, "--verbose"], "argument inconnu : --verbose"),
        (&[REFERENCE, "--trace", no_dir], "trace.ndjson"),
    ];
    for (args, message) in cases {
        let output = mx_sim(args);
        let error = text(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args:?} : {error}");
        assert!(error.contains(message), "{args:?} : {error}");
        assert!(!error.contains("panicked"), "{error}");
    }
}
