//! Le programme : commandes, sorties et codes de retour.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::{certificate, empty_dir, hex, key, seed, trial, write, ADMIN, NODE_A, PSK};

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
    use matrix::mx_crypto::Ed25519Signer;
    use matrix::ports::Signer;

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

/// Tous les fichiers sous `dir`, avec leur contenu ; les liens symboliques vers un dossier ne sont
/// pas suivis.
fn contents(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(dir).expect("dossier") {
        let entry = entry.expect("entrée");
        let path = entry.path();
        if entry.file_type().expect("type").is_dir() {
            found.extend(contents(&path));
        } else if !path.is_dir() {
            let bytes = std::fs::read(&path).expect("lecture");
            found.insert(path, bytes);
        }
    }
    found
}

/// Change dans `dir/node.toml` la ligne qui commence par `name`.
fn set(dir: &Path, name: &str, value: &str) {
    let file = dir.join("node.toml");
    let text = std::fs::read_to_string(&file).expect("configuration");
    let prefix = format!("{name} = ");
    assert!(text.lines().any(|line| line.starts_with(&prefix)), "{name}");
    let text: String = text
        .lines()
        .map(|line| match line.starts_with(&prefix) {
            true => format!("{prefix}\"{value}\"\n"),
            false => format!("{line}\n"),
        })
        .collect();
    write(&file, text);
}

/// Un nœud `a` avec un journal et une section `[tak]` complète.
fn node_with_every_file() -> PathBuf {
    let dir = trial().join("a");
    write(&dir.join("journal.redb"), b"journal");
    let (certificate, key) = certificate();
    std::fs::create_dir(dir.join("tak")).expect("dossier");
    write(&dir.join("tak/ca.pem"), &certificate);
    write(&dir.join("tak/client.pem"), &certificate);
    write(&dir.join("tak/client.key"), &key);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(dir.join("tak/client.key"), mode).expect("mode");
    }
    let mut text = std::fs::read_to_string(dir.join("node.toml")).expect("configuration");
    text.push_str(
        "\n[tak]\nconnection = \"tak-a\"\naddress = \"tak.test:8089\"\n\
         server_name = \"tak.test\"\nauthorities = \"tak/ca.pem\"\n\
         certificate = \"tak/client.pem\"\nkey = \"tak/client.key\"\n",
    );
    write(&dir.join("node.toml"), text);
    dir
}

/// `check` et `reset-epoch` refusent `epoch_file`, et aucun fichier de `dir` ne change.
fn refused_by_both(dir: &Path, epoch_file: &str) {
    set(dir, "epoch_file", epoch_file);
    let before = contents(dir);
    let file = dir.join("node.toml");
    let check: [&std::ffi::OsStr; 2] = ["check".as_ref(), file.as_ref()];
    let reset: [&std::ffi::OsStr; 3] =
        ["reset-epoch".as_ref(), file.as_ref(), "--new-key".as_ref()];
    for arguments in [&check[..], &reset[..]] {
        let (output, _, stderr) = mx_node(arguments);
        assert_eq!(contents(dir), before, "{epoch_file} : {arguments:?}");
        assert_eq!(output.status.code(), Some(1), "{epoch_file} : {stderr}");
        assert!(stderr.contains("autre fichier du nœud"), "{stderr}");
    }
}

#[test]
fn an_epoch_file_that_is_another_file_of_the_node_is_refused_and_nothing_is_written() {
    for name in [
        "link.key",
        "identity.key",
        "rights.toml",
        "node.toml",
        "journal.redb",
        "tak/ca.pem",
        "tak/client.pem",
        "tak/client.key",
        "./link.key",
        "../a/link.key",
        "tak/../identity.key",
    ] {
        refused_by_both(&node_with_every_file(), name);
    }
}

#[test]
fn a_journal_not_yet_created_is_not_taken_as_epoch_file() {
    let dir = node_with_every_file();
    std::fs::remove_file(dir.join("journal.redb")).expect("retrait");
    refused_by_both(&dir, "tak/../journal.redb");
}

#[test]
fn an_epoch_file_whose_companions_are_other_files_is_refused() {
    for suffix in [".new", ".lock"] {
        let dir = node_with_every_file();
        let key = format!("x{suffix}");
        std::fs::rename(dir.join("link.key"), dir.join(&key)).expect("renommage");
        set(&dir, "key_file", &key);
        refused_by_both(&dir, "x");
    }
}

#[cfg(unix)]
#[test]
fn a_symbolic_or_hard_link_does_not_hide_another_file_of_the_node() {
    use std::os::unix::fs::symlink;
    // Un dossier, puis le fichier lui-même, atteints par un lien symbolique.
    let dir = node_with_every_file();
    symlink(".", dir.join("ici")).expect("lien");
    refused_by_both(&dir, "ici/link.key");
    let dir = node_with_every_file();
    symlink("link.key", dir.join("detour")).expect("lien");
    refused_by_both(&dir, "detour");
    // La clé désignée par un lien, et le fichier d'époque par son nom.
    let dir = node_with_every_file();
    std::fs::rename(dir.join("link.key"), dir.join("vraie.key")).expect("renommage");
    symlink("vraie.key", dir.join("link.key")).expect("lien");
    refused_by_both(&dir, "vraie.key");
    refused_by_both(&dir, "link.key");
    // Un lien dur vers la clé.
    let dir = node_with_every_file();
    std::fs::hard_link(dir.join("link.key"), dir.join("dur")).expect("lien dur");
    refused_by_both(&dir, "dur");
}

#[test]
fn every_file_in_place_with_an_epoch_file_of_its_own_is_accepted() {
    let file = node_with_every_file().join("node.toml");
    let (checked, _, stderr) = mx_node(&["check".as_ref(), file.as_ref()]);
    assert!(checked.status.success(), "{stderr}");
}
