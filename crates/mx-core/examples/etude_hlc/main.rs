//! Étude des faux rejets HLC sous partition longue : rejouable, sans argument.
//!
//! `cargo run --release -p mx-core --example etude_hlc`

mod model;
mod rng;
mod stats;

use mx_core::DEFAULT_MAX_DRIFT_MS;
use stats::summarize;

const SEEDS: u64 = 1_000;
const NODES: usize = 16;
const ROUNDS: usize = 3;
const DRIFTS_PPM: [u32; 3] = [5, 20, 50];
const MAX_DAYS: u32 = 10;

fn count(value: usize) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

fn pct(value: f64) -> String {
    format!("{:.2}", value * 100.0)
}

fn honest_table(drift_ppm: u32) {
    let pairs = count(NODES * (NODES - 1));
    println!("\n### Faux rejets, dérive ±{drift_ppm} ppm\n");
    println!("| jours | paires rejetées % méd | p99 | moy | émetteurs rejetés % méd | p99 |");
    println!("|---|---|---|---|---|---|");
    for days in 1..=MAX_DAYS {
        let runs: Vec<_> = (0..SEEDS)
            .map(|seed| model::partition(NODES, drift_ppm, days, DEFAULT_MAX_DRIFT_MS, seed))
            .collect();
        let rate: Vec<f64> = runs
            .iter()
            .map(|r| count(r.rejected_pairs) / pairs)
            .collect();
        let senders: Vec<f64> = runs
            .iter()
            .map(|r| count(r.senders_rejected) / count(NODES))
            .collect();
        let (rate, senders) = (summarize(&rate), summarize(&senders));
        println!(
            "| {days} | {} | {} | {} | {} | {} |",
            pct(rate.median),
            pct(rate.p99),
            pct(rate.mean),
            pct(senders.median),
            pct(senders.p99)
        );
    }
}

fn contagion_table(drift_ppm: u32) {
    println!("\n### Contagion d'un pair en avance, dérive ±{drift_ppm} ppm\n");
    println!(
        "| jours | avance max sans (ms) méd | p99 | avance max avec (ms) méd | p99 | nœuds touchés /{} méd | p99 | rejets sans % moy | rejets avec % moy | p99 |",
        NODES - 1
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for days in 0..=MAX_DAYS {
        let runs: Vec<_> = (0..SEEDS)
            .map(|seed| {
                model::contagion(NODES, drift_ppm, days, DEFAULT_MAX_DRIFT_MS, ROUNDS, seed)
            })
            .collect();
        let lead = |pick: fn(&model::Contagion) -> u64| {
            let values: Vec<f64> = runs
                .iter()
                .map(|c| f64::from(u32::try_from(pick(c)).unwrap_or(u32::MAX)))
                .collect();
            summarize(&values)
        };
        let rate = |pick: fn(&model::Contagion) -> &model::Run| {
            let values: Vec<f64> = runs
                .iter()
                .map(|c| count(pick(c).rejected_pairs) / count(pick(c).pairs))
                .collect();
            summarize(&values)
        };
        let touched: Vec<f64> = runs.iter().map(|c| count(c.touched)).collect();
        let (without, with) = (
            lead(|c| c.control.max_lead_ms),
            lead(|c| c.pushed.max_lead_ms),
        );
        let touched = summarize(&touched);
        let (rate_without, rate_with) = (rate(|c| &c.control), rate(|c| &c.pushed));
        println!(
            "| {days} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            without.median,
            without.p99,
            with.median,
            with.p99,
            touched.median,
            touched.p99,
            pct(rate_without.mean),
            pct(rate_with.mean),
            pct(rate_with.p99)
        );
    }
}

fn main() {
    println!("# Étude HLC des faux rejets (L-4)");
    println!(
        "\nGraines 0..{SEEDS} ; {NODES} nœuds ; plafond {DEFAULT_MAX_DRIFT_MS} ms ; {ROUNDS} rondes de contagion."
    );
    for drift_ppm in DRIFTS_PPM {
        honest_table(drift_ppm);
    }
    for drift_ppm in DRIFTS_PPM {
        contagion_table(drift_ppm);
    }
}
