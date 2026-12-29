//! Remise à zéro sur ordre d'un journal abîmé : l'ancien fichier reste, les opérations `_mx` à la
//! signature valide sont reprises.

mod common;
mod killed;

use std::path::{Path, PathBuf};

use common::{open, try_open, Scratch, NODE};
use killed::kill;
use mx_core::{Envelope, Hlc, Operation, Priority, PublicKey, Signature, UnixMillis, VerifiedOp};
use mx_crypto::{seal, Ed25519Signer};
use mx_ports::{Inserted, Signer, Store};
use mx_store_redb::{RedbOpenError, RedbStore, ResetReport};
use redb::{Database, TableDefinition};

const OPERATIONS: TableDefinition<u64, &[u8]> = TableDefinition::new("mx_operations");
const METADATA: TableDefinition<&[u8], &[u8]> = TableDefinition::new("mx_metadata");

fn operation(entity: &str, ms: u64, payload: Vec<u8>) -> Operation {
    Operation::new(
        entity.parse().expect("nom"),
        Vec::new(),
        Hlc::default().local_write(UnixMillis(ms)).expect("horloge"),
        Ed25519Signer::from_seed([1; 32]).public_key(),
        Priority::Routine,
        payload,
    )
    .expect("opération")
}

fn verified(entity: &str, ms: u64) -> VerifiedOp {
    let signer = Ed25519Signer::from_seed([1; 32]);
    let op = operation(entity, ms, vec![0xAB; 64]);
    mx_crypto::open(seal(&op, &signer).expect("scellement")).expect("ouverture")
}

fn registry(number: u64) -> VerifiedOp {
    verified(&format!("/t1/_mx/state/key/{number:016x}"), number)
}

fn state(number: u64) -> VerifiedOp {
    verified(&format!("/t1/c1/state/track/{number}"), number)
}

fn written(path: &Path, ops: &[VerifiedOp]) {
    let mut store = open(path);
    for op in ops {
        assert_eq!(store.insert(op.clone()), Ok(Inserted::New));
        store.commit().expect("validation");
    }
}

fn put_row(path: &Path, number: u64, bytes: &[u8]) {
    let database = Database::open(path).expect("redb");
    let write = database.begin_write().expect("écriture");
    write
        .open_table(OPERATIONS)
        .expect("table")
        .insert(number, bytes)
        .expect("ligne");
    write.commit().expect("validation");
}

fn reset(path: &Path) -> Result<(RedbStore, ResetReport), RedbOpenError> {
    RedbStore::reset(path, "t1", NODE)
}

fn bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).expect("lecture")
}

fn preserved(path: &Path, number: u32) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".damaged-{number}"));
    name.into()
}

/// Abîme la métadonnée du schéma : les lignes restent lisibles.
fn damaged(path: &Path) {
    set_metadata(path, b"schema", &[0; 2]);
    assert!(try_open(path).expect_err("abîmé").is_damaged());
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn holds(store: &RedbStore, op: &VerifiedOp) -> bool {
    store.get(&op.id()).expect("lecture").is_some()
}

#[test]
fn only_registry_operations_with_a_valid_signature_are_taken_back() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let (first, other, last) = (registry(1), state(2), registry(4));
    written(&path, &[first.clone(), other.clone()]);
    let forged = Envelope::Unit {
        op: operation("/t1/_mx/state/key/00000000000000ff", 3, Vec::new()),
        signature: Signature([0; 64]),
    };
    // Somme fausse : la première ligne illisible n'arrête pas les suivantes.
    put_row(&path, 2, &[&[0; 4][..], &forged.encode()].concat());
    // Plus courte que la somme de contrôle.
    put_row(&path, 3, &[0; 2]);
    put_row(
        &path,
        4,
        &[&[0; 4][..], &last.to_envelope().encode()].concat(),
    );
    assert!(try_open(&path).expect_err("abîmé").is_damaged());
    let before = bytes(&path);

    let (store, report) = reset(&path).expect("remise à zéro");

    assert_eq!(report.recovered, 2);
    assert_eq!(report.preserved, preserved(&path, 1));
    assert_eq!(bytes(&report.preserved), before);
    assert!(holds(&store, &first) && holds(&store, &last));
    assert!(!holds(&store, &other));
    assert_eq!(store.sync_keys(None, 10).expect("clés").len(), 2);
    assert_eq!(
        report.to_string(),
        format!(
            "journal remis à zéro : 2 opération(s) _mx reprise(s), d'autres peuvent manquer. \
             Joindre un voisin avant d'écrire. Ancien fichier conservé : {}",
            report.preserved.display()
        )
    );
}

