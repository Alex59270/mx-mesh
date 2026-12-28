//! Le programme : commandes, sorties et codes de retour.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;

use std::process::{Command, Output};

use common::{empty_dir, hex, key, seed, trial, ADMIN, NODE_A};

fn mx_node(arguments: &[&std::ffi::OsStr]) -> (Output, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_mx-node"))
        .args(arguments)
        .output()
        .expect("lancement");
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).expect("UTF-8");
    let (stdout, stderr) = (text(&output.stdout), text(&output.stderr));
    (output, stdout, stderr)
}

#[cfg(unix)]
#[test]
fn create_then_check_accepts_both_nodes_and_shows_no_secret() {
    let dir = empty_dir().join("essai");
    let (created, stdout, _) = mx_node(&[
        "create".as_ref(),
        dir.as_ref(),
        "t1".as_ref(),
        "c1".as_ref(),
    ]);
    assert!(created.status.success());
    for node in ["a", "b"] {
        let file = dir.join(node).join("node.toml");
        let (checked, said, stderr) = mx_node(&["check".as_ref(), file.as_ref()]);
        assert!(checked.status.success(), "{stderr}");
        for secret in ["admin/anchor.key", "a/identity.key", "b/identity.key"] {
            let secret = hex(&std::fs::read(dir.join(secret)).expect("clé"));
            assert!(!format!("{stdout}{said}{stderr}").contains(&secret));
        }
    }
}

#[cfg(not(unix))]
#[test]
fn create_is_refused_outside_unix_and_writes_nothing() {
    let dir = empty_dir().join("essai");
    let (created, _, stderr) = mx_node(&[
        "create".as_ref(),
        dir.as_ref(),
        "t1".as_ref(),
        "c1".as_ref(),
    ]);
    assert_eq!(created.status.code(), Some(1));
    assert!(stderr.contains("Unix"), "{stderr}");
    assert!(!dir.exists());
}

#[test]
fn rights_prints_the_content_in_clear() {
    let file = trial().join("a/rights.toml");
    let (output, stdout, stderr) = mx_node(&["rights".as_ref(), file.as_ref()]);
    assert!(output.status.success(), "{stderr}");
    assert!(stdout.contains(&hex(&key(ADMIN).0)), "{stdout}");
    assert!(stdout.contains(&format!(
        "droit d'écrire pour {} sous c1/obs",
        hex(&key(NODE_A).0)
    )));
    assert!(!stdout.contains(&hex(&seed(ADMIN))));
}

#[test]
fn check_says_what_it_did_not_do() {
    let file = trial().join("a/node.toml");
    let (output, stdout, stderr) = mx_node(&["check".as_ref(), file.as_ref()]);
    assert!(output.status.success(), "{stderr}");
    assert!(stdout.contains("non ouvert"), "{stdout}");
    assert!(stdout.contains("Serveur TAK : aucun"), "{stdout}");
}

#[test]
fn a_refusal_goes_to_the_error_output_with_code_1() {
    let file = empty_dir().join("absent.toml");
    for command in ["check", "rights"] {
        let (output, stdout, stderr) = mx_node(&[command.as_ref(), file.as_ref()]);
        assert_eq!(output.status.code(), Some(1));
        assert!(stdout.is_empty());
        assert!(stderr.contains("absent.toml"), "{stderr}");
    }
}

#[test]
fn an_unknown_command_prints_the_usage_with_code_2() {
    for arguments in [&["autre"][..], &[], &["check"], &["autre", "x"]] {
        let arguments: Vec<&std::ffi::OsStr> = arguments.iter().map(AsRef::as_ref).collect();
        let (output, _, stderr) = mx_node(&arguments);
        assert_eq!(output.status.code(), Some(2));
        assert!(stderr.contains("usage"), "{stderr}");
    }
}
