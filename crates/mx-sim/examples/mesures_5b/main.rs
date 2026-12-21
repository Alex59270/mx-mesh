#![forbid(unsafe_code)]
//! Mesures de clôture de la tranche 5b : tailles filaires en forme 3 des opérations `_mx` et de
//! la preuve d'équivoque, latence du registre, recalcul de classe 0 après retrait ACL et après
//! révocation d'un administrateur au seuil `k_admin = 2`, synthèse du scénario de gouvernance
//! sur 30 graines.
//!
//! `cargo run --release -p mx-sim --example mesures_5b` (voir `scripts/mesures-5b.sh`).
//! Variables : `MX_SEEDS` (10) pour la latence du registre et le recalcul, `MX_PART` (`tailles`,
//! `temps`, `gouvernance`, ou tout par défaut).

mod governance_summary;
mod registry_bench;
mod scenario;
mod stats;
mod wire;

use std::time::Duration;

use mx_engine::EngineConfig;
use scenario::{Case, Workload};

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e3
}

fn ticks_f64(ticks: usize) -> f64 {
    f64::from(u32::try_from(ticks).unwrap_or(u32::MAX))
}

/// `(T_recalc en ms, actions publiées, Tick d'attente)` pour une graine.
fn recalc_once(config: &EngineConfig, workload: Workload) -> (f64, usize, usize) {
    let mut generator = scenario::Generator::new(workload);
    let mut node = scenario::node(*config, &generator);
    scenario::admit_all(&mut node, &mut generator, scenario::verifs_per_tick(config));
    let frames = generator.trigger_frames();
    let revocation = scenario::revoke_timed(&mut node, frames);
    assert_eq!(
        revocation.published,
        scenario::expected(workload),
        "toutes les entités doivent être recalculées"
    );
    (
        millis(revocation.worst),
        revocation.published,
        revocation.ticks,
    )
}

fn recalc_report(config: &EngineConfig, workload: Workload, seeds: u64) {
    let seeds = if workload.entities * workload.ops >= 10_000 {
        seeds.min(5)
    } else {
        seeds
    };
    let (mut times, mut waits) = (Vec::new(), Vec::new());
    let mut published = 0;
    for seed in 1..=seeds {
        let (spent, actions, ticks) = recalc_once(config, Workload { seed, ..workload });
        times.push(spent);
        waits.push(ticks_f64(ticks));
        published = actions;
    }
    let tag = format!(
        "{} {} entités x {} ops",
        workload.case.label(),
        workload.entities,
        workload.ops
    );
    stats::line(
        &format!("T_recalc {tag} (n={seeds}, {published} actions)"),
        "ms",
        &times,
    );
    stats::line(&format!("N_attente {tag}"), "ticks", &waits);
}

fn recalc(seeds: u64) {
    println!(
        "## Recalcul de classe 0 après retrait ACL ou révocation d'administrateur au seuil \
         k_admin=2, hôte\n"
    );
    let config = EngineConfig::class_0();
    for (entities, ops) in [(64, 20), (256, 20), (1_000, 20)] {
        for case in [Case::AclRetraction, Case::AdminThreshold] {
            recalc_report(
                &config,
                Workload {
                    case,
                    entities,
                    ops,
                    seed: 1,
                },
                seeds,
            );
        }
    }
}

fn main() {
    let seeds: u64 = std::env::var("MX_SEEDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(10);
    let part = std::env::var("MX_PART").unwrap_or_default();
    if part.is_empty() || part == "tailles" {
        wire::run();
    }
    if part.is_empty() || part == "temps" {
        registry_bench::run(seeds);
        recalc(seeds);
    }
    if part.is_empty() || part == "gouvernance" {
        governance_summary::run();
    }
    println!("\nfin : mesures_5b");
}
