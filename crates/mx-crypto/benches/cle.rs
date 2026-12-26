//! Temps du contrôle d'une clé publique seul, et d'une ouverture complète (identifiant, contrôle
//! de la clé, signature) : `cargo bench -p mx-crypto --bench cle`.

use std::hint::black_box;
use std::time::Instant;

use mx_core::{Envelope, Hlc, Operation, Priority};
use mx_crypto::{open, seal, Ed25519Signer, UsableKey};
use mx_ports::Signer;

const KEYS: u8 = 64;
const PASSES: u32 = 200;
const RUNS: usize = 15;

fn envelope(seed: u8) -> Envelope {
    let signer = Ed25519Signer::from_seed([seed; 32]);
    let op = Operation::new(
        "/t1/c42/state/track/7f3a".parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw(1),
        signer.public_key(),
        Priority::Routine,
        vec![0x22; 32],
    )
    .expect("opération valide");
    seal(&op, &signer).expect("scellement")
}

/// Nanosecondes par appel : médiane, minimum et maximum des exécutions.
fn measure(label: &str, mut pass: impl FnMut()) {
    let calls = f64::from(PASSES) * f64::from(KEYS);
    let mut runs: Vec<f64> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..PASSES {
                pass();
            }
            start.elapsed().as_secs_f64() * 1e9 / calls
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    println!(
        "{label} ns médiane={:.0} min={:.0} max={:.0}",
        runs[RUNS / 2],
        runs[0],
        runs[RUNS - 1]
    );
}

fn main() {
    let envelopes: Vec<Envelope> = (0..KEYS).map(envelope).collect();
    let keys: Vec<_> = (0..KEYS)
        .map(|seed| Ed25519Signer::from_seed([seed; 32]).public_key())
        .collect();
    measure("cle", || {
        for key in &keys {
            black_box(UsableKey::try_from(black_box(*key)).expect("clé utilisable"));
        }
    });
    measure("ouverture", || {
        for envelope in &envelopes {
            black_box(open(envelope.clone()).expect("signature valide"));
        }
    });
}
