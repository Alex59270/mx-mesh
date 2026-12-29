//! `mx-node reset-journal` : le programme lancé sur un essai, et ce qu'il laisse sur le disque.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;

use std::ffi::OsStr;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{key, trial, write, NODE_A, NODE_B};
use mx_node::{Config, EpochFileError, LinkError};
use mx_store_redb::RedbStore;

/// Ce que la commande et le refus au démarrage disent perdre.
const LOSSES: [&str; 3] = [
    "les données de ce nœud que ses voisins n'ont pas",
    "des révocations peuvent manquer",
    "Joindre un voisin avant d'écrire",
];

const DAMAGED: &[u8] = b"abime";

/// Code de retour, sortie et sortie d'erreur.
fn reset_journal(file: &Path, options: &[&str]) -> (Option<i32>, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_mx-node"))
        .args([OsStr::new("reset-journal"), file.as_os_str()])
        .args(options)
        .output()
        .expect("lancement");
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).expect("UTF-8");
    (
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr),
    )
}

/// Le dossier du nœud `a` d'un essai neuf, sa configuration et son journal.
fn node() -> (PathBuf, PathBuf, PathBuf) {
    let dir = trial().join("a");
    let (file, journal) = (dir.join("node.toml"), dir.join("journal.redb"));
    (dir, file, journal)
}

/// Ouvre le lien puis le journal, comme un démarrage, et les referme.
fn start(file: &Path) -> Result<(), LinkError> {
    let config = Config::from_file(file).expect("configuration");
    let socket = UdpSocket::bind("127.0.0.1:0").expect("port");
    let link = config.open_link_on(socket, &mut Vec::new())?;
    drop(config.open_journal(&link).expect("journal"));
    Ok(())
}

/// Chaque fichier de `dir` et son contenu.
fn contents(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .expect("dossier")
        .map(|entry| entry.expect("entrée").path())
        .map(|path| {
            let bytes = if path.is_dir() {
                Vec::new()
            } else {
                std::fs::read(&path).expect("lecture")
            };
            (path, bytes)
        })
        .collect();
    found.sort();
    found
}

fn epoch(dir: &Path) -> u32 {
    let line = std::fs::read_to_string(dir.join("link.epoch")).expect("époque");
    let number = line.split(' ').nth(2).expect("numéro");
    number.parse().expect("nombre")
}

