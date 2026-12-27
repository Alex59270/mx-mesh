//! Profil de classe 0 sur l'hôte (#241) : temps d'admission, de `Tick` et de recalcul de
//! révocation, et balayage de la taille du cache d'états. La mémoire est mesurée par l'outil
//! `tools/mesure-alloc`, hors workspace, qui rejoue le même scénario (`scenario.rs`).
//!
//! `cargo run --release -p mx-sim --example mesures_classe0` (voir `scripts/mesures-classe0.sh`).
//! Variables : `MX_SEEDS` (10), `MX_PART` (`recalc`, `admission`, `cache`, ou tout par défaut).
//! Les grandeurs sont nommées dans `scenario.rs`.

mod scenario;
mod stats;

use std::time::Duration;

use mx_engine::EngineConfig;
use scenario::{Generator, Order, Workload};

use crate::stats::line;

fn micros(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e6
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e3
}

fn work(entities: usize, ops: usize, order: Order, seed: u64) -> Workload {
    Workload {
        entities,
        ops,
        order,
        seed,
    }
}

/// `(T_recalc en ms, actions publiées, Tick d'attente)` pour une graine.
fn recalc_once(config: &EngineConfig, workload: Workload) -> (f64, usize, usize) {
    let mut generator = Generator::new(workload);
    let mut node = scenario::node(*config, &generator);
    scenario::admit_all(&mut node, &mut generator, scenario::bounds_verifs(config));
    let revocation = scenario::revoke_timed(&mut node, generator.revocation());
    let expected = if workload.ops > 1 {
        workload.entities
    } else {
        0
    };
    assert_eq!(
        revocation.published, expected,
        "toutes les entités doivent être recalculées"
    );
    (
        millis(revocation.worst),
        revocation.published,
        revocation.ticks,
    )
}

fn recalc_report(label: &str, config: &EngineConfig, entities: usize, ops: usize, seeds: u64) {
    let seeds = if entities * ops >= 10_000 {
        seeds.min(5)
    } else {
        seeds
    };
    let (mut times, mut waits) = (Vec::new(), Vec::new());
    let mut published = 0;
    for seed in 1..=seeds {
        let (spent, actions, ticks) =
            recalc_once(config, work(entities, ops, Order::RoundRobin, seed));
        times.push(spent);
        waits.push(ticks as f64);
        published = actions;
    }
    let tag = format!("{label} {entities} entités x {ops} ops");
    line(
        &format!("T_recalc {tag} (n={seeds}, {published} actions)"),
        "ms",
        &times,
    );
    if config.max_recalc_per_tick.is_some() {
        line(&format!("N_attente {tag}"), "ticks", &waits);
    }
}

fn recalc(seeds: u64) {
    println!("## T_recalc : durée de l'événement de révocation, hôte\n");
    let class_0 = EngineConfig::class_0();
    for (entities, ops) in [
        (8, 20),
        (64, 1),
        (64, 20),
        (256, 20),
        (1_000, 1),
        (1_000, 20),
    ] {
        recalc_report("base", &scenario::baseline_config(), entities, ops, seeds);
        recalc_report("classe0", &class_0, entities, ops, seeds);
    }
}

/// Admission de `entities x ops` trames dans l'ordre `order` : `(T_adm en µs, T_tick en µs, D_adm)`.
fn admission_once(config: &EngineConfig, workload: Workload) -> (Vec<f64>, Vec<f64>, f64, usize) {
    let mut generator = Generator::new(workload);
    let mut node = scenario::node(*config, &generator);
    let mut frames = Vec::with_capacity(generator.total());
    while let Some(sealed) = generator.next_op() {
        frames.push(sealed.frame);
    }
    let count = frames.len();
    let timings = scenario::admit_timed(&mut node, frames, scenario::bounds_verifs(config));
    let rate = count as f64 / timings.total.as_secs_f64();
    (
        timings.per_frame.into_iter().map(micros).collect(),
        timings.ticks.into_iter().map(micros).collect(),
        rate,
        count,
    )
}