#[test]
fn the_journal_after_a_reset_takes_writes_and_reopens() {
    let scratch = Scratch::new();
    let path = scratch.path();
    written(&path, &[registry(1)]);
    damaged(&path);
    let (mut store, _) = reset(&path).expect("remise à zéro");
    let observation = verified("/t1/c1/obs/pos/a", 5);
    for op in [state(2), observation.clone(), registry(3)] {
        assert_eq!(store.insert(op), Ok(Inserted::New));
    }
    store.commit().expect("validation");
    assert!(matches!(try_open(&path), Err(RedbOpenError::AlreadyOpen)));
    drop(store);
    let store = open(&path);
    assert!(holds(&store, &registry(1)) && holds(&store, &observation));
}

#[test]
fn a_file_that_redb_cannot_read_gives_nothing_back_and_says_so() {
    let scratch = Scratch::new();
    let path = scratch.path();
    std::fs::write(&path, b"ceci n'est pas un journal\n").expect("fichier");
    let (store, report) = reset(&path).expect("remise à zéro");
    assert_eq!(report.recovered, 0);
    assert_eq!(bytes(&report.preserved), b"ceci n'est pas un journal\n");
    assert_eq!(store.sync_keys(None, 10).expect("clés"), []);
    assert_eq!(
        report.to_string(),
        format!(
            "journal remis à zéro : AUCUNE opération _mx reprise, les révocations reçues sont \
             oubliées. Joindre un voisin avant d'écrire. Ancien fichier conservé : {}",
            report.preserved.display()
        )
    );
}

#[test]
fn an_empty_journal_is_reset_to_a_usable_one() {
    let scratch = Scratch::new();
    let path = scratch.path();
    std::fs::write(&path, []).expect("fichier vide");
    let (mut store, report) = reset(&path).expect("remise à zéro");
    assert_eq!(report.recovered, 0);
    assert_eq!(report.preserved, preserved(&path, 1));
    assert_eq!(bytes(&report.preserved), []);
    assert_eq!(
        report.to_string(),
        format!(
            "journal remis à zéro : AUCUNE opération _mx reprise, les révocations reçues sont \
             oubliées. Joindre un voisin avant d'écrire. Ancien fichier conservé : {}",
            report.preserved.display()
        )
    );
    assert_eq!(store.insert(state(1)), Ok(Inserted::New));
    store.commit().expect("validation");
    drop(store);
    assert!(holds(&open(&path), &state(1)));
}

#[test]
fn an_earlier_preserved_file_is_never_overwritten() {
    let scratch = Scratch::new();
    let path = scratch.path();
    std::fs::write(&path, b"premier").expect("fichier");
    drop(reset(&path).expect("remise à zéro"));
    std::fs::write(&path, b"second").expect("fichier");
    let (_, report) = reset(&path).expect("remise à zéro");
    assert_eq!(report.preserved, preserved(&path, 2));
    assert_eq!(bytes(&preserved(&path, 1)), b"premier");
    assert_eq!(bytes(&preserved(&path, 2)), b"second");
}

#[test]
fn a_leftover_of_an_interrupted_reset_does_not_block_the_next_one() {
    let scratch = Scratch::new();
    let path = scratch.path();
    written(&path, &[registry(1)]);
    damaged(&path);
    let mut leftover = path.as_os_str().to_owned();
    leftover.push(".new");
    std::fs::write(&leftover, b"a moitie").expect("reste");
    // Coupure entre la conservation de l'ancien et la mise en place du neuf.
    std::fs::hard_link(&path, preserved(&path, 1)).expect("lien");

    let (store, report) = reset(&path).expect("remise à zéro");
    assert_eq!(report.recovered, 1);
    assert_eq!(report.preserved, preserved(&path, 2));
    assert!(holds(&store, &registry(1)));
    assert!(!Path::new(&leftover).exists());
}

/// Refusée : rien n'est conservé ni remplacé.
fn assert_refused(path: &Path, expected: fn(&RedbOpenError) -> bool) {
    let before = bytes(path);
    assert_refused_beside(path, expected);
    assert!(bytes(path) == before, "fichier modifié");
}

