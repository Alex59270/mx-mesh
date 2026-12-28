//! Le programme : commandes, sorties et codes de retour.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;

use std::process::{Command, Output};

use common::{empty_dir, hex, key, seed, trial, write, ADMIN, NODE_A, PSK};
use matrix::mx_crypto::Ed25519Signer;
use matrix::ports::Signer;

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
        // La clé publique est celle que `rights` affiche, à côté du nom de son dossier.
        let identity = std::fs::read(dir.join(node).join("identity.key")).expect("clé");
        let signer = Ed25519Signer::from_seed(identity.try_into().expect("32 octets"));
        let public = hex(&signer.public_key().0);
        assert!(stdout.contains(&format!("{node} : {public}")), "{stdout}");
        let file = dir.join(node).join("node.toml");
        let (checked, said, stderr) = mx_node(&["check".as_ref(), file.as_ref()]);
        assert!(checked.status.success(), "{stderr}");
        assert!(said.contains(&public), "{said}");
        for secret in [
            "admin/anchor.key",
            "a/identity.key",
            "b/identity.key",
            "a/link.key",
        ] {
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
    assert!(stdout.contains("aead_psk"), "{stdout}");
    assert!(stdout.contains("Serveur TAK : aucun"), "{stdout}");
    // Ni époque prise, ni verrou, ni journal.
    for name in ["link.epoch", "link.epoch.lock", "journal.redb"] {
        assert!(!file.with_file_name(name).exists(), "{name}");
    }
}

#[test]
fn a_lost_epoch_file_is_recreated_only_with_the_confirmation() {
    let dir = trial().join("a");
    let (file, epoch) = (dir.join("node.toml"), dir.join("link.epoch"));
    write(&dir.join("journal.redb"), b"journal");
    let reset = |more: &[&str]| {
        let mut arguments: Vec<&std::ffi::OsStr> = vec!["reset-epoch".as_ref(), file.as_ref()];
        arguments.extend(more.iter().map(std::ffi::OsStr::new));
        mx_node(&arguments)
    };

    let (refused, stdout, stderr) = reset(&[]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(stdout.is_empty() && !epoch.exists());
    for said in ["--new-key", "clé partagée", "ne peut pas le vérifier"] {
        assert!(stderr.contains(said), "{said} : {stderr}");
    }
    assert_eq!(reset(&["--yes"]).0.status.code(), Some(2));
    assert!(!epoch.exists());

    let (done, stdout, stderr) = reset(&["--new-key"]);
    assert!(done.status.success(), "{stderr}");
    assert!(stdout.contains("ne peut pas le vérifier"), "{stdout}");
    assert!(epoch.exists());
    assert_eq!(
        std::fs::read(dir.join("journal.redb")).expect("journal"),
        b"journal"
    );
    assert!(!format!("{stdout}{stderr}").contains(&hex(&seed(PSK))));

    let written = std::fs::read(&epoch).expect("époque");
    let (healthy, _, stderr) = reset(&["--new-key"]);
    assert_eq!(healthy.status.code(), Some(1));
    assert!(stderr.contains("sain"), "{stderr}");
    assert_eq!(std::fs::read(&epoch).expect("époque"), written);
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
