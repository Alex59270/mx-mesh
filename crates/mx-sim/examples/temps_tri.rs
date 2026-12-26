//! Temps sur PC du tri de `core` et de `mx_core::sort`, sur des listes d'`OpId` mêlées, puis déjà
//! triées. Chaque case est la médiane de 9 passes, en nanosecondes par élément.
//!
//! `cargo run --release -p mx-sim --example temps_tri`

use std::hint::black_box;
use std::time::Instant;

use mx_core::{splitmix64, OpId};

const PASSES: usize = 9;
/// Éléments triés par passe, toutes longueurs confondues : assez pour dépasser l'horloge.
const PER_PASS: usize = 1_000_000;

fn ids(len: usize) -> Vec<OpId> {
    (0..len)
        .map(|at| {
            let mut bytes = [0; 32];
            let word = splitmix64(u64::try_from(at).expect("tient dans u64"));
            bytes[..8].copy_from_slice(&word.to_be_bytes());
            OpId(bytes)
        })
        .collect()
}

fn median(items: &[OpId], sort: fn(&mut [OpId])) -> f64 {
    let lists = PER_PASS / items.len();
    let mut passes: Vec<f64> = (0..PASSES)
        .map(|_| {
            let mut copies = vec![items.to_vec(); lists];
            let started = Instant::now();
            for copy in &mut copies {
                sort(black_box(copy));
            }
            let spent = started.elapsed().as_secs_f64();
            black_box(&copies);
            spent * 1e9 / (lists * items.len()) as f64
        })
        .collect();
    passes.sort_by(f64::total_cmp);
    passes[PASSES / 2]
}

fn main() {
    println!("longueur entrée core_sort core_sort_unstable mx_core_sort (ns par élément)");
    for len in [10, 1_000, 100_000] {
        let mixed = ids(len);
        let mut ordered = mixed.clone();
        ordered.sort_unstable();
        for (name, items) in [("mêlée", &mixed), ("triée", &ordered)] {
            println!(
                "{len} {name} {:.1} {:.1} {:.1}",
                median(items, |list| list.sort()),
                median(items, |list| list.sort_unstable()),
                median(items, mx_core::sort::sort),
            );
        }
    }
}