/// Refus d'un journal tenu ouvert.
fn assert_held_refused(path: &Path, expected: fn(&RedbOpenError) -> bool) {
    // Sous Windows, le verrou de `redb` interdit de lire un journal ouvert.
    #[cfg(unix)]
    let before = bytes(path);
    assert_refused_beside(path, expected);
    #[cfg(unix)]
    assert!(bytes(path) == before, "fichier modifié");
}

fn assert_refused_beside(path: &Path, expected: fn(&RedbOpenError) -> bool) {
    let refused = reset(path).map(|(_, report)| report);
    assert!(refused.as_ref().is_err_and(expected), "{refused:?}");
    assert!(!refused.expect_err("refus").is_damaged());
    assert!(!preserved(path, 1).exists());
    assert!(!beside(path, ".new").exists());
}

#[test]
fn a_healthy_journal_is_not_reset_and_still_opens() {
    let scratch = Scratch::new();
    let path = scratch.path();
    written(&path, &[registry(1), state(2)]);
    assert_refused(&path, |e| matches!(e, RedbOpenError::NotDamaged));
    let store = open(&path);
    assert!(holds(&store, &registry(1)) && holds(&store, &state(2)));
}

/// Comme après un arrêt brutal : `redb` a une réparation à faire à l'ouverture.
#[test]
fn a_healthy_journal_left_by_a_killed_process_is_not_reset() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let mut store = open(&path);
    assert_eq!(store.insert(registry(1)), Ok(Inserted::New));
    store.commit().expect("validation");
    kill(store);
    assert_refused(&path, |e| matches!(e, RedbOpenError::NotDamaged));
    assert!(holds(&open(&path), &registry(1)));
}

fn set_metadata(path: &Path, key: &[u8], value: &[u8]) {
    let database = Database::open(path).expect("redb");
    let write = database.begin_write().expect("écriture");
    write
        .open_table(METADATA)
        .expect("table")
        .insert(key, value)
        .expect("métadonnée");
    write.commit().expect("validation");
}

#[test]
fn a_journal_that_is_not_damaged_but_not_ours_is_not_reset() {
    let scratch = Scratch::new();
    let theatre = scratch.path();
    written(&theatre, &[]);
    set_metadata(&theatre, b"theatre", b"t2");
    assert_refused(&theatre, |e| {
        matches!(e, RedbOpenError::OtherTheatre { .. })
    });

    let node = scratch.path();
    written(&node, &[]);
    set_metadata(&node, b"node_key", &[8; 32]);
    assert_refused(
        &node,
        |e| matches!(e, RedbOpenError::OtherNode { found } if *found == PublicKey([8; 32])),
    );

    let schema = scratch.path();
    written(&schema, &[]);
    set_metadata(&schema, b"schema", &9_u32.to_be_bytes());
    assert_refused(&schema, |e| {
        matches!(e, RedbOpenError::UnsupportedSchema { .. })
    });

    let other = scratch.path();
    drop(Database::create(&other).expect("redb"));
    assert_refused(&other, |e| matches!(e, RedbOpenError::NotAJournal));
}

#[test]
fn an_open_or_absent_journal_is_not_reset() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let holder = open(&path);
    assert_held_refused(&path, |e| matches!(e, RedbOpenError::AlreadyOpen));
    drop(holder);

    let foreign = Database::create(&path).expect("redb");
    assert_held_refused(&path, |e| matches!(e, RedbOpenError::AlreadyOpen));
    drop(foreign);

    let absent = scratch.path();
    let refused = reset(&absent).map(|(_, report)| report);
    assert!(
        matches!(
            refused,
            Err(RedbOpenError::Io(std::io::ErrorKind::NotFound))
        ),
        "{refused:?}"
    );
    assert!(!absent.exists());
}

