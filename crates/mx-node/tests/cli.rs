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

#[cfg(unix)]
#[test]
fn create_takes_a_number_of_nodes_and_check_accepts_each() {
    let dir = empty_dir().join("essai");
    let (created, stdout, stderr) = mx_node(&[
        "create".as_ref(),
        dir.as_ref(),
        "t1".as_ref(),
        "c1".as_ref(),
        "5".as_ref(),
    ]);
    assert!(created.status.success(), "{stderr}");
    assert!(stdout.contains("en chaîne"), "{stdout}");
    for node in ["a", "b", "c", "d", "e"] {
        let file = dir.join(node).join("node.toml");
        let (checked, said, stderr) = mx_node(&["check".as_ref(), file.as_ref()]);
        assert!(checked.status.success(), "{stderr}");
        let public = said
            .split("Clé publique : ")
            .nth(1)
            .and_then(|rest| rest.get(..64))
            .expect("clé");
        assert!(stdout.contains(&format!("\n{node} : {public}")), "{stdout}");
    }
}

#[cfg(unix)]
#[test]
fn create_of_two_nodes_says_who_gets_each_folder_with_or_without_the_number() {
    for number in [None, Some("2")] {
        let dir = empty_dir().join("essai");
        let mut arguments: Vec<&std::ffi::OsStr> = vec![
            "create".as_ref(),
            dir.as_ref(),
            "t1".as_ref(),
            "c1".as_ref(),
        ];
        arguments.extend(number.map(std::ffi::OsStr::new));
        let (created, stdout, stderr) = mx_node(&arguments);
        assert!(created.status.success(), "{stderr}");
        assert!(
            stdout
                .contains("donner `a` et `b` chacun à une machine, garder `admin` hors des deux."),
            "{stdout}"
        );
        assert!(!dir.join("c").exists());
    }
}

#[test]
fn create_refuses_a_number_of_nodes_outside_two_to_five_and_writes_nothing() {
    for number in ["0", "1", "6", "-2", "deux", ""] {
        let dir = empty_dir().join("essai");
        let (created, _, stderr) = mx_node(&[
            "create".as_ref(),
            dir.as_ref(),
            "t1".as_ref(),
            "c1".as_ref(),
            number.as_ref(),
        ]);
        assert_eq!(created.status.code(), Some(1), "{number} : {stderr}");
        assert!(stderr.contains("de 2 à 5"), "{number} : {stderr}");
        assert!(!dir.exists(), "{number}");
    }
}

