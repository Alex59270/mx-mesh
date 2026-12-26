//! Propagation de `_mx` sur liens stables : octets au repos, délai d'une révocation sur 3 sauts
//! sans perte et avec 30 % de perte, puis S1 et S2.
//!
//! Rejeu : `cargo run --release -p mx-sim --example mesures_propagation_mx`

use mx_core::{Hlc, Millis, UnixMillis};
use mx_engine::{EngineConfig, Ingestion};
use mx_sim::scenario::Scenario;
use mx_sim::{Simulation, SimulationSetup, TraceEntry, START};
use mx_transport_sim::{LinkParams, Permille};

const S1: &str = include_str!("../scenarios/S1-partition-10m-1kbps.toml");
const S2: &str = include_str!("../scenarios/S2-perte-30pct-burst.toml");
const PERIOD: u64 = 30_000;
const LIMIT: u64 = 3_600_000;
const SEEDS: u64 = 200;

fn at(offset: u64) -> UnixMillis {
    UnixMillis(START.0 + offset)
}

fn link(loss: u16) -> LinkParams {
    LinkParams {
        latency: Millis(50),
        loss: Permille::try_from(loss).expect("au plus 1000"),
    }
}

fn quantile(sorted: &[u64], num: usize, den: usize) -> u64 {
    sorted
        .get((sorted.len().saturating_sub(1) * num) / den)
        .copied()
        .unwrap_or(0)
}

/// Octets remis par sens et par période sur un lien au repos, registres égaux.
fn idle_bytes(reconcile: bool) -> [usize; 2] {
    const PERIODS: u64 = 40;
    let mut config = EngineConfig::default();
    config.reconcile = reconcile;
    let mut sim = Simulation::with_config(7, 2, config).expect("simulation");
    if reconcile {
        sim = sim.with_periodic_reconciliation();
    }
    sim.connect(0, 1, link(0)).expect("lien");
    // La fenêtre commence et finit à mi-période : elle porte exactement `PERIODS` envois.
    sim.run_until(at(PERIOD + PERIOD / 2)).expect("amorçage");
    let before = sim.trace().len();
    for period in 2..PERIODS + 2 {
        sim.run_until(at(period * PERIOD)).expect("période");
        if !reconcile {
            sim.tick_all().expect("Tick");
        }
        sim.run_until(at(period * PERIOD + PERIOD / 2))
            .expect("réponses");
    }
    let mut received = [0; 2];
    for entry in &sim.trace()[before..] {
        if let TraceEntry::Delivered { node, len, .. } = entry {
            received[*node] += len;
        }
    }
    received.map(|bytes| bytes / usize::try_from(PERIODS).expect("petit"))
}

/// Délai entre la révocation écrite par le nœud 0 et son insertion au nœud 3 de la chaîne
/// `0–1–2–3` ; `None` si elle n'y arrive pas en une heure.
fn revocation_delay(seed: u64, loss: u16) -> Option<u64> {
    let mut sim = Simulation::from_setup(SimulationSetup::new(seed, 5, 1).with_fail_closed(false))
        .expect("simulation")
        .with_periodic_reconciliation();
    for from in 0..3 {
        sim.connect(from, from + 1, link(loss)).expect("lien");
    }
    // Phase variable par graine face aux périodes des nœuds.
    let written = 4 * PERIOD + seed * 997 % PERIOD;
    sim.run_until(at(written)).expect("amorçage");
    let victim = sim.key(4).expect("clé");
    let before = sim.trace().len();
    sim.revoke(0, &victim, Hlc::from_raw(START.0 << 16))
        .expect("révocation");
    let mut until = written;
    let mut seen = before;
    while until < written + LIMIT {
        until += PERIOD;
        sim.run_until(at(until)).expect("période");
        for entry in &sim.trace()[seen..] {
            if let TraceEntry::Ingested {
                at: when,
                node: 3,
                ingestion: Ingestion::Inserted(_),
                ..
            } = entry
            {
                return Some(when.0 - START.0 - written);
            }
        }
        seen = sim.trace().len();
    }
    None
}

fn scenario(text: &str, seeds: &[u64]) {
    let scenario = Scenario::parse(text).expect("lu");
    let mut times = Vec::new();
    let mut bytes = Vec::new();
    for &seed in seeds {
        let outcome = scenario.run(seed).expect("exécution").outcome;
        if let Some(converged) = outcome.t_converge {
            times.push(converged.0);
        }
        bytes.push(
            outcome
                .nodes
                .iter()
                .map(|node| node.counts.emitted.bytes)
                .sum::<u64>(),
        );
    }
    times.sort_unstable();
    bytes.sort_unstable();
    println!(
        "{} : {}/{} convergés, t_converge p50 {} ms, p99 {} ms, octets p50 {}",
        scenario.name(),
        times.len(),
        seeds.len(),
        quantile(&times, 1, 2),
        quantile(&times, 99, 100),
        quantile(&bytes, 1, 2),
    );
}

fn main() {
    for reconcile in [false, true] {
        println!(
            "repos, réconciliation {reconcile} : {:?} o par sens et par période",
            idle_bytes(reconcile)
        );
    }
    for loss in [0, 300] {
        let mut delays: Vec<u64> = (1..=SEEDS)
            .filter_map(|seed| revocation_delay(seed, loss))
            .collect();
        delays.sort_unstable();
        println!(
            "3 sauts, perte {loss} pour mille : {}/{SEEDS} atteints, p50 {} ms, p99 {} ms, max {} ms",
            delays.len(),
            quantile(&delays, 1, 2),
            quantile(&delays, 99, 100),
            delays.last().copied().unwrap_or(0),
        );
    }
    scenario(S1, Scenario::parse(S1).expect("lu").seeds());
    scenario(S2, &(1..=60).collect::<Vec<u64>>());
}