/// Une page abîmée fait paniquer `redb` à la lecture sans contrôle : la remise à zéro aboutit
/// quand même, avec ce qui se lit.
#[test]
fn damaged_pages_never_stop_a_reset() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let ops: Vec<_> = (1..=60).map(registry).collect();
    written(&path, &ops);
    let image = bytes(&path);
    let mut some_but_not_all = 0_u32;
    let mut both_ends = 0_u32;
    for start in (0..image.len()).step_by(4096) {
        let mut damaged = image.clone();
        let end = image.len().min(start + 4096);
        if damaged[start..end].iter().all(|byte| *byte == 0) {
            continue;
        }
        damaged[start..end].fill(0);
        std::fs::write(&path, &damaged).expect("écriture");
        // Une page libre à zéro laisse le journal sain.
        if try_open(&path).is_ok() {
            self::damaged(&path);
        }
        let damaged = bytes(&path);
        let (store, report) = reset(&path).expect("remise à zéro");
        assert!(bytes(&report.preserved) == damaged, "page {start}");
        let kept = ops.iter().filter(|op| holds(&store, op)).count();
        assert_eq!(report.recovered, kept, "page {start}");
        some_but_not_all += u32::from(kept > 0 && kept < ops.len());
        let ends = [ops.first(), ops.last()].map(|op| op.is_some_and(|op| holds(&store, op)));
        both_ends += u32::from(ends == [true, true] && kept < ops.len());
        std::fs::remove_file(report.preserved).expect("retrait");
    }
    assert!(some_but_not_all > 0, "aucune page de lignes abîmée");
    assert!(both_ends > 0, "rien de repris au-delà d'une page illisible");
}

/// Ce que rend une copie de secours qui met des zéros à la place des endroits illisibles.
#[test]
fn a_copy_with_zeroed_places_is_damaged_and_can_be_reset() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let ops: Vec<_> = (1..=60).map(registry).collect();
    written(&path, &ops);
    let image = bytes(&path);
    let rows: Vec<_> = (0..image.len() / 4096)
        .filter(|page| {
            image[page * 4096..(page + 1) * 4096]
                .windows(14)
                .any(|seen| seen == b"/t1/_mx/state/")
        })
        .collect();
    let row = rows[rows.len() / 2] * 4096;
    // Une page de lignes, puis le premier secteur de l'en-tête, puis sa page entière.
    for (zeroed, header) in [(row..row + 4096, false), (0..512, true), (0..4096, true)] {
        let mut copy = image.clone();
        copy[zeroed.clone()].fill(0);
        std::fs::write(&path, &copy).expect("écriture");
        let refused = try_open(&path).map(drop);
        assert!(
            refused.as_ref().is_err_and(RedbOpenError::is_damaged),
            "{zeroed:?} : {refused:?}"
        );

        let (store, report) = reset(&path).expect("remise à zéro");

        let kept = ops.iter().filter(|op| holds(&store, op)).count();
        assert_eq!(report.recovered, kept, "{zeroed:?}");
        if header {
            assert_eq!(kept, 0, "{zeroed:?}");
        } else {
            assert!((1..ops.len()).contains(&kept), "{zeroed:?} : {kept}");
        }
        std::fs::remove_file(report.preserved).expect("retrait");
    }
}

#[cfg(unix)]
#[test]
fn a_reset_keeps_the_permissions_and_follows_a_symbolic_link() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let scratch = Scratch::new();
    let target = scratch.path();
    let link = scratch.path();
    written(&target, &[registry(1)]);
    damaged(&target);
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).expect("droits");
    symlink(&target, &link).expect("lien");

    let (store, report) = reset(&link).expect("remise à zéro");

    assert_eq!(report.preserved, preserved(&target, 1));
    assert_eq!(std::fs::read_link(&link).expect("lien"), target);
    let mode = std::fs::metadata(&target)
        .expect("état")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(holds(&store, &registry(1)));
}

/// Dossier où l'on peut créer des fichiers sans pouvoir l'ouvrir, donc sans le forcer.
#[cfg(unix)]
#[test]
fn a_parent_directory_that_cannot_be_synced_is_an_error() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = Scratch::new();
    let directory = scratch.path();
    std::fs::create_dir(&directory).expect("dossier");
    let mode = |mode| {
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(mode))
            .expect("droits");
    };
    mode(0o300);
    if std::fs::File::open(&directory).is_ok() {
        // Sauté : les droits sont sans effet pour ce compte (administrateur).
        mode(0o700);
        return;
    }
    let path = directory.join("journal.redb");
    let refused = try_open(&path);
    mode(0o700);
    assert!(
        matches!(
            refused,
            Err(RedbOpenError::Io(std::io::ErrorKind::PermissionDenied))
        ),
        "{refused:?}"
    );
    assert!(!path.exists(), "aucun journal dans un dossier non forcé");
}

#[test]
fn a_leftover_of_an_interrupted_creation_does_not_block_the_first_opening() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let mut leftover = path.as_os_str().to_owned();
    leftover.push(".new");
    std::fs::write(&leftover, b"a moitie").expect("reste");
    written(&path, &[state(1)]);
    assert!(holds(&open(&path), &state(1)));
}

