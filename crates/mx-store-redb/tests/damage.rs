//! Journal abîmé : refus propre, fichier laissé à l'octet près, et jamais une opération en moins.

mod common;
mod killed;

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::Path;

use common::{open, try_open, Scratch, NODE};
use killed::kill;
use mx_core::{Hlc, Operation, Priority, UnixMillis, VerifiedOp};
use mx_crypto::{seal, Ed25519Signer};
use mx_ports::{Inserted, Signer, Store};
use mx_store_redb::{RedbOpenError, RedbStore};
use redb::backends::InMemoryBackend;
use redb::{
    Builder, Database, DatabaseError, ReadableDatabase, ReadableTable, StorageBackend,
    TableDefinition, TableError,
};

/// Ce que parcourt un balayage. Chaque dégât remis à zéro force des dizaines d'écritures : sur un
/// vrai disque, la série complète prendrait des heures, et seul un échantillon fixe passe. Il ne
/// dit rien des octets, des bits, des pages ni des longueurs qu'il laisse de côté.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sweep {
    Whole,
    Sample,
}

/// Dossier en mémoire et série complète là où `/dev/shm` existe, sinon dossier sur disque et
/// échantillon.
fn scratch_and_sweep() -> (Scratch, Sweep) {
    let memory = Path::new("/dev/shm");
    if memory.is_dir() {
        (Scratch::under(memory), Sweep::Whole)
    } else {
        (Scratch::new(), Sweep::Sample)
    }
}

/// Une opération sur deux est de la cellule `_mx`.
fn mixed(number: u64) -> VerifiedOp {
    let signer = Ed25519Signer::from_seed([1; 32]);
    let op = Operation::new(
        if number.is_multiple_of(2) {
            format!("/t1/_mx/state/key/{number:016x}")
        } else {
            format!("/t1/c1/state/track/{number}")
        }
        .parse()
        .expect("nom"),
        Vec::new(),
        Hlc::default()
            .local_write(UnixMillis(number))
            .expect("horloge"),
        signer.public_key(),
        Priority::Routine,
        vec![0xAB; 64],
    )
    .expect("opération");
    mx_crypto::open(seal(&op, &signer).expect("scellement")).expect("ouverture")
}

/// Image du fichier après `count` insertions rendues `New`, laissé comme par un processus tué ou
/// par une fermeture.
fn image(path: &Path, killed: bool, count: u64) -> (Vec<u8>, Vec<VerifiedOp>) {
    let ops: Vec<_> = (1..=count).map(mixed).collect();
    let mut store = open(path);
    for op in &ops {
        assert_eq!(store.insert(op.clone()), Ok(Inserted::New));
        store.commit().expect("validation");
    }
    if killed {
        kill(store);
    } else {
        drop(store);
    }
    (std::fs::read(path).expect("lecture"), ops)
}

/// Ce qu'ont rencontré les dégâts d'un balayage.
#[derive(Default)]
struct Tally {
    refusals: u32,
}

impl Tally {
    fn show(&self, what: &str) {
        eprintln!("{what} : {} refus", self.refusals);
        assert!(self.refusals > 0);
    }
}

/// Sur un journal que `open` juge abîmé, `reset` réussit et garde l'ancien à l'octet près.
fn reset_keeps(path: &Path, damaged: &[u8], what: &str) {
    let (_, report) = RedbStore::reset(path, "t1", NODE)
        .unwrap_or_else(|error| panic!("{what} : remise à zéro refusée : {error:?}"));
    assert!(
        std::fs::read(&report.preserved).expect("lecture") == damaged,
        "{what} : ancien fichier changé"
    );
    std::fs::remove_file(report.preserved).expect("retrait");
}

