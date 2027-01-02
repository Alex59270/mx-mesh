//! `mx-node init` : la clé d'une machine, créée sur elle.

#[expect(dead_code, reason = "cet essai ne prend qu'une partie des aides")]
mod common;

use std::ffi::OsStr;
#[cfg(unix)]
use std::path::Path;
use std::process::{Command, Output};

use common::empty_dir;
#[cfg(unix)]
use common::{hex, rights_text, seed, signed, signer, write, ADMIN, PSK};

fn mx_node(arguments: &[&OsStr]) -> (Output, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_mx-node"))
        .args(arguments)
        .output()
        .expect("lancement");
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).expect("UTF-8");
    let (stdout, stderr) = (text(&output.stdout), text(&output.stderr));
    (output, stdout, stderr)
}

/// La clé publique dérivée de `identity.key`, en hexadécimal.
#[cfg(unix)]
fn derived(directory: &Path) -> String {
    use matrix::mx_crypto::Ed25519Signer;
    use matrix::ports::Signer;

    let seed = std::fs::read(directory.join("identity.key")).expect("clé");
    let signer = Ed25519Signer::from_seed(seed.try_into().expect("32 octets"));
    hex(&signer.public_key().0)
}

#[cfg(unix)]
#[test]
fn init_writes_the_key_of_this_machine_and_shows_the_public_key_of_the_file() {
    let dir = empty_dir().join("machine");
    let (output, stdout, stderr) = mx_node(&["init".as_ref(), dir.as_ref()]);
    assert!(output.status.success(), "{stderr}");
    let public = derived(&dir);
    let file = std::fs::read_to_string(dir.join("identity.pub")).expect("identity.pub");
    assert_eq!(file, format!("{public}\n"));
    assert!(
        stdout.contains(&format!("Clé publique : {public}\n")),
        "{stdout}"
    );
    assert!(
        stdout.contains("Copier `identity.pub`, jamais `identity.key`"),
        "{stdout}"
    );
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .expect("dossier")
        .map(|entry| entry.expect("entrée").file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["identity.key", "identity.pub"]);
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .expect("fichier")
        .permissions()
        .mode()
        & 0o7777
}

#[cfg(unix)]
#[test]
fn init_keeps_the_folder_and_the_secret_key_to_their_owner() {
    use std::os::unix::fs::PermissionsExt;

    // Dossier absent, puis dossier vide ouvert à tous.
    let absent = empty_dir().join("machine");
    let open = empty_dir();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).expect("mode");
    for dir in [absent, open] {
        let (output, _, stderr) = mx_node(&["init".as_ref(), dir.as_ref()]);
        assert!(output.status.success(), "{stderr}");
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("identity.key")), 0o600);
    }
}

#[cfg(unix)]
#[test]
fn init_refuses_an_occupied_folder_and_changes_nothing() {
    use std::os::unix::fs::PermissionsExt;

    for name in ["identity.key", "identity.pub", "autre"] {
        let dir = empty_dir();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("mode");
        std::fs::write(dir.join(name), b"ancien").expect("écriture");
        let (output, stdout, stderr) = mx_node(&["init".as_ref(), dir.as_ref()]);
        assert_eq!(output.status.code(), Some(1), "{name} : {stdout}");
        assert!(stderr.contains("rien n'est écrasé"), "{name} : {stderr}");
        assert_eq!(std::fs::read(dir.join(name)).expect("lecture"), b"ancien");
        assert_eq!(
            std::fs::read_dir(&dir).expect("dossier").count(),
            1,
            "{name}"
        );
        assert_eq!(mode(&dir), 0o755, "{name}");
    }
}

#[test]
fn init_without_entropy_writes_nothing() {
    use std::io::{Error, ErrorKind};

    for (kind, said) in [
        (ErrorKind::Other, "aléa indisponible"),
        (ErrorKind::Unsupported, "que sous Linux ou un autre Unix"),
    ] {
        let dir = empty_dir().join("machine");
        let refused = mx_node::init(&dir, || Err(Error::from(kind))).expect_err("refus");
        assert!(refused.to_string().contains(said), "{refused}");
        assert!(!dir.exists(), "{kind:?}");
    }
}

