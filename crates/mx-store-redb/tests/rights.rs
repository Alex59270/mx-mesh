//! Droits d'accès des fichiers du journal, et verrou qui n'est pas un fichier.
#![cfg(unix)]

mod common;

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use common::{open, try_open, Scratch, NODE};
use mx_core::{Hlc, Operation, Priority, UnixMillis, VerifiedOp};
use mx_crypto::{seal, Ed25519Signer};
use mx_ports::{Signer, Store};
use mx_store_redb::{RedbOpenError, RedbStore};

/// Nomme, pour le processus fils, le journal à créer.
const CHILD_JOURNAL: &str = "MX_RIGHTS_JOURNAL";

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).expect("état").permissions().mode() & 0o777
}

/// L'`umask` vaut pour tout le processus : le journal est créé dans un processus à part.
#[test]
fn a_new_journal_and_its_lock_are_private_under_an_umask_that_removes_nothing() {
    let scratch = Scratch::new();
    let path = scratch.path();

    let status = Command::new("sh")
        .args([
            "-c",
            "umask 000; exec \"$0\" --exact creation_in_a_child_process --ignored",
        ])
        .arg(std::env::current_exe().expect("programme de test"))
        .env(CHILD_JOURNAL, &path)
        .status()
        .expect("processus fils");

    assert!(status.success(), "{status}");
    // Témoin : sans lui, un `umask` resté en place ferait passer le test.
    assert_eq!(mode(&beside(&path, ".temoin")), 0o666);
    assert_eq!(mode(&path), 0o600, "journal");
    assert_eq!(mode(&beside(&path, ".lock")), 0o600, "verrou");
}

#[test]
#[ignore = "lancé par le test précédent, sous son propre umask"]
fn creation_in_a_child_process() {
    let Some(path) = std::env::var_os(CHILD_JOURNAL) else {
        return;
    };
    let path = PathBuf::from(path);
    fs::write(beside(&path, ".temoin"), b"").expect("témoin");
    drop(open(&path));
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("droits");
}

#[test]
fn an_open_lock_left_wider_is_brought_back_to_its_owner() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let lock = beside(&path, ".lock");
    fs::write(&lock, b"").expect("verrou");
    set_mode(&lock, 0o666);

    let store = open(&path);

    assert_eq!(mode(&lock), 0o600);
    drop(store);
}

fn operation() -> VerifiedOp {
    let signer = Ed25519Signer::from_seed([1; 32]);
    let operation = Operation::new(
        "/t1/c1/state/track/a".parse().expect("nom"),
        Vec::new(),
        Hlc::default().local_write(UnixMillis(1)).expect("horloge"),
        signer.public_key(),
        Priority::Routine,
        b"v".to_vec(),
    )
    .expect("opération");
    mx_crypto::open(seal(&operation, &signer).expect("scellement")).expect("ouverture")
}

#[test]
fn a_journal_left_wider_still_opens_and_keeps_its_permissions() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let written = operation();
    let mut store = open(&path);
    store.insert(written.clone()).expect("écriture");
    store.commit().expect("validation");
    drop(store);
    set_mode(&path, 0o644);

    let store = open(&path);

    assert_eq!(store.get(&written.id()), Ok(Some(written)));
    assert_eq!(mode(&path), 0o644);
}

/// L'ancien fichier conservé est le journal d'avant sous un second nom : mêmes droits.
#[test]
fn a_reset_gives_the_new_journal_the_permissions_of_the_old_one() {
    let scratch = Scratch::new();
    let path = scratch.path();
    fs::write(&path, b"abime").expect("journal abîmé");
    set_mode(&path, 0o644);

    let (store, report) = RedbStore::reset(&path, "t1", NODE).expect("remise à zéro");

    assert_eq!(mode(&path), 0o644);
    assert_eq!(mode(&report.preserved), 0o644);
    drop(store);
}

/// Un verrou qui mène à un autre fichier ne fait pas changer les droits de celui-ci.
#[test]
fn a_lock_that_is_also_another_file_leaves_its_permissions() {
    for link in [
        |target: &Path, lock: &Path| std::os::unix::fs::symlink(target, lock),
        |target: &Path, lock: &Path| fs::hard_link(target, lock),
    ] {
        let scratch = Scratch::new();
        let path = scratch.path();
        let target = scratch.path();
        fs::write(&target, b"ailleurs").expect("autre fichier");
        set_mode(&target, 0o644);
        link(&target, &beside(&path, ".lock")).expect("lien");

        let store = open(&path);

        assert_eq!(mode(&target), 0o644);
        drop(store);
    }
}

/// L'ouverture est faite à part : sur un tube nommé, elle peut ne jamais revenir.
fn refused_within_ten_seconds(path: &Path) -> RedbOpenError {
    let (answer, answered) = mpsc::channel();
    let path = path.to_path_buf();
    std::thread::spawn(move || answer.send(try_open(&path).map(drop)));
    answered
        .recv_timeout(Duration::from_secs(10))
        .expect("ouverture bloquée")
        .expect_err("refus")
}

#[test]
fn a_lock_that_is_a_named_pipe_is_refused_without_blocking() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let lock = beside(&path, ".lock");
    let made = Command::new("mkfifo").arg(&lock).status().expect("mkfifo");
    assert!(made.success(), "{made}");

    let refused = refused_within_ten_seconds(&path);

    assert!(
        matches!(&refused, RedbOpenError::LockNotAFile { path } if *path == lock),
        "{refused:?}"
    );
    assert!(!refused.is_damaged());
    assert!(!path.exists(), "aucun journal créé");
}

/// Un dossier ne s'ouvre pas en écriture : le refus vient de l'ouverture elle-même.
#[test]
fn a_lock_that_is_a_directory_is_refused_by_name() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let lock = beside(&path, ".lock");
    fs::create_dir(&lock).expect("dossier");

    let refused = refused_within_ten_seconds(&path);

    assert!(
        matches!(&refused, RedbOpenError::LockNotAFile { path } if *path == lock),
        "{refused:?}"
    );
}

#[test]
fn a_lock_that_cannot_be_created_is_an_access_error() {
    let scratch = Scratch::new();
    let path = scratch.path().join("journal.redb");

    let refused = refused_within_ten_seconds(&path);

    assert!(
        matches!(refused, RedbOpenError::Io(std::io::ErrorKind::NotFound)),
        "{refused:?}"
    );
}