/// Ouvre `damaged` : le journal complet, que `reset` refuse, ou un refus « abîmé » qui ne touche
/// pas au fichier et que `reset` accepte.
fn refused_or_complete(
    path: &Path,
    damaged: &[u8],
    ops: &[VerifiedOp],
    what: &str,
    tally: &mut Tally,
) {
    std::fs::write(path, damaged).expect("écriture");
    match try_open(path) {
        Ok(store) => {
            for op in ops {
                assert_eq!(
                    store.get(&op.id()),
                    Ok(Some(op.clone())),
                    "{what} : perte muette"
                );
            }
            drop(store);
            let held = std::fs::read(path).expect("lecture");
            let refused = RedbStore::reset(path, "t1", NODE).map(|(_, report)| report);
            assert!(
                matches!(refused, Err(RedbOpenError::NotDamaged)),
                "{what} : {refused:?}"
            );
            assert!(
                std::fs::read(path).expect("lecture") == held,
                "{what} : fichier sain modifié par le refus"
            );
        }
        Err(error) => {
            assert!(error.is_damaged(), "{what} : {error:?}");
            let mut kept = path.as_os_str().to_owned();
            kept.push(".damaged-1");
            assert!(
                !Path::new(&kept).exists(),
                "{what} : remise à zéro sans ordre"
            );
            assert!(
                std::fs::read(path).expect("lecture") == damaged,
                "{what} : fichier modifié par le refus {error:?}"
            );
            tally.refusals += 1;
            reset_keeps(path, damaged, what);
        }
    }
}

fn flipped(image: &[u8], at: usize, bit: u8) -> Vec<u8> {
    let mut damaged = image.to_vec();
    damaged[at] ^= bit;
    damaged
}

/// Les octets de l'en-tête de `redb`, où se choisit la validation lue : les bits `first` sur les
/// 16 premiers, `after` sur les suivants.
fn damage_the_header(killed: bool, count: u64, first: &[u8], after: &[u8]) {
    let (scratch, sweep) = scratch_and_sweep();
    let path = scratch.path();
    let (image, ops) = image(&path, killed, count);
    let mut tally = Tally::default();
    // L'échantillon : l'octet des drapeaux, celui d'une taille et le début d'un emplacement de
    // validation, avec le premier des bits demandés.
    let (places, bits) = match sweep {
        Sweep::Whole => ((0..320).collect(), usize::MAX),
        Sweep::Sample => (vec![9, 16, 64], 1),
    };
    for at in places {
        for bit in (if at < 16 { first } else { after }).iter().take(bits) {
            let what = format!("octet {at} ^ {bit}");
            let damaged = flipped(&image, at, *bit);
            refused_or_complete(&path, &damaged, &ops, &what, &mut tally);
        }
    }
    tally.show(&format!(
        "en-tête, {count} opérations, tué {killed}, bits {after:?}"
    ));
}

/// Octets écrits des pages, pages entières à zéro et fichier tronqué.
fn damage_the_pages(killed: bool) {
    let (scratch, sweep) = scratch_and_sweep();
    let path = scratch.path();
    let (image, ops) = image(&path, killed, 8);
    let mut tally = Tally::default();
    let (stride, pages, lengths) = match sweep {
        Sweep::Whole => (
            97,
            (0..image.len()).step_by(4096).collect(),
            (1..image.len())
                .step_by(2999)
                .chain([image.len() - 1])
                .collect(),
        ),
        // L'échantillon : quelques octets, la page d'en-tête et la suivante, deux longueurs.
        Sweep::Sample => (4999, vec![0, 4096], vec![3000, image.len() - 1]),
    };
    let written = (320..image.len()).filter(|at| image[*at] != 0);
    for at in written.step_by(stride) {
        let damaged = flipped(&image, at, 1);
        let what = format!("octet {at}");
        refused_or_complete(&path, &damaged, &ops, &what, &mut tally);
    }
    for start in pages {
        let mut damaged = image.clone();
        let end = image.len().min(start + 4096);
        damaged[start..end].fill(0);
        if damaged != image {
            let what = format!("page {start}");
            refused_or_complete(&path, &damaged, &ops, &what, &mut tally);
        }
    }
    for length in lengths {
        let what = format!("tronqué à {length}");
        refused_or_complete(&path, &image[..length], &ops, &what, &mut tally);
    }
    tally.show(&format!("pages, tué {killed}"));
}