/// Le verrou porte sur un fichier à part : il tient pendant que le journal est remplacé.
#[test]
fn the_lock_beside_the_journal_keeps_opening_and_reset_out() {
    let scratch = Scratch::new();
    let path = scratch.path();
    written(&path, &[]);
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let lock = std::fs::File::open(name).expect("verrou");
    lock.try_lock()
        .expect("verrou libre une fois le journal fermé");
    assert!(matches!(try_open(&path), Err(RedbOpenError::AlreadyOpen)));
    assert_refused(&path, |e| matches!(e, RedbOpenError::AlreadyOpen));
}

/// Le registre refuse de se construire sur une opération d'un autre théâtre : la reprendre
/// laisserait un journal inutilisable.
#[test]
fn only_registry_operations_of_the_requested_theatre_are_taken_back() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let ours = registry(1);
    let theirs = verified("/t2/_mx/state/key/0000000000000002", 2);
    written(&path, &[theirs.clone(), ours.clone()]);
    set_metadata(&path, b"schema", &[0; 2]);

    let (store, report) = reset(&path).expect("remise à zéro");

    assert_eq!(report.recovered, 1);
    assert!(holds(&store, &ours) && !holds(&store, &theirs));
}

/// Rien de ce qui tient à l'accès n'est un dégât : ni `open` ni `reset` ne touchent au fichier.
#[test]
fn an_unreachable_journal_is_neither_damaged_nor_reset() {
    let refusals = |path: &Path| {
        [try_open(path).map(drop), reset(path).map(drop)].map(|refused| refused.expect_err("refus"))
    };
    let scratch = Scratch::new();

    let directory = scratch.path();
    std::fs::create_dir(&directory).expect("dossier");
    for refused in refusals(&directory) {
        assert!(!refused.is_damaged(), "{refused:?}");
    }
    assert!(directory.is_dir() && !preserved(&directory, 1).exists());

    let held = scratch.path();
    std::fs::write(&held, b"abime").expect("fichier");
    let mut name = held.as_os_str().to_owned();
    name.push(".lock");
    let lock = std::fs::File::create(name).expect("verrou");
    lock.try_lock().expect("verrou");
    for refused in refusals(&held) {
        assert!(matches!(refused, RedbOpenError::AlreadyOpen), "{refused:?}");
        assert!(!refused.is_damaged());
    }
    assert_eq!(bytes(&held), b"abime");
    assert!(!preserved(&held, 1).exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Aucun droit, puis lecture seule.
        for denied in [0, 0o400] {
            let forbidden = scratch.path();
            std::fs::write(&forbidden, b"abime").expect("fichier");
            let mode = |mode| {
                std::fs::set_permissions(&forbidden, std::fs::Permissions::from_mode(mode))
                    .expect("droits");
            };
            mode(denied);
            // Sauté si les droits sont sans effet pour ce compte (administrateur).
            if std::fs::OpenOptions::new()
                .write(true)
                .open(&forbidden)
                .is_err()
            {
                for refused in refusals(&forbidden) {
                    assert!(
                        matches!(
                            refused,
                            RedbOpenError::Io(std::io::ErrorKind::PermissionDenied)
                        ),
                        "{denied:o} : {refused:?}"
                    );
                    assert!(!refused.is_damaged());
                }
                let kept = std::fs::metadata(&forbidden).expect("état").permissions();
                assert_eq!(kept.mode() & 0o777, denied);
                mode(0o600);
                assert_eq!(bytes(&forbidden), b"abime");
                assert!(!preserved(&forbidden, 1).exists());
                assert!(!beside(&forbidden, ".new").exists());
            }
            mode(0o600);
        }
    }
}

/// Sur ces octets, `redb` panique deux fois en fermant la base lue sans contrôle, ce qui arrête
/// le processus.
#[test]
fn closing_a_damaged_base_never_stops_the_process() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let ops: Vec<_> = (1..=8).map(registry).collect();
    written(&path, &ops);
    let image = bytes(&path);
    for at in 36_864..36_880 {
        let mut damaged = image.clone();
        damaged[at] ^= 16;
        std::fs::write(&path, &damaged).expect("écriture");
        let (store, report) = reset(&path).expect("remise à zéro");
        drop(store);
        std::fs::remove_file(report.preserved).expect("retrait");
    }
}