#[cfg(unix)]
#[test]
fn create_escapes_the_path_of_the_trial() {
    let dir = empty_dir().join("es\u{1b}[31m\nsai");
    let (created, stdout, stderr) = mx_node(&[
        "create".as_ref(),
        dir.as_ref(),
        "t1".as_ref(),
        "c1".as_ref(),
    ]);
    assert!(created.status.success(), "{stderr}");
    let said = format!("Essai créé sous {dir:?} : ");
    assert!(stdout.starts_with(&said), "{stdout:?}");
    assert!(
        !stdout.chars().any(|it| it != '\n' && it.is_control()),
        "{stdout:?}"
    );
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

#[cfg(unix)]
#[test]
fn check_escapes_the_journal_path() {
    let dir = trial().join("a");
    set(&dir, "journal", "j\\u001b[31m\\nx");
    let file = dir.join("node.toml");
    let (output, stdout, stderr) = mx_node(&["check".as_ref(), file.as_ref()]);
    assert!(output.status.success(), "{stderr}");
    let journal = dir.join("j\u{1b}[31m\nx");
    assert!(
        stdout.contains(&format!("Journal : {journal:?}, non ouvert")),
        "{stdout}"
    );
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    assert!(!stdout.contains('\u{1b}'), "{stdout}");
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
fn reset_epoch_without_the_confirmation_does_not_repeat_the_path() {
    let dir = trial().join("a");
    let (file, journal) = (dir.join("node.toml"), dir.join("journal.redb"));
    write(&journal, b"journal");

    let (refused, stdout, stderr) = mx_node(&["reset-epoch".as_ref(), file.as_ref()]);

    assert_eq!(refused.status.code(), Some(1), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    let gesture = "Après avoir changé de clé, relancer la même commande avec `--new-key`.";
    assert!(stderr.contains(gesture), "{stderr}");
    assert!(!stderr.contains("node.toml"), "{stderr}");
    assert!(!dir.join("link.epoch").exists());
    assert_eq!(std::fs::read(&journal).expect("journal"), b"journal");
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
fn version_is_one_line_on_standard_output_with_the_package_version() {
    let (output, stdout, stderr) = mx_node(&["--version".as_ref()]);
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    let start = concat!("mx-node ", env!("CARGO_PKG_VERSION"), " (commit ");
    assert!(stdout.starts_with(start), "{stdout}");
    assert_eq!(stderr, "");
}

#[test]
fn version_followed_by_an_argument_prints_the_usage_with_code_2() {
    let (output, stdout, stderr) = mx_node(&["--version".as_ref(), "x".as_ref()]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stdout, "");
    assert!(stderr.contains("mx-node --version"), "{stderr}");
}

#[test]
fn an_unknown_command_prints_the_usage_with_code_2() {
    for arguments in [&["autre"][..], &[], &["check"], &["autre", "x"]] {
        let arguments: Vec<&std::ffi::OsStr> = arguments.iter().map(AsRef::as_ref).collect();
        let (output, _, stderr) = mx_node(&arguments);
        assert_eq!(output.status.code(), Some(2));
        assert!(stderr.contains("usage"), "{stderr}");
    }
    // La forme de `create`, sans et avec le nombre, sous un autre nom.
    for number in [None, Some("2")] {
        let dir = empty_dir().join("essai");
        let mut arguments: Vec<&std::ffi::OsStr> =
            vec!["autre".as_ref(), dir.as_ref(), "t1".as_ref(), "c1".as_ref()];
        arguments.extend(number.map(std::ffi::OsStr::new));
        let (output, _, stderr) = mx_node(&arguments);
        assert_eq!(output.status.code(), Some(2), "{number:?} : {stderr}");
        assert!(stderr.contains("usage"), "{stderr}");
        assert!(!dir.exists(), "{number:?}");
    }
}

/// Tous les fichiers sous `dir`, avec leur contenu, et les liens pendants avec leur cible ; les
/// liens symboliques vers un dossier ne sont pas suivis.
fn contents(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(dir).expect("dossier") {
        let entry = entry.expect("entrée");
        let path = entry.path();
        if entry.file_type().expect("type").is_dir() {
            found.extend(contents(&path));
        } else if !path.exists() {
            let target = std::fs::read_link(&path).expect("lien");
            found.insert(path, target.into_os_string().into_encoded_bytes());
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
    let file = dir.join("node.toml");
    refused(dir, &file, "autre fichier du nœud", epoch_file);
}

/// `check` et `reset-epoch` refusent la configuration `file` en disant `reason`, et aucun fichier
/// de `dir` ne change.
fn refused(dir: &Path, file: &Path, reason: &str, case: &str) {
    let before = contents(dir);
    let check: [&std::ffi::OsStr; 2] = ["check".as_ref(), file.as_ref()];
    let reset: [&std::ffi::OsStr; 3] =
        ["reset-epoch".as_ref(), file.as_ref(), "--new-key".as_ref()];
    for arguments in [&check[..], &reset[..]] {
        let (output, _, stderr) = mx_node(arguments);
        assert_eq!(contents(dir), before, "{case} : {arguments:?}");
        assert_eq!(output.status.code(), Some(1), "{case} : {stderr}");
        assert!(stderr.contains(reason), "{case} : {stderr}");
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

const SUFFIXES: [&str; 3] = ["", ".new", ".lock"];

/// Les réglages dont le fichier est écrit : le journal, puis en `aead_psk` le fichier d'époque.
fn written_settings(aead: bool) -> &'static [&'static str] {
    match aead {
        true => &["journal", "epoch_file"],
        false => &["journal"],
    }
}

/// Les réglages dont le fichier est seulement lu, et ce fichier. La configuration n'a pas de
/// réglage.
fn read_files(aead: bool) -> Vec<(Option<&'static str>, &'static str)> {
    let mut files = vec![
        (Some("identity"), "identity.key"),
        (Some("rights"), "rights.toml"),
        (None, "node.toml"),
        (Some("authorities"), "tak/ca.pem"),
        (Some("certificate"), "tak/client.pem"),
        (Some("key"), "tak/client.key"),
    ];
    if aead {
        files.push((Some("key_file"), "link.key"));
    }
    files
}

/// [`node_with_every_file`] sans journal, en `aead_psk` ou en `external`.
fn node_without_journal(aead: bool) -> PathBuf {
    let dir = node_with_every_file();
    std::fs::remove_file(dir.join("journal.redb")).expect("retrait");
    if !aead {
        let file = dir.join("node.toml");
        let text = std::fs::read_to_string(&file)
            .expect("configuration")
            .replace(
                "mode = \"aead_psk\"",
                "mode = \"external\"\nreason = \"VPN\"",
            )
            .replace("key_file = \"link.key\"\n", "")
            .replace("key_id = 0\n", "")
            .replace("epoch_file = \"link.epoch\"\n", "");
        write(&file, text);
    }
    dir
}

#[test]
fn a_file_that_is_written_is_refused_when_it_is_a_file_that_is_read() {
    for aead in [true, false] {
        for &setting in written_settings(aead) {
            for suffix in SUFFIXES {
                for (read, name) in read_files(aead) {
                    let dir = node_without_journal(aead);
                    // Avant le renommage : le fichier renommé peut être la configuration.
                    set(&dir, setting, "x");
                    let taken = format!("x{suffix}");
                    std::fs::rename(dir.join(name), dir.join(&taken)).expect("renommage");
                    let file = match read {
                        Some(read) => {
                            set(&dir, read, &taken);
                            dir.join("node.toml")
                        }
                        None => dir.join(&taken),
                    };
                    let case = format!("aead {aead} : {setting}{suffix} est {name}");
                    refused(&dir, &file, "autre fichier du nœud", &case);
                }
            }
        }
    }
}

/// Chaque paire de fichiers écrits, réunis par un lien symbolique.
#[cfg(unix)]
#[test]
fn two_files_that_are_written_are_refused_when_they_are_one() {
    for aead in [true, false] {
        let written: Vec<(&str, &str)> = written_settings(aead)
            .iter()
            .flat_map(|&setting| SUFFIXES.map(|suffix| (setting, suffix)))
            .collect();
        for (rank, &(one, one_suffix)) in written.iter().enumerate() {
            for &(other, other_suffix) in written.iter().skip(rank + 1) {
                let dir = node_without_journal(aead);
                let base = |setting| if setting == "journal" { "j" } else { "e" };
                for &setting in written_settings(aead) {
                    set(&dir, setting, base(setting));
                }
                let real = format!("{}{one_suffix}", base(one));
                let link = format!("{}{other_suffix}", base(other));
                write(&dir.join(&real), b"contenu");
                std::os::unix::fs::symlink(&real, dir.join(&link)).expect("lien");
                let case = format!("aead {aead} : {link} est {real}");
                let file = dir.join("node.toml");
                refused(&dir, &file, "autre fichier du nœud", &case);
            }
        }
    }
}

/// Le journal et le fichier d'époque désignés par des noms qui se rejoignent, aucun présent.
#[test]
fn an_epoch_file_and_a_journal_that_meet_by_name_are_refused() {
    for journal_suffix in SUFFIXES {
        for epoch_suffix in SUFFIXES {
            // `.new` et `.lock` ne se rejoignent que par un lien.
            let (journal, epoch) = match (journal_suffix, epoch_suffix) {
                (journal, "") => ("x".to_owned(), format!("x{journal}")),
                ("", epoch) => (format!("x{epoch}"), "x".to_owned()),
                (journal, epoch) if journal == epoch => ("x".to_owned(), "x".to_owned()),
                _ => continue,
            };
            let dir = node_without_journal(true);
            set(&dir, "journal", &journal);
            refused_by_both(&dir, &epoch);
        }
    }
    for name in ["journal.redb.new", "journal.redb.lock"] {
        refused_by_both(&node_with_every_file(), name);
    }
}

#[cfg(unix)]
#[test]
fn a_written_file_that_is_a_dangling_link_is_refused() {
    for aead in [true, false] {
        for &setting in written_settings(aead) {
            for suffix in SUFFIXES {
                let dir = node_without_journal(aead);
                set(&dir, setting, "x");
                let link = dir.join(format!("x{suffix}"));
                std::os::unix::fs::symlink("nulle-part", link).expect("lien");
                let case = format!("aead {aead} : {setting}{suffix}");
                let file = dir.join("node.toml");
                refused(&dir, &file, "lien symbolique sans cible", &case);
            }
        }
    }
    // Vers un fichier d'époque à venir, directement puis par un second lien.
    for target in ["link.epoch.new", "link.epoch"] {
        let dir = node_without_journal(true);
        std::os::unix::fs::symlink("saut", dir.join("journal.redb")).expect("lien");
        std::os::unix::fs::symlink(target, dir.join("saut")).expect("lien");
        let file = dir.join("node.toml");
        refused(&dir, &file, "lien symbolique sans cible", target);
    }
}

/// Le journal est écrit à la cible de son lien, et ses compagnons à côté d'elle.
#[cfg(unix)]
#[test]
fn the_companions_of_a_linked_journal_are_those_of_its_target_too() {
    for name in [
        "ailleurs/j",
        "ailleurs/j.new",
        "ailleurs/j.lock",
        "journal.redb.new",
    ] {
        let dir = node_without_journal(true);
        std::fs::create_dir(dir.join("ailleurs")).expect("dossier");
        write(&dir.join("ailleurs/j"), b"journal");
        std::os::unix::fs::symlink("ailleurs/j", dir.join("journal.redb")).expect("lien");
        refused_by_both(&dir, name);
    }
}

#[cfg(unix)]
#[test]
fn a_linked_journal_and_a_file_read_twice_are_accepted() {
    for aead in [true, false] {
        let dir = node_without_journal(aead);
        std::fs::create_dir(dir.join("ailleurs")).expect("dossier");
        write(&dir.join("ailleurs/j"), b"journal");
        std::os::unix::fs::symlink("ailleurs/j", dir.join("journal.redb")).expect("lien");
        // Une même PEM pour deux réglages.
        set(&dir, "authorities", "tak/client.pem");
        let file = dir.join("node.toml");
        let (checked, _, stderr) = mx_node(&["check".as_ref(), file.as_ref()]);
        assert!(checked.status.success(), "{stderr}");
    }
}

/// Crée dans `dir` un dossier atteint par `s/s/s`, trois liens courts, dont le chemin réel
/// dépasse les 4 096 octets que le système sait résoudre : on peut y créer, pas le résoudre. Les
/// dossiers eux-mêmes sont ailleurs, hors de ce que [`contents`] parcourt.
#[cfg(target_os = "linux")]
fn unresolvable(dir: &Path) {
    let chain: PathBuf = std::iter::repeat_n("x".repeat(200), 7).collect();
    let outside = empty_dir();
    std::fs::create_dir_all(outside.join(&chain)).expect("dossiers");
    std::os::unix::fs::symlink(outside.join(&chain), dir.join("s")).expect("lien");
    let mut at = dir.join("s");
    for _ in 0..2 {
        std::fs::create_dir_all(at.join(&chain)).expect("dossiers");
        std::os::unix::fs::symlink(&chain, at.join("s")).expect("lien");
        at.push("s");
    }
    assert!(at.is_dir() && std::fs::canonicalize(&at).is_err());
}

/// Le refus d'un chemin trop long, après le chemin lui-même.
#[cfg(target_os = "linux")]
const UNRESOLVED: &str = "le dossier de ce fichier est introuvable ou son chemin ne se résout \
     pas (invalid filename), et le nœud y écrit : créer ce dossier ou corriger le chemin ; si le \
     chemin réel est très long, en donner un plus court";

#[cfg(target_os = "linux")]
#[test]
fn a_written_file_whose_folder_cannot_be_resolved_is_refused() {
    // Le journal et l'époque qui se rejoignent, puis chacun seul.
    for (journal, epoch) in [
        ("s/s/s/j", "s/s/s/j.new"),
        ("s/s/s/j", "link.epoch"),
        ("journal.redb", "s/s/s/e"),
    ] {
        let dir = node_without_journal(true);
        unresolvable(&dir);
        set(&dir, "journal", journal);
        set(&dir, "epoch_file", epoch);
        let file = dir.join("node.toml");
        refused(&dir, &file, UNRESOLVED, journal);
    }
    // Le journal lié à un fichier qui ne se résout pas : ses compagnons sont à côté de lui.
    let dir = node_without_journal(true);
    unresolvable(&dir);
    write(&dir.join("s/s/s/j"), b"journal");
    std::os::unix::fs::symlink("s/s/s/j", dir.join("journal.redb")).expect("lien");
    let file = dir.join("node.toml");
    refused(&dir, &file, UNRESOLVED, "journal lié");
}

#[cfg(unix)]
#[test]
fn a_written_file_in_a_forbidden_folder_is_refused_with_the_rights_to_fix() {
    use std::os::unix::fs::PermissionsExt;
    let dir = node_without_journal(true);
    let closed = dir.join("ferme");
    std::fs::create_dir(&closed).expect("dossier");
    let mode = |mode| std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(mode));
    mode(0o000).expect("mode");
    // L'administrateur passe outre les droits : rien à voir sous son compte.
    if std::fs::read_dir(&closed).is_err() {
        set(&dir, "journal", "ferme/j");
        let (output, _, stderr) = mx_node(&["check".as_ref(), dir.join("node.toml").as_ref()]);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert_eq!(
            stderr,
            format!(
                "mx-node : {:?} : accès refusé à ce chemin, et le nœud y écrit : donner à ce \
                 compte les droits sur ce dossier et ceux qui le contiennent\n",
                closed.join("j")
            )
        );
    }
    mode(0o700).expect("mode");
}

/// Un dossier absent, faute la plus courante, est jugé avant la résolution des chemins.
#[test]
fn a_written_file_in_a_missing_folder_is_refused() {
    for (setting, path) in [("journal", "absent/j"), ("epoch_file", "absent/e")] {
        let dir = node_without_journal(true);
        set(&dir, setting, path);
        let file = dir.join("node.toml");
        refused(&dir, &file, "dans un dossier existant est attendu", setting);
    }
}

#[test]
fn the_configuration_of_a_new_trial_is_accepted() {
    let trial = trial();
    for node in ["a", "b"] {
        let file = trial.join(node).join("node.toml");
        let (checked, _, stderr) = mx_node(&["check".as_ref(), file.as_ref()]);
        assert!(checked.status.success(), "{stderr}");
    }
}

#[cfg(not(target_os = "linux"))]
#[test]
fn run_is_refused_outside_linux() {
    let file = trial().join("a/node.toml");
    let (output, _, stderr) = mx_node(&["run".as_ref(), file.as_ref()]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stderr, "mx-node : `run` ne fonctionne que sous Linux\n");
    assert!(!file.with_file_name("link.epoch").exists());
}