#[test]
fn a_damaged_header_of_a_closed_journal_never_drops_an_operation() {
    damage_the_header(false, 8, &[1, 2, 4, 8, 16, 32, 64, 128], &[1, 128]);
}

#[test]
fn bits_2_and_4_of_the_header_of_a_closed_journal() {
    damage_the_header(false, 8, &[], &[2, 4]);
}

#[test]
fn bits_8_and_16_of_the_header_of_a_closed_journal() {
    damage_the_header(false, 8, &[], &[8, 16]);
}

#[test]
fn bits_32_and_64_of_the_header_of_a_closed_journal() {
    damage_the_header(false, 8, &[], &[32, 64]);
}

#[test]
fn a_damaged_header_of_a_killed_journal_never_drops_an_operation() {
    damage_the_header(true, 8, &[1, 2, 4, 8, 16, 32, 64, 128], &[1, 128]);
}

#[test]
fn bits_2_and_4_of_the_header_of_a_killed_journal() {
    damage_the_header(true, 8, &[], &[2, 4]);
}

#[test]
fn bits_8_and_16_of_the_header_of_a_killed_journal() {
    damage_the_header(true, 8, &[], &[8, 16]);
}

#[test]
fn bits_32_and_64_of_the_header_of_a_killed_journal() {
    damage_the_header(true, 8, &[], &[32, 64]);
}

#[test]
fn damaged_pages_of_a_closed_journal_never_drop_an_operation() {
    damage_the_pages(false);
}

#[test]
fn damaged_pages_of_a_killed_journal_never_drop_an_operation() {
    damage_the_pages(true);
}

#[test]
fn a_killed_journal_opens_with_every_operation() {
    let scratch = Scratch::new();
    let (image, ops) = image(&scratch.path(), true, 8);
    let path = scratch.path();
    std::fs::write(&path, image).expect("écriture");
    let store = open(&path);
    for op in ops {
        assert_eq!(store.get(&op.id()), Ok(Some(op)));
    }
}

/// Ces deux bits font finir le fichier avant ce que `redb` y cherche.
#[test]
fn byte_16_of_a_larger_journal_can_be_reset() {
    for killed in [false, true] {
        let (scratch, _) = scratch_and_sweep();
        let path = scratch.path();
        let (image, ops) = image(&path, killed, 60);
        let mut tally = Tally::default();
        for bit in [8, 16] {
            let what = format!("60 opérations, octet 16 ^ {bit}, tué {killed}");
            let damaged = flipped(&image, 16, bit);
            std::fs::write(&path, &damaged).expect("écriture");
            let refused = try_open(&path).map(drop);
            // Journal tué : la lecture bute sur la fin du fichier. Journal fermé : `redb` compare
            // d'abord la taille à son en-tête.
            let cut_short = match &refused {
                Err(RedbOpenError::Truncated) => killed,
                Err(RedbOpenError::Redb(error)) => {
                    !killed
                        && matches!(&**error, redb::Error::Corrupted(why)
                            if why.starts_with("File truncated"))
                }
                _ => false,
            };
            assert!(cut_short, "{what} : {refused:?}");
            refused_or_complete(&path, &damaged, &ops, &what, &mut tally);
        }
        tally.show(&format!("octet 16, tué {killed}"));
    }
}