#[cfg(not(unix))]
#[test]
fn init_is_refused_outside_unix_and_writes_nothing() {
    let dir = empty_dir().join("machine");
    let (output, _, stderr) = mx_node(&["init".as_ref(), dir.as_ref()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr.contains("Unix"), "{stderr}");
    assert!(!dir.exists());
}

/// Un fichier apparu pendant le tirage de la graine tient lieu d'écriture concurrente.
#[cfg(unix)]
#[test]
fn init_says_what_exists_when_a_file_cannot_be_written() {
    for (taken, said) in [
        ("identity.key", "écriture de"),
        ("identity.pub", "rien n'est prêt"),
    ] {
        let dir = empty_dir();
        let path = dir.join(taken);
        let refused = mx_node::init(&dir, || {
            std::fs::write(&path, b"ancien")?;
            Ok([7; 32])
        })
        .expect_err("refus")
        .to_string();
        assert!(refused.contains(said), "{refused}");
        assert_eq!(std::fs::read(&path).expect("lecture"), b"ancien");
        if taken == "identity.pub" {
            let secret = dir.join("identity.key");
            assert!(
                refused.contains(&format!("{secret:?} est écrit")),
                "{refused}"
            );
            assert!(refused.contains(&format!("{path:?}")), "{refused}");
            assert_eq!(std::fs::read(secret).expect("clé"), [7; 32]);
        } else {
            assert!(!dir.join("identity.pub").exists());
        }
    }
}

/// Une configuration écrite à la main avec l'identité de `init`, et ses droits.
#[cfg(unix)]
#[test]
fn a_configuration_written_by_hand_with_this_identity_is_accepted_by_check() {
    use matrix::mx_core::{EntityPrefix, PublicKey};

    let dir = empty_dir().join("machine");
    let (created, _, stderr) = mx_node(&["init".as_ref(), dir.as_ref()]);
    assert!(created.status.success(), "{stderr}");
    let text = std::fs::read_to_string(dir.join("identity.pub")).expect("identity.pub");
    let public = text.trim_end();
    let bytes: Vec<u8> = (0..32)
        .map(|at| u8::from_str_radix(&public[2 * at..2 * at + 2], 16).expect("hexadécimal"))
        .collect();
    let node = PublicKey(bytes.try_into().expect("32 octets"));
    let admin = signer(ADMIN);
    let mut operations = vec![signed(
        matrix::mx_registry::enrolment("t1", &node).expect("enrôlement"),
        &admin,
    )];
    for prefix in ["c1/obs", "c1/state"] {
        let prefix: EntityPrefix = prefix.parse().expect("préfixe");
        let grant = matrix::mx_registry::acl_grant("t1", &node, &prefix).expect("droit");
        operations.push(signed(grant, &admin));
    }
    write(
        &dir.join("rights.toml"),
        rights_text(&[common::key(ADMIN)], &operations),
    );
    std::fs::write(dir.join("link.key"), seed(PSK)).expect("clé partagée");
    std::fs::set_permissions(
        dir.join("link.key"),
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .expect("mode");
    let neighbor = hex(&common::key(0x10).0);
    write(
        &dir.join("node.toml"),
        format!(
            r#"journal = "journal.redb"
rights = "rights.toml"
[matrix.node]
identity = "identity.key"
[cot]
cell = "c1"
[transport.encryption]
mode = "aead_psk"
key_file = "link.key"
key_id = 0
epoch_file = "link.epoch"
[link]
neighbor = "{neighbor}"
listen = "127.0.0.1:7400"
remote = "127.0.0.1:7401"
"#
        ),
    );
    let file = dir.join("node.toml");
    let (checked, said, stderr) = mx_node(&["check".as_ref(), file.as_ref()]);
    assert!(checked.status.success(), "{stderr}");
    assert!(
        said.contains(&format!("Clé publique : {public}.")),
        "{said}"
    );
}

#[cfg(unix)]
#[test]
fn init_shows_the_seed_in_no_form() {
    let dir = empty_dir().join("machine");
    let (output, stdout, stderr) = mx_node(&["init".as_ref(), dir.as_ref()]);
    assert!(output.status.success(), "{stderr}");
    let secret = std::fs::read(dir.join("identity.key")).expect("clé");
    let shown = [output.stdout.clone(), output.stderr.clone()].concat();
    assert!(!shown.windows(secret.len()).any(|it| it == secret));
    let said = format!("{stdout}{stderr}").to_lowercase();
    assert!(!said.contains(&hex(&secret)), "{said}");
}