#[test]
fn a_reset_is_repeated_at_every_opening_until_the_host_acknowledges_it() {
    let scratch = Scratch::new();
    let path = scratch.path();
    written(&path, &[registry(1), registry(2)]);
    damaged(&path);
    let (store, report) = reset(&path).expect("remise à zéro");
    assert_eq!(report.recovered, 2);
    assert_eq!(store.pending_reset(), Some(&report));
    kill(store);

    for _ in 0..3 {
        let store = open(&path);
        assert_eq!(store.pending_reset(), Some(&report));
        kill(store);
    }

    let mut store = open(&path);
    assert_eq!(store.acknowledge_reset(), Ok(()));
    assert_eq!(store.pending_reset(), None);
    kill(store);
    for number in 3..6 {
        let mut store = open(&path);
        assert_eq!(store.pending_reset(), None);
        assert_eq!(store.insert(state(number)), Ok(Inserted::New));
        store.commit().expect("validation");
    }
}

#[test]
fn a_reset_that_took_nothing_back_is_repeated_as_such() {
    let scratch = Scratch::new();
    let path = scratch.path();
    std::fs::write(&path, b"abime").expect("fichier");
    let (store, report) = reset(&path).expect("remise à zéro");
    drop(store);
    let store = open(&path);
    let pending = store.pending_reset().expect("trace");
    assert_eq!(pending, &report);
    assert!(pending.to_string().contains("AUCUNE opération"));
}

#[test]
fn operations_written_before_the_acknowledgement_are_kept_by_it() {
    let scratch = Scratch::new();
    let path = scratch.path();
    written(&path, &[registry(1)]);
    damaged(&path);
    let (mut store, report) = reset(&path).expect("remise à zéro");
    let observation = verified("/t1/c1/obs/pos/a", 5);
    for op in [state(2), observation.clone()] {
        assert_eq!(store.insert(op), Ok(Inserted::New));
    }
    store.commit().expect("validation");
    assert_eq!(store.pending_reset(), Some(&report));
    assert_eq!(store.acknowledge_reset(), Ok(()));
    assert_eq!(store.insert(state(3)), Ok(Inserted::New));
    store.commit().expect("validation");
    drop(store);
    let store = open(&path);
    assert_eq!(store.pending_reset(), None);
    for op in [registry(1), state(2), observation, state(3)] {
        assert!(holds(&store, &op));
    }
}

#[test]
fn acknowledging_without_a_reset_does_nothing() {
    let scratch = Scratch::new();
    let path = scratch.path();
    written(&path, &[state(1)]);
    let mut store = open(&path);
    assert_eq!(store.pending_reset(), None);
    // Sous Windows, le verrou de `redb` interdit de lire un journal ouvert.
    #[cfg(unix)]
    let before = bytes(&path);
    assert_eq!(store.acknowledge_reset(), Ok(()));
    #[cfg(unix)]
    assert!(bytes(&path) == before, "écriture sans trace");
    assert!(holds(&store, &state(1)));
}

#[test]
fn a_journal_damaged_again_before_the_acknowledgement_reports_the_second_reset() {
    let scratch = Scratch::new();
    let path = scratch.path();
    written(&path, &[registry(1)]);
    damaged(&path);
    let first_damaged = bytes(&path);
    let (mut store, _) = reset(&path).expect("remise à zéro");
    assert_eq!(store.insert(registry(2)), Ok(Inserted::New));
    store.commit().expect("validation");
    drop(store);
    damaged(&path);
    let second_damaged = bytes(&path);

    let (store, report) = reset(&path).expect("remise à zéro");

    assert_eq!(report.preserved, preserved(&path, 2));
    assert_eq!(report.recovered, 2);
    drop(store);
    assert_eq!(open(&path).pending_reset(), Some(&report));
    assert!(bytes(&preserved(&path, 1)) == first_damaged);
    assert!(bytes(&preserved(&path, 2)) == second_damaged);
}

#[test]
fn a_malformed_reset_trace_is_damage() {
    for length in [0, 9, 11] {
        let scratch = Scratch::new();
        let path = scratch.path();
        written(&path, &[]);
        set_metadata(&path, b"pending_reset", &vec![0; length]);
        let refused = try_open(&path).map(drop);
        assert!(
            matches!(refused, Err(RedbOpenError::Metadata)),
            "{length} octets : {refused:?}"
        );
        drop(reset(&path).expect("remise à zéro"));
    }
}