#[test]
fn a_journal_cut_short_is_damaged_and_can_be_reset() {
    let (scratch, sweep) = scratch_and_sweep();
    let path = scratch.path();
    let (image, _) = image(&path, false, 8);
    // L'échantillon : les deux bords de chaque sorte d'erreur.
    let lengths = match sweep {
        Sweep::Whole => (0..=400).collect(),
        Sweep::Sample => vec![0, 1, 8, 9, 319, 320, 400],
    };
    let mut sorts = BTreeSet::new();
    for length in lengths {
        let what = format!("tronqué à {length}");
        std::fs::write(&path, &image[..length]).expect("écriture");
        let refused = try_open(&path).map(drop);
        assert!(
            refused.as_ref().is_err_and(RedbOpenError::is_damaged),
            "{what} : {refused:?}"
        );
        sorts.insert(match refused {
            Err(RedbOpenError::Empty) => "Empty",
            Err(RedbOpenError::NotRedb) => "NotRedb",
            Err(RedbOpenError::Truncated) => "Truncated",
            Err(RedbOpenError::Redb(error)) if matches!(*error, redb::Error::Corrupted(_)) => {
                "Corrupted"
            }
            other => panic!("{what} : {other:?}"),
        });
        reset_keeps(&path, &image[..length], &what);
    }
    assert_eq!(
        sorts.into_iter().collect::<Vec<_>>(),
        ["Corrupted", "Empty", "NotRedb", "Truncated"]
    );
}

/// Ces octets portent les types des tables : sans contrôle, l'identité ne se lit pas, et seule
/// une ouverture avec contrôle dit le journal abîmé.
#[test]
fn an_identity_that_cannot_be_read_on_a_damaged_journal_can_be_reset() {
    let (scratch, sweep) = scratch_and_sweep();
    let path = scratch.path();
    let ops: Vec<_> = (1..=8).map(|number| mixed(2 * number)).collect();
    let mut store = open(&path);
    for op in &ops {
        assert_eq!(store.insert(op.clone()), Ok(Inserted::New));
        store.commit().expect("validation");
    }
    drop(store);
    let image = std::fs::read(&path).expect("lecture");
    let mut tally = Tally::default();
    let places = match sweep {
        Sweep::Whole => (16_480..16_504).collect(),
        Sweep::Sample => vec![16_480, 16_492],
    };
    for at in places {
        let what = format!("octet {at}");
        let damaged = flipped(&image, at, 1);
        refused_or_complete(&path, &damaged, &ops, &what, &mut tally);
    }
    tally.show("types des tables");
}

/// Ce que la lecture sans contrôle croit lire de différent dans l'identité du fichier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Misread {
    Node,
    Theatre,
    Version,
    NotAJournal,
}

/// `redb` force le disque en ouvrant : l'échantillon cherche dans une copie en mémoire.
fn opened(copy: &Path, damaged: &[u8], sweep: Sweep) -> Result<Database, DatabaseError> {
    match sweep {
        Sweep::Whole => {
            std::fs::write(copy, damaged).expect("écriture");
            Builder::new().open(copy)
        }
        Sweep::Sample => {
            let memory = InMemoryBackend::new();
            let length = u64::try_from(damaged.len()).expect("taille");
            memory.set_len(length).expect("taille");
            memory.write(0, damaged).expect("écriture");
            Builder::new().create_with_backend(memory)
        }
    }
}

fn misread(copy: &Path, damaged: &[u8], sweep: Sweep) -> Option<Misread> {
    const METADATA: TableDefinition<&[u8], &[u8]> = TableDefinition::new("mx_metadata");
    let mut found = None;
    // La base est lâchée pendant une panique, pour que `redb` n'y écrive pas en la fermant.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Ok(database) = opened(copy, damaged, sweep) else {
            return;
        };
        let read = database.begin_read().expect("lecture");
        match read.open_table(METADATA) {
            Err(TableError::TableDoesNotExist(_)) => found = Some(Misread::NotAJournal),
            Err(_) => {}
            Ok(table) => {
                for (key, ours, sort) in [
                    (&b"schema"[..], &2_u32.to_be_bytes()[..], Misread::Version),
                    (b"theatre", b"t1", Misread::Theatre),
                    (b"node_key", &NODE.0, Misread::Node),
                ] {
                    let Ok(Some(value)) = table.get(key) else {
                        break;
                    };
                    let sized = sort == Misread::Theatre || value.value().len() == ours.len();
                    if sized && value.value() != ours {
                        found = Some(sort);
                        break;
                    }
                }
            }
        }
        resume_unwind(Box::new(()));
    }));
    found
}

