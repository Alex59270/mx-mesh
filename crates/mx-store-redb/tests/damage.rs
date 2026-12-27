//! Journal abîmé : refus propre, fichier laissé à l'octet près, et jamais une opération en moins.

mod common;

use std::path::Path;

use common::{open, try_open, Scratch};
use mx_core::{Hlc, Operation, Priority, UnixMillis, VerifiedOp};
use mx_crypto::{seal, Ed25519Signer};
use mx_ports::{Inserted, Signer, Store};

fn state(number: u64) -> VerifiedOp {
    let signer = Ed25519Signer::from_seed([1; 32]);
    let op = Operation::new(
        format!("/t1/c1/state/track/{number}").parse().expect("nom"),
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

/// Image du fichier après huit insertions rendues `New` : prise journal ouvert, comme après un
/// processus tué, ou après une fermeture.
fn image(path: &Path, killed: bool) -> (Vec<u8>, Vec<VerifiedOp>) {
    let ops: Vec<_> = (1..=8).map(state).collect();
    let mut store = open(path);
    for op in &ops {
        assert_eq!(store.insert(op.clone()), Ok(Inserted::New));
    }
    let live = killed.then(|| std::fs::read(path).expect("lecture"));
    drop(store);
    let bytes = live.unwrap_or_else(|| std::fs::read(path).expect("lecture"));
    (bytes, ops)
}

/// Ouvre `damaged` : le journal complet, ou un refus « abîmé » qui ne touche pas au fichier.
/// Rend vrai pour un refus.
fn refused_or_complete(path: &Path, damaged: &[u8], ops: &[VerifiedOp], what: &str) -> bool {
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
            false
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
            true
        }
    }
}

fn flipped(image: &[u8], at: usize, bit: u8) -> Vec<u8> {
    let mut damaged = image.to_vec();
    damaged[at] ^= bit;
    damaged
}

/// Chaque octet de l'en-tête de `redb`, où se choisit la validation lue.
fn damage_the_header(killed: bool) {
    let scratch = Scratch::new();
    let path = scratch.path();
    let (image, ops) = image(&path, killed);
    let mut refusals = 0_u32;
    for at in 0..320 {
        let bits: &[u8] = if at < 16 {
            &[1, 2, 4, 8, 16, 32, 64, 128]
        } else {
            &[1, 128]
        };
        for bit in bits {
            let what = format!("octet {at} ^ {bit}");
            let damaged = flipped(&image, at, *bit);
            refusals += u32::from(refused_or_complete(&path, &damaged, &ops, &what));
        }
    }
    assert!(refusals > 0);
}

/// Octets écrits des pages, pages entières à zéro et fichier tronqué.
fn damage_the_pages(killed: bool) {
    let scratch = Scratch::new();
    let path = scratch.path();
    let (image, ops) = image(&path, killed);
    let mut refusals = 0_u32;
    let written = (320..image.len()).filter(|at| image[*at] != 0);
    for at in written.step_by(97) {
        let damaged = flipped(&image, at, 1);
        let what = format!("octet {at}");
        refusals += u32::from(refused_or_complete(&path, &damaged, &ops, &what));
    }
    for start in (0..image.len()).step_by(4096) {
        let mut damaged = image.clone();
        let end = image.len().min(start + 4096);
        damaged[start..end].fill(0);
        if damaged != image {
            let what = format!("page {start}");
            refusals += u32::from(refused_or_complete(&path, &damaged, &ops, &what));
        }
    }
    for length in (1..image.len()).step_by(2999).chain([image.len() - 1]) {
        let what = format!("tronqué à {length}");
        refusals += u32::from(refused_or_complete(&path, &image[..length], &ops, &what));
    }
    assert!(refusals > 0);
}

#[test]
fn a_damaged_header_of_a_closed_journal_never_drops_an_operation() {
    damage_the_header(false);
}

#[test]
fn a_damaged_header_of_a_killed_journal_never_drops_an_operation() {
    damage_the_header(true);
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
    let (image, ops) = image(&scratch.path(), true);
    let path = scratch.path();
    std::fs::write(&path, image).expect("écriture");
    let store = open(&path);
    for op in ops {
        assert_eq!(store.get(&op.id()), Ok(Some(op)));
    }
}
