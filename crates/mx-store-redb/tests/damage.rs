//! Journal abîmé : refus propre, fichier laissé à l'octet près, et jamais une opération en moins.

mod common;

use std::path::Path;

use common::{open, try_open, Scratch, NODE};
use mx_core::{Hlc, Operation, Priority, UnixMillis, VerifiedOp};
use mx_crypto::{seal, Ed25519Signer};
use mx_ports::{Inserted, Signer, Store};
use mx_store_redb::{RedbOpenError, RedbStore};

/// En mémoire là où `/dev/shm` existe : un balayage force des milliers de fois le disque.
fn in_memory() -> Scratch {
    let memory = Path::new("/dev/shm");
    if memory.is_dir() {
        Scratch::under(memory)
    } else {
        Scratch::new()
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

/// Image du fichier après `count` insertions rendues `New` : prise journal ouvert, comme après un
/// processus tué, ou après une fermeture.
fn image(path: &Path, killed: bool, count: u64) -> (Vec<u8>, Vec<VerifiedOp>) {
    let ops: Vec<_> = (1..=count).map(mixed).collect();
    let mut store = open(path);
    for op in &ops {
        assert_eq!(store.insert(op.clone()), Ok(Inserted::New));
    }
    let live = killed.then(|| std::fs::read(path).expect("lecture"));
    drop(store);
    let bytes = live.unwrap_or_else(|| std::fs::read(path).expect("lecture"));
    (bytes, ops)
}

/// Ce qu'ont rencontré les dégâts d'un balayage.
#[derive(Default)]
struct Tally {
    refusals: u32,
    /// Refus dont l'identité lue n'est pas la nôtre : `reset` y est essayé sans rien affirmer.
    other_identity: u32,
}

impl Tally {
    fn show(&self, what: &str) {
        eprintln!(
            "{what} : {} refus, dont {} à l'identité lue autre",
            self.refusals, self.other_identity
        );
        assert!(self.refusals > 0);
    }
}

/// Sur un journal que `open` juge abîmé, `reset` réussit et garde l'ancien à l'octet près.
fn reset_keeps(path: &Path, damaged: &[u8], what: &str, tally: &mut Tally) {
    use RedbOpenError as E;
    match RedbStore::reset(path, "t1", NODE) {
        Ok((_, report)) => {
            assert!(
                std::fs::read(&report.preserved).expect("lecture") == damaged,
                "{what} : ancien fichier changé"
            );
            std::fs::remove_file(report.preserved).expect("retrait");
        }
        Err(
            E::OtherNode { .. }
            | E::OtherTheatre { .. }
            | E::UnsupportedSchema { .. }
            | E::NotAJournal,
        ) => tally.other_identity += 1,
        Err(error) => panic!("{what} : remise à zéro refusée : {error:?}"),
    }
}

/// Ouvre `damaged` : le journal complet, ou un refus « abîmé » qui ne touche pas au fichier.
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
            reset_keeps(path, damaged, what, tally);
        }
    }
}

fn flipped(image: &[u8], at: usize, bit: u8) -> Vec<u8> {
    let mut damaged = image.to_vec();
    damaged[at] ^= bit;
    damaged
}

/// Chaque octet de l'en-tête de `redb`, où se choisit la validation lue : `first` sur les 16
/// premiers, `after` sur les suivants.
fn damage_the_header(killed: bool, count: u64, first: &[u8], after: &[u8]) {
    let scratch = in_memory();
    let path = scratch.path();
    let (image, ops) = image(&path, killed, count);
    let mut tally = Tally::default();
    for at in 0..320 {
        for bit in if at < 16 { first } else { after } {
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
    let scratch = in_memory();
    let path = scratch.path();
    let (image, ops) = image(&path, killed, 8);
    let mut tally = Tally::default();
    let written = (320..image.len()).filter(|at| image[*at] != 0);
    for at in written.step_by(97) {
        let damaged = flipped(&image, at, 1);
        let what = format!("octet {at}");
        refused_or_complete(&path, &damaged, &ops, &what, &mut tally);
    }
    for start in (0..image.len()).step_by(4096) {
        let mut damaged = image.clone();
        let end = image.len().min(start + 4096);
        damaged[start..end].fill(0);
        if damaged != image {
            let what = format!("page {start}");
            refused_or_complete(&path, &damaged, &ops, &what, &mut tally);
        }
    }
    for length in (1..image.len()).step_by(2999).chain([image.len() - 1]) {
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
        let scratch = in_memory();
        let path = scratch.path();
        let (image, ops) = image(&path, killed, 60);
        let mut tally = Tally::default();
        for bit in [8, 16] {
            let what = format!("60 opérations, octet 16 ^ {bit}, tué {killed}");
            refused_or_complete(&path, &flipped(&image, 16, bit), &ops, &what, &mut tally);
        }
    }
}

#[test]
fn a_journal_cut_short_is_damaged_and_can_be_reset() {
    let scratch = in_memory();
    let path = scratch.path();
    let (image, _) = image(&path, false, 8);
    let mut tally = Tally::default();
    for length in 0..=400 {
        let what = format!("tronqué à {length}");
        std::fs::write(&path, &image[..length]).expect("écriture");
        let refused = try_open(&path).map(drop);
        assert!(
            refused.as_ref().is_err_and(RedbOpenError::is_damaged),
            "{what} : {refused:?}"
        );
        reset_keeps(&path, &image[..length], &what, &mut tally);
    }
    assert_eq!(tally.other_identity, 0, "aucune identité ne se lit ici");
}

/// Ces octets portent les types des tables : sans contrôle, l'identité ne se lit pas, et seule
/// une ouverture avec contrôle dit le journal abîmé.
#[test]
fn an_identity_that_cannot_be_read_on_a_damaged_journal_can_be_reset() {
    let scratch = in_memory();
    let path = scratch.path();
    let ops: Vec<_> = (1..=8).map(|number| mixed(2 * number)).collect();
    let mut store = open(&path);
    for op in &ops {
        assert_eq!(store.insert(op.clone()), Ok(Inserted::New));
    }
    drop(store);
    let image = std::fs::read(&path).expect("lecture");
    let mut tally = Tally::default();
    for at in 16_480..16_504 {
        let what = format!("octet {at}");
        let damaged = flipped(&image, at, 1);
        refused_or_complete(&path, &damaged, &ops, &what, &mut tally);
    }
    tally.show("types des tables");
}