/// Journal de `count` opérations `_mx`, fermé, et la place de ses octets écrits.
fn registry_image(path: &Path, count: u64) -> (Vec<u8>, Vec<VerifiedOp>, Vec<usize>) {
    let ops: Vec<_> = (1..=count).map(|number| mixed(2 * number)).collect();
    let mut store = open(path);
    for op in &ops {
        assert_eq!(store.insert(op.clone()), Ok(Inserted::New));
        store.commit().expect("validation");
    }
    drop(store);
    let image = std::fs::read(path).expect("lecture");
    let written = (0..image.len()).filter(|at| image[*at] != 0).collect();
    (image, ops, written)
}

/// Ligne d'un journal : CRC-32 (IEEE) du numéro d'arrivée et de l'enveloppe, puis l'enveloppe.
fn row(arrival: u64, envelope: &[u8]) -> Vec<u8> {
    let mut crc = !0_u32;
    for byte in arrival.to_be_bytes().iter().chain(envelope) {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    [&(!crc).to_be_bytes()[..], envelope].concat()
}

/// Comme [`registry_image`], mais les lignes sont écrites par `redb` seul, en une validation :
/// `RedbStore` force le disque deux fois par validation, et `nextest` lance chaque test dans son
/// processus. La disposition des pages n'est donc pas celle d'un journal tenu par `RedbStore`.
fn sample_image(path: &Path, count: u64) -> (Vec<u8>, Vec<VerifiedOp>, Vec<usize>) {
    const OPERATIONS: TableDefinition<u64, &[u8]> = TableDefinition::new("mx_operations");
    let ops: Vec<_> = (1..=count).map(|number| mixed(2 * number)).collect();
    drop(open(path));
    let database = Database::open(path).expect("redb");
    let write = database.begin_write().expect("écriture");
    {
        let mut table = write.open_table(OPERATIONS).expect("table");
        for (arrival, op) in (0_u64..).zip(&ops) {
            let row = row(arrival, &op.to_envelope().encode());
            table.insert(arrival, row.as_slice()).expect("ligne");
        }
    }
    write.commit().expect("validation");
    // Comme `RedbStore` : les deux validations de l'en-tête portent les lignes.
    let again = database.begin_write().expect("écriture");
    again.commit().expect("validation");
    drop(database);
    let image = std::fs::read(path).expect("lecture");
    let written = (0..image.len()).filter(|at| image[*at] != 0).collect();
    (image, ops, written)
}

/// Le bit 0 des octets écrits : la part `part` sur `parts`. L'échantillon s'arrête au premier
/// dégât refusé, cherché à partir d'un endroit du fichier propre à la part.
fn flip_written_bytes(count: u64, part: usize, parts: usize) {
    let (scratch, sweep) = scratch_and_sweep();
    let path = scratch.path();
    let (image, ops, written) = match sweep {
        Sweep::Whole => registry_image(&path, count),
        Sweep::Sample => sample_image(&path, count),
    };
    let mut tally = Tally::default();
    let places: Vec<_> = written.iter().skip(part).step_by(parts).copied().collect();
    // La série complète va d'octet en octet. L'échantillon saute, pour sortir vite d'une page
    // libre, où rien n'est refusé.
    let (start, jump) = match sweep {
        Sweep::Whole => (0, 1),
        Sweep::Sample => (places.len() * part / parts, 101),
    };
    for turn in 0..places.len() {
        let at = places[(start + turn * jump) % places.len()];
        let what = format!("{count} opérations, octet {at}");
        refused_or_complete(&path, &flipped(&image, at, 1), &ops, &what, &mut tally);
        if sweep == Sweep::Sample && tally.refusals > 0 {
            break;
        }
    }
    tally.show(&format!("{count} opérations, part {part} sur {parts}"));
}

/// Les octets dont le bit inversé fait lire, sans contrôle, l'identité d'un autre journal : chaque
/// sorte doit être rencontrée, et chacun doit pouvoir être remis à zéro.
fn reset_every_misread_identity(count: u64) {
    let (scratch, sweep) = scratch_and_sweep();
    let (path, copy) = (scratch.path(), scratch.path());
    let (image, ops, written) = registry_image(&path, count);
    let mut tally = Tally::default();
    let mut sorts = BTreeMap::new();
    for at in written {
        // L'échantillon cherche sans remettre à zéro, puis ne prend que le premier octet de
        // chaque sorte.
        if sweep == Sweep::Sample && sorts.len() == 4 {
            break;
        }
        let damaged = flipped(&image, at, 1);
        if let Some(sort) = misread(&copy, &damaged, sweep) {
            if sweep == Sweep::Sample && sorts.contains_key(&sort) {
                continue;
            }
            *sorts.entry(sort).or_insert(0_u32) += 1;
            let what = format!("{count} opérations, octet {at}, {sort:?}");
            refused_or_complete(&path, &damaged, &ops, &what, &mut tally);
        }
    }
    tally.show(&format!("{count} opérations, identité lue autre {sorts:?}"));
    let met: Vec<_> = sorts.into_keys().collect();
    use Misread::{Node, NotAJournal, Theatre, Version};
    assert_eq!(met, [Node, Theatre, Version, NotAJournal]);
}

#[test]
fn a_misread_identity_of_a_journal_of_8_operations_can_be_reset() {
    reset_every_misread_identity(8);
}

#[test]
fn a_misread_identity_of_a_journal_of_60_operations_can_be_reset() {
    reset_every_misread_identity(60);
}

macro_rules! sweeps {
    ($count:literal, $parts:literal: $($name:ident $part:literal),*) => {$(
        #[test]
        fn $name() {
            flip_written_bytes($count, $part, $parts);
        }
    )*};
}

sweeps!(8, 4: written_bytes_of_8_operations_1 0, written_bytes_of_8_operations_2 1,
    written_bytes_of_8_operations_3 2, written_bytes_of_8_operations_4 3);
sweeps!(60, 40: written_bytes_of_60_operations_1 0, written_bytes_of_60_operations_2 1,
    written_bytes_of_60_operations_3 2, written_bytes_of_60_operations_4 3,
    written_bytes_of_60_operations_5 4, written_bytes_of_60_operations_6 5,
    written_bytes_of_60_operations_7 6, written_bytes_of_60_operations_8 7,
    written_bytes_of_60_operations_9 8, written_bytes_of_60_operations_10 9,
    written_bytes_of_60_operations_11 10, written_bytes_of_60_operations_12 11,
    written_bytes_of_60_operations_13 12, written_bytes_of_60_operations_14 13,
    written_bytes_of_60_operations_15 14, written_bytes_of_60_operations_16 15,
    written_bytes_of_60_operations_17 16, written_bytes_of_60_operations_18 17,
    written_bytes_of_60_operations_19 18, written_bytes_of_60_operations_20 19,
    written_bytes_of_60_operations_21 20, written_bytes_of_60_operations_22 21,
    written_bytes_of_60_operations_23 22, written_bytes_of_60_operations_24 23,
    written_bytes_of_60_operations_25 24, written_bytes_of_60_operations_26 25,
    written_bytes_of_60_operations_27 26, written_bytes_of_60_operations_28 27,
    written_bytes_of_60_operations_29 28, written_bytes_of_60_operations_30 29,
    written_bytes_of_60_operations_31 30, written_bytes_of_60_operations_32 31,
    written_bytes_of_60_operations_33 32, written_bytes_of_60_operations_34 33,
    written_bytes_of_60_operations_35 34, written_bytes_of_60_operations_36 35,
    written_bytes_of_60_operations_37 36, written_bytes_of_60_operations_38 37,
    written_bytes_of_60_operations_39 38, written_bytes_of_60_operations_40 39);
