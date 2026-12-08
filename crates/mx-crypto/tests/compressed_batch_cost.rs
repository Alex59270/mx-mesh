//! Coût d'ouverture d'un lot compressé : par opération, il ne croît pas avec N.

use std::time::{Duration, Instant};

use mx_core::CompressedBatch;
use mx_crypto::{compress_batch_short, open_compressed_batch, seal_batch};
use mx_ports::Signer;
use reference::{Kind, Steady};

#[expect(
    dead_code,
    reason = "fichier partagé : chaque consommateur en lit une partie"
)]
#[path = "../examples/surcout/reference.rs"]
mod reference;

const SMALL: usize = 64;
const LARGE: usize = 1_024;
const REPEATS: usize = 7;
const GROWTH_ALLOWED: f64 = 2.0;

fn per_operation(kind: Kind, chained: bool, n: usize) -> Duration {
    let signer = reference::signer();
    let author = signer.public_key();
    let ops = if chained {
        reference::chain(kind, 64, n, author)
    } else {
        reference::batch_by(kind, 64, n, author)
    };
    let resolver = Steady::new(author, &ops);
    let batch: CompressedBatch = seal_batch(&ops, &signer)
        .ok()
        .and_then(|sealed| compress_batch_short(&sealed).ok())
        .expect("lot de référence compressible");
    let best = (0..REPEATS)
        .map(|_| {
            let start = Instant::now();
            let opened = open_compressed_batch(&batch, &resolver).expect("lot ouvrable");
            let elapsed = start.elapsed();
            assert_eq!(opened.len(), n);
            elapsed
        })
        .min()
        .expect("au moins une mesure");
    best / u32::try_from(n).expect("N petit")
}

fn assert_flat(kind: Kind, chained: bool) {
    let small = per_operation(kind, chained, SMALL).as_secs_f64();
    let large = per_operation(kind, chained, LARGE).as_secs_f64();
    assert!(
        large <= small * GROWTH_ALLOWED,
        "par opération : {:.2} us à N={SMALL}, {:.2} us à N={LARGE}",
        small * 1e6,
        large * 1e6
    );
}

#[test]
fn the_cost_per_operation_of_an_independent_batch_does_not_grow_with_n() {
    assert_flat(Kind::State2, false);
}

#[test]
fn the_cost_per_operation_of_a_chained_batch_does_not_grow_with_n() {
    assert_flat(Kind::State, true);
}