fn admission_report(label: &str, config: &EngineConfig, workload: Workload, seeds: u64) {
    let (mut adm, mut ticks, mut rates) = (Vec::new(), Vec::new(), Vec::new());
    for seed in 1..=seeds {
        let (a, t, rate, _) = admission_once(config, Workload { seed, ..workload });
        adm.extend(a);
        ticks.extend(t);
        rates.push(rate);
    }
    let tag = format!(
        "{label} {} entités x {} ops {:?}",
        workload.entities, workload.ops, workload.order
    );
    line(&format!("T_adm {tag}"), "us", &adm);
    if !ticks.is_empty() {
        line(&format!("T_tick {tag}"), "us", &ticks);
    }
    line(&format!("D_adm {tag}"), "trames/s", &rates);
}

fn admission(seeds: u64) {
    println!("\n## Admission : T_adm, T_tick, D_adm, hôte\n");
    let class_0 = EngineConfig::class_0();
    for order in [Order::RoundRobin, Order::Burst] {
        let workload = work(64, 20, order, 1);
        admission_report("base", &scenario::baseline_config(), workload, seeds);
        admission_report("classe0", &class_0, workload, seeds);
    }
}

/// Capacités du cache d'états balayées ; `None` : non borné.
const CACHE_SIZES: [Option<usize>; 8] = [
    Some(1),
    Some(2),
    Some(4),
    Some(8),
    Some(16),
    Some(32),
    Some(64),
    None,
];

fn cache(seeds: u64) {
    println!("\n## Cache d'états : balayage de la capacité, classe 0, 64 entités x 20 ops\n");
    for size in CACHE_SIZES {
        let config = scenario::class_0_with_cache(size);
        let name = size.map_or_else(|| "illimité".to_owned(), |n| n.to_string());
        for order in [Order::RoundRobin, Order::Burst] {
            let workload = work(64, 20, order, 1);
            admission_report(&format!("cache={name}"), &config, workload, seeds);
        }
        recalc_report(&format!("cache={name}"), &config, 64, 20, seeds);
    }
}

fn main() {
    let seeds: u64 = std::env::var("MX_SEEDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(10);
    let part = std::env::var("MX_PART").unwrap_or_default();
    if part.is_empty() || part == "recalc" {
        recalc(seeds);
    }
    if part.is_empty() || part == "admission" {
        admission(seeds);
    }
    if part.is_empty() || part == "cache" {
        cache(seeds);
    }
    println!(
        "
fin : mesures terminées"
    );
}

#[cfg(test)]
mod tests {
    use mx_engine::EngineConfig;

    use crate::scenario::{self, Order};
    use crate::{admission_once, recalc_once, work};

    #[test]
    fn revocation_republishes_every_entity_that_loses_operations() {
        for config in [EngineConfig::default(), EngineConfig::class_0()] {
            let (_, published, _) = recalc_once(&config, work(8, 3, Order::RoundRobin, 1));
            assert_eq!(published, 8);
        }
    }

    #[test]
    fn a_burst_over_the_class_0_cap_waits_for_ticks_and_loses_nothing() {
        let config = EngineConfig::class_0();
        let (per_frame, ticks, _, count) =
            admission_once(&config, work(4, 8, Order::RoundRobin, 1));
        assert_eq!(count, 32);
        assert_eq!(per_frame.len(), 32);
        assert!(
            ticks.len() >= 10,
            "13 trames en attente par rafale, 3 par Tick"
        );
        assert!(scenario::bounds_verifs(&config));
    }

    #[test]
    fn class_0_loses_no_frame_of_a_large_workload() {
        // 1 280 trames : toute trame perdue dans les rafales ferait manquer une entité au recalcul.
        let (_, published, _) =
            recalc_once(&EngineConfig::class_0(), work(64, 20, Order::RoundRobin, 1));
        assert_eq!(published, 64);
    }

    #[test]
    fn class_0_spreads_the_recalculation_over_one_tick_per_8_entities() {
        let (_, published, ticks) =
            recalc_once(&EngineConfig::class_0(), work(64, 20, Order::RoundRobin, 1));
        assert_eq!((published, ticks), (64, 8));
        let (_, _, ticks) =
            recalc_once(&EngineConfig::default(), work(64, 20, Order::RoundRobin, 1));
        assert_eq!(ticks, 0);
    }

    #[test]
    fn without_a_cap_no_tick_is_needed() {
        let (_, ticks, _, _) = admission_once(
            &scenario::baseline_config(),
            work(4, 8, Order::RoundRobin, 1),
        );
        assert!(ticks.is_empty());
    }
}
