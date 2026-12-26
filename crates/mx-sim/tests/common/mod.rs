use std::num::NonZeroUsize;
use std::panic::resume_unwind;
use std::thread;

/// Applique `run` à chaque graine, réparties sur les cœurs. Résultats dans l'ordre des graines ;
/// la panique d'une graine fait échouer le test.
pub(crate) fn each_seed<T: Send>(seeds: &[u64], run: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let workers = thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let share = seeds.len().div_ceil(workers).max(1);
    let run = &run;
    thread::scope(|scope| {
        let parts: Vec<_> = seeds
            .chunks(share)
            .map(|part| scope.spawn(move || part.iter().map(|&seed| run(seed)).collect::<Vec<T>>()))
            .collect();
        parts
            .into_iter()
            .flat_map(|part| part.join().unwrap_or_else(|panic| resume_unwind(panic)))
            .collect()
    })
}
