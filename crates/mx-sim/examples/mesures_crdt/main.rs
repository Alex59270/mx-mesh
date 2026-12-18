//! Mesures CRDT de la tranche 4 (#240) : taille d'un delta et courbe de croissance.
//!
//! `cargo run --release -p mx-sim --example mesures_crdt` (voir `scripts/mesures-crdt.sh`).
//! Variables : `MX_SEEDS` (30), `MX_PART` (`delta`, `croissance`, ou les deux par défaut).

mod delta;
mod growth;
mod stats;

fn main() -> Result<(), String> {
    let seeds: u64 = std::env::var("MX_SEEDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(30);
    let part = std::env::var("MX_PART").unwrap_or_default();
    if part != "croissance" {
        delta::report(seeds);
    }
    if part != "delta" {
        growth::report(growth::Workload::Churn, seeds)?;
        growth::report(growth::Workload::Growing, seeds)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::growth::{run, Workload, OPS, STEP};

    #[test]
    fn one_seed_replays_to_complete_delivery_on_both_workloads() {
        for workload in [Workload::Churn, Workload::Growing] {
            let points = run(workload, 1).expect("la graine converge");
            assert_eq!(points.len(), OPS / STEP);
        }
    }
}
