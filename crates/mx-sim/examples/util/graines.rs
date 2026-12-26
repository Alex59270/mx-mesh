//! Répartition des graines sur les cœurs.

use std::thread;

/// `run` sur les graines 1 à `seeds`, au plus un fil par cœur disponible ; les résultats dans
/// l'ordre des graines.
pub(crate) fn map<T: Send>(seeds: u64, run: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let threads = thread::available_parallelism().map_or(1, |n| n.get());
    let all: Vec<u64> = (1..=seeds).collect();
    let size = all.len().div_ceil(threads).max(1);
    thread::scope(|scope| {
        let run = &run;
        let handles: Vec<_> = all
            .chunks(size)
            .map(|chunk| scope.spawn(move || chunk.iter().map(|&s| run(s)).collect::<Vec<_>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("graines exécutées"))
            .collect()
    })
}
