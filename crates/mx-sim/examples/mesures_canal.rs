//! S2 avec garde `k = 2` à 9,6 kbit/s : liens séparés contre canal radio partagé.
//!
//! `cargo run --release -p mx-sim --example mesures_canal`. Variables : `MX_SEEDS` (30).

#[path = "util/quantiles.rs"]
mod quantiles;

use std::thread;

use mx_sim::scenario::{Outcome, Scenario};
use mx_sim::TraceEntry;

use quantiles::{quantiles, tail};

const SEPARATE: &str = include_str!("../scenarios/S2-garde-k2-9k6-burst.toml");
const SHARED: &str = include_str!("../scenarios/S2-garde-k2-9k6-burst-canal.toml");

struct Row {
    outcome: Outcome,
    /// Couples (nœud, opération) passés à l'état « sécurisé ».
    secured: usize,
}

fn run(scenario: &Scenario, seed: u64) -> Row {
    let run = scenario.run(seed).expect("exécutable");
    let secured = run
        .simulation
        .trace()
        .iter()
        .filter(|entry| matches!(entry, TraceEntry::Secured { .. }))
        .count();
    Row {
        outcome: run.outcome,
        secured,
    }
}

fn line(name: &str, rows: &[Row], value: impl Fn(&Row) -> Option<u64>) {
    let (median, p99) = quantiles(rows.iter().map(value).collect());
    let converged = rows.iter().filter(|row| row.outcome.converged()).count();
    println!(
        "{name} mediane={median} p99={p99} {}",
        tail(rows.len(), converged)
    );
}

fn total(row: &Row, of: impl Fn(&mx_sim::WireCounts) -> u64) -> Option<u64> {
    Some(row.outcome.nodes.iter().map(|node| of(&node.counts)).sum())
}

fn main() {
    let seeds: u64 = std::env::var("MX_SEEDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(30);
    for text in [SEPARATE, SHARED] {
        let scenario = Scenario::parse(text).expect("valide");
        let rows: Vec<Row> = thread::scope(|scope| {
            let scenario = &scenario;
            let handles: Vec<_> = (1..=seeds)
                .map(|seed| scope.spawn(move || run(scenario, seed)))
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("graine exécutée"))
                .collect()
        });
        println!("## {}", scenario.name());
        line("t_converge_ms", &rows, |row| {
            row.outcome.t_converge.map(|at| at.0)
        });
        line("octets_emis", &rows, |row| total(row, |c| c.emitted.bytes));
        line("trames_emises", &rows, |row| {
            total(row, |c| c.emitted.frames)
        });
        line("trames_refusees", &rows, |row| {
            total(row, |c| c.dropped.frames)
        });
        line("securisations", &rows, |row| {
            u64::try_from(row.secured).ok()
        });
    }
    println!("fin : mesures_canal");
}