#[test]
fn without_the_confirmation_the_losses_are_said_and_nothing_is_touched() {
    let (dir, file, journal) = node();
    start(&file).expect("premier démarrage");
    write(&journal, DAMAGED);
    let before = contents(&dir);

    let (code, stdout, stderr) = reset_journal(&file, &[]);

    assert_eq!(code, Some(1), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    for said in LOSSES.iter().chain(&["--accept-loss"]) {
        assert!(stderr.contains(said), "{said} : {stderr}");
    }
    assert_eq!(contents(&dir), before);
    assert_eq!(reset_journal(&file, &["--yes"]).0, Some(2));
    assert_eq!(contents(&dir), before);
}

#[test]
fn the_old_journal_is_kept_named_and_the_epoch_only_goes_up() {
    let (dir, file, journal) = node();
    start(&file).expect("premier démarrage");
    start(&file).expect("second démarrage");
    let before = epoch(&dir);
    let epoch_file = std::fs::read(dir.join("link.epoch")).expect("époque");
    write(&journal, DAMAGED);

    let (code, stdout, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(0), "{stderr}");
    let kept = dir.join("journal.redb.damaged-1");
    assert_eq!(std::fs::read(&kept).expect("ancien"), DAMAGED);
    assert!(stdout.contains(&kept.display().to_string()), "{stdout}");
    assert!(stdout.contains("AUCUNE opération _mx reprise"), "{stdout}");
    for said in LOSSES {
        assert!(stdout.contains(said), "{said} : {stdout}");
    }
    assert_eq!(
        std::fs::read(dir.join("link.epoch")).expect("époque"),
        epoch_file
    );
    // L'avertissement reste à confirmer : le prochain démarrage le redonne.
    let held = RedbStore::open(&journal, "t1", key(NODE_A)).expect("journal neuf");
    assert_eq!(held.pending_reset().map(|it| &it.preserved), Some(&kept));
    drop(held);
    start(&file).expect("démarrage après la remise à zéro");
    assert!(epoch(&dir) > before, "{} puis {}", before, epoch(&dir));
}

/// Sans fichier d'époque utilisable, la remise à zéro ne fait pas repartir l'époque de 0 : le
/// journal reste là, et le démarrage refuse toujours.
#[test]
fn a_lost_or_damaged_epoch_file_stays_as_it_is() {
    for damaged in [false, true] {
        let (dir, file, journal) = node();
        start(&file).expect("premier démarrage");
        let epoch_file = dir.join("link.epoch");
        if damaged {
            write(&epoch_file, "rien");
        } else {
            std::fs::remove_file(&epoch_file).expect("retrait");
        }
        write(&journal, DAMAGED);

        let (code, _, stderr) = reset_journal(&file, &["--accept-loss"]);

        assert_eq!(code, Some(0), "{stderr}");
        assert_eq!(
            std::fs::read(&epoch_file).ok(),
            damaged.then(|| b"rien".to_vec())
        );
        let refused = start(&file).expect_err("refus");
        assert!(
            matches!(
                refused,
                LinkError::Epoch(EpochFileError::Missing { .. }) if !damaged
            ) || matches!(
                refused,
                LinkError::Epoch(EpochFileError::Damaged { .. }) if damaged
            ),
            "{refused}"
        );
    }
}

#[test]
fn an_absent_journal_is_said_and_nothing_is_created() {
    let (dir, file, journal) = node();
    let before = contents(&dir);

    let (code, stdout, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(1), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert_eq!(
        stderr,
        format!("mx-node : journal {journal:?} absent : rien à remettre à zéro, rien n'est créé\n")
    );
    assert_eq!(contents(&dir), before);
}

#[test]
fn a_journal_that_is_not_damaged_is_refused_and_not_touched() {
    for (theatre, node_key, said) in [
        ("t1", key(NODE_A), "journal sain : rien à remettre à zéro"),
        ("t2", key(NODE_A), "journal d'un autre théâtre"),
        ("t1", key(NODE_B), "journal d'un autre nœud"),
    ] {
        let (dir, file, journal) = node();
        drop(RedbStore::open(&journal, theatre, node_key).expect("journal"));
        let before = contents(&dir);

        let (code, stdout, stderr) = reset_journal(&file, &["--accept-loss"]);

        assert_eq!(code, Some(1), "{stderr}");
        assert!(stdout.is_empty(), "{stdout}");
        assert!(stderr.contains(said), "{said} : {stderr}");
        assert!(stderr.contains("n'a pas été touché"), "{stderr}");
        assert_eq!(contents(&dir), before);
    }
}

/// Le verrou qu'un nœud en marche tient sur son journal.
#[test]
fn a_journal_held_open_is_refused() {
    let (dir, file, journal) = node();
    let held = RedbStore::open(&journal, "t1", key(NODE_A)).expect("journal");
    let size = std::fs::metadata(&journal).expect("journal").len();

    let (code, _, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(
        stderr,
        format!(
            "mx-node : journal {journal:?} déjà ouvert : arrêter le mx-node qui emploie ce \
             dossier, puis relancer la commande\n"
        )
    );
    assert!(!dir.join("journal.redb.damaged-1").exists());
    assert_eq!(std::fs::metadata(&journal).expect("journal").len(), size);
    drop(held);
}

/// Un dossier à la place du journal neuf : l'écriture échoue avant tout remplacement.
#[test]
fn a_disk_that_refuses_leaves_the_old_journal_in_place() {
    let (dir, file, journal) = node();
    write(&journal, DAMAGED);
    std::fs::create_dir(dir.join("journal.redb.new")).expect("dossier");

    let (code, stdout, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(1), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    for said in [
        "remise à zéro de ",
        "accès au fichier impossible",
        "rien n'est effacé",
        "la place libre, les droits du dossier et le disque",
    ] {
        assert!(stderr.contains(said), "{said} : {stderr}");
    }
    assert_eq!(std::fs::read(&journal).expect("journal"), DAMAGED);
}

#[test]
fn an_external_link_has_no_epoch_and_the_journal_is_still_reset() {
    let (dir, file, journal) = node();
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
    write(&journal, DAMAGED);

    let (code, _, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(0), "{stderr}");
    assert!(dir.join("journal.redb.damaged-1").exists());
    assert!(!dir.join("link.epoch").exists());
    start(&file).expect("démarrage");
}

#[cfg(unix)]
#[test]
fn the_new_and_the_old_journal_are_for_their_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let (dir, file, journal) = node();
    // Créé par mx, donc privé, puis abîmé sans changer ses droits.
    drop(RedbStore::open(&journal, "t1", key(NODE_A)).expect("journal"));
    std::fs::write(&journal, DAMAGED).expect("écriture");

    let (code, _, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(0), "{stderr}");
    for name in ["journal.redb", "journal.redb.damaged-1"] {
        let mode = std::fs::metadata(dir.join(name))
            .expect("fichier")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{name} : {mode:o}");
    }
}
