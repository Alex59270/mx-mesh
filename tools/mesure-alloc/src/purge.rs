//! Temps et pic de tas de la reconstruction d'une OR-map à valeurs ensemblistes : 2 000
//! opérations en chaîne, dont 50 retraits de clé, les autres ajoutant chacune un élément neuf.
//!
//! `cargo run --release --manifest-path tools/mesure-alloc/Cargo.toml -- purge`. Variable :
//! `MX_REPS` (31), reconstructions chronométrées par disposition.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::hint::black_box;
use std::time::Instant;

use mx_core::{EntityName, Hlc, OpId, PublicKey};
use mx_crdt::{Causality, EntityState, Entry, Mutation};

use crate::{live, peak, reset_peak};

const OPS: usize = 2_000;
const KEYS: usize = 50;

struct Dag(BTreeMap<OpId, Vec<OpId>>);

impl Causality for Dag {
    type Error = Infallible;

    fn parents(&self, id: &OpId) -> Result<Option<Vec<OpId>>, Infallible> {
        Ok(self.0.get(id).cloned())
    }
}

/// Identifiants dispersés, comme des condensats.
fn op_id(index: u64) -> OpId {
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(
        &(index + 1)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .to_be_bytes(),
    );
    OpId(bytes)
}

fn key(index: usize) -> Vec<u8> {
    format!("key-{index:02}").into_bytes()
}

fn add(at: usize, key_index: usize) -> Mutation {
    Mutation::AddTo {
        key: key(key_index),
        element: format!("{at:06}").into_bytes(),
    }
}

fn remove(key_index: usize) -> Mutation {
    Mutation::RemoveKey {
        key: key(key_index),
    }
}

/// Les retraits après tous les ajouts : chacun descend de toutes les autres écritures.
fn removals_last(at: usize) -> Mutation {
    match at.checked_sub(OPS - KEYS) {
        Some(key_index) => remove(key_index),
        None => add(at, at % KEYS),
    }
}

/// Une clé après l'autre : ses ajouts, puis son retrait.
fn removals_spread(at: usize) -> Mutation {
    let per_key = OPS / KEYS;
    if at % per_key == per_key - 1 {
        remove(at / per_key)
    } else {
        add(at, at / per_key)
    }
}

fn run(label: &str, mutation: fn(usize) -> Mutation, reps: usize) {
    let entity: EntityName = "/t1/c42/state/mapset-bench/1".parse().expect("nom");
    let ids: Vec<OpId> = (0..OPS).map(|at| op_id(at as u64)).collect();
    let parents: Vec<Vec<OpId>> = (0..OPS)
        .map(|at| ids[..at].last().into_iter().copied().collect())
        .collect();
    let payloads: Vec<Vec<u8>> = (0..OPS)
        .map(|at| mutation(at).encode().expect("mutation"))
        .collect();
    let dag = Dag(ids.iter().copied().zip(parents.iter().cloned()).collect());
    let rebuild = || {
        let entries = (0..OPS).map(|at| Entry {
            id: ids[at],
            parents: &parents[at],
            hlc: Hlc::from_raw(at as u64),
            author: PublicKey([1; 32]),
            payload: &payloads[at],
        });
        EntityState::rebuild(&entity, entries, &dag).expect("reconstruction")
    };

    let base = live();
    reset_peak();
    let state = rebuild();
    let heap_peak = peak() - base;
    let retained = live() - base;
    let published = state.snapshot().expect("valeur").value;
    assert_eq!(published, [0x80], "toutes les clés sont retirées");
    let counted = state.retained_bytes();
    drop(state);

    let mut micros: Vec<u128> = (0..reps)
        .map(|_| {
            let start = Instant::now();
            black_box(rebuild());
            start.elapsed().as_micros()
        })
        .collect();
    micros.sort_unstable();
    println!(
        "{label} : pic de tas {heap_peak} o, tas retenu {retained} o, retained_bytes {counted} o, \
         temps médian {} µs [{} ; {}] ({reps} reconstructions)",
        micros[reps / 2],
        micros[0],
        micros[reps - 1],
    );
}

pub(crate) fn report() {
    let reps = std::env::var("MX_REPS")
        .ok()
        .and_then(|text| text.parse().ok())
        .filter(|&reps| reps > 0)
        .unwrap_or(31);
    run("retraits en fin", removals_last, reps);
    run("retraits répartis", removals_spread, reps);
}
