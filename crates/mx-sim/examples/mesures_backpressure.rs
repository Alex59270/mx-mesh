//! Mesures pré-T6b : délai Flash sous saturation 9,6 kbit/s (avec/sans crédit), S1, S2 et les 5
//! scénarios de la revue externe.
//!
//! Rejeu : `cargo run --release -p mx-sim --example mesures_backpressure`

use std::num::NonZeroU64;

use mx_core::{EntityName, Millis, Priority, UnixMillis};
use mx_engine::{EngineConfig, DEFAULT_LINK_CREDIT_FRAMES};
use mx_ports::LocalWrite;
use mx_sim::scenario::Scenario;
use mx_sim::{Direction, Simulation, TraceEntry};
use mx_transport_sim::{LinkParams, LinkProfile, Permille};

const S1: &str = include_str!("../scenarios/S1-partition-10m-1kbps.toml");
const S2: &str = include_str!("../scenarios/S2-perte-30pct-burst.toml");
const REVUE_EXTERNE: [(&str, &str); 5] = [
    (
        "1-concurrent-writes",
        include_str!("../scenarios/revue-externe/1-concurrent-writes.toml"),
    ),
    (
        "2-flapping-asymmetric",
        include_str!("../scenarios/revue-externe/2-flapping-asymmetric.toml"),
    ),
    (
        "3-loop-star-5nodes",
        include_str!("../scenarios/revue-externe/3-loop-star-5nodes.toml"),
    ),
    (
        "4-clock-jump-and-sleep",
        include_str!("../scenarios/revue-externe/4-clock-jump-and-sleep.toml"),
    ),
    (
        "5-fast-tick-host",
        include_str!("../scenarios/revue-externe/5-fast-tick-host.toml"),
    ),
];

fn quantile(sorted: &[u64], num: usize, den: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = (sorted.len().saturating_sub(1) * num) / den;
    sorted[idx]
}

fn run_flash_saturation(credit: Option<std::num::NonZeroUsize>, seeds: u64) {
    let mut all_latencies = Vec::new();
    let mut total_drops = 0_u64;
    let mut total_obs_written = 0_u64;
    let mut total_obs_delivered = 0_u64;
    let mut missing_flash = 0_u64;

    for seed in 1..=seeds {
        let mut config = EngineConfig::default();
        config.reconcile = false;
        config.link_credit_frames = credit;
        let mut sim = Simulation::with_config(seed, 2, config).expect("simulation");
        let profile = LinkProfile::default()
            .rate_bps(NonZeroU64::new(9_600).expect("non nul"))
            .queue_bytes(4_096);
        let link_id = sim
            .connect_with_profiles(
                0,
                1,
                LinkParams {
                    latency: Millis(20),
                    loss: Permille::try_from(0).expect("valide"),
                },
                profile.clone(),
                profile,
            )
            .expect("lien");
        sim.run_until_idle().expect("amorçage");

        let base = sim.now().0;
        let obs_entity: EntityName = "/t1/c42/obs/track/pos0".parse().expect("nom");
        let flash_entity: EntityName = "/t1/c42/obs/alert/flsh".parse().expect("nom");

        for k in 0..400_u16 {
            let entity: EntityName = format!("/t1/c42/state/track/r{k:03}").parse().expect("nom");
            let payload = mx_crdt::Mutation::Set(vec![u8::try_from(k & 0xFF).unwrap_or(0); 40])
                .encode()
                .expect("encodable");
            sim.write(
                0,
                LocalWrite {
                    entity,
                    priority: Priority::Routine,
                    payload,
                },
            )
            .expect("Routine");
        }

        let mut flash_sent_at = Vec::new();
        let mut seq = 0_u8;
        for step in 0..300_u64 {
            let target = UnixMillis(base + step * 100);
            sim.run_until(target).expect("avance");
            sim.write(
                0,
                LocalWrite {
                    entity: obs_entity.clone(),
                    priority: Priority::Routine,
                    payload: vec![u8::try_from(step & 0xFF).unwrap_or(0); 32],
                },
            )
            .expect("obs");
            total_obs_written += 1;

            if step > 0 && step % 20 == 0 {
                seq = seq.wrapping_add(1);
                sim.write(
                    0,
                    LocalWrite {
                        entity: flash_entity.clone(),
                        priority: Priority::Flash,
                        payload: vec![seq; 24],
                    },
                )
                .expect("Flash");
                flash_sent_at.push((seq, target.0));
            }
        }
        sim.run_until(UnixMillis(base + 40_000)).expect("fin");

        let counts = sim
            .link_counts(link_id, Direction::Forward)
            .expect("compteurs");
        total_drops += counts.dropped.frames;

        for (seq, sent_at) in &flash_sent_at {
            let found = sim
                .published(1)
                .iter()
                .find(|u| u.entity == flash_entity && u.value.first() == Some(seq))
                .and_then(|u| {
                    sim.trace().iter().find_map(|entry| match entry {
                        TraceEntry::Published {
                            at,
                            node: 1,
                            entity,
                            hlc,
                        } if entity == &flash_entity && *hlc == u.hlc => Some(at.0),
                        _ => None,
                    })
                });
            match found {
                Some(at) => all_latencies.push(at.saturating_sub(*sent_at)),
                None => missing_flash += 1,
            }
        }
        total_obs_delivered += u64::try_from(
            sim.published(1)
                .iter()
                .filter(|u| u.entity == obs_entity)
                .count(),
        )
        .unwrap_or(u64::MAX);
    }

    all_latencies.sort_unstable();
    let p50 = quantile(&all_latencies, 50, 100);
    let p99 = quantile(&all_latencies, 99, 100);
    let max = all_latencies.last().copied().unwrap_or(0);
    let coalesced =
        (total_obs_written.saturating_sub(total_obs_delivered)) * 1000 / total_obs_written.max(1);
    let label = match credit {
        Some(n) => format!("credit=Some({})", n.get()),
        None => "credit=None (sans contre-pression)".to_owned(),
    };
    println!(
        "Flash saturation [{label}] ({seeds} graines): p50={p50} ms, p99={p99} ms, max={max} ms, missing={missing_flash}, drops={total_drops}, obs_coalesced={}.{}% ({total_obs_delivered}/{total_obs_written} livrées)",
        coalesced / 10,
        coalesced % 10
    );
}

fn run_scenario_suite(label: &str, text: &str) {
    let scenario = Scenario::parse(text).expect("parse");
    let mut converged = 0_usize;
    let mut times = Vec::new();
    let mut bytes_list = Vec::new();
    let mut drops = 0_u64;

    for &seed in scenario.seeds() {
        let outcome = scenario.run(seed).expect("run").outcome;
        let ok =
            outcome.t_converge.is_some() && outcome.identical_journals && outcome.identical_states;
        if ok {
            converged += 1;
            if let Some(t) = outcome.t_converge {
                times.push(t.0);
            }
        }
        let bytes: u64 = outcome.nodes.iter().map(|n| n.counts.emitted.bytes).sum();
        bytes_list.push(bytes);
        drops += outcome
            .nodes
            .iter()
            .map(|n| n.counts.dropped.frames)
            .sum::<u64>();
    }
    times.sort_unstable();
    bytes_list.sort_unstable();
    println!(
        "{label}: {converged}/{} convergés, t_converge p50={} ms, p99={} ms, bytes_tx p50={} o, drops={drops}",
        scenario.seeds().len(),
        quantile(&times, 50, 100),
        quantile(&times, 99, 100),
        quantile(&bytes_list, 50, 100),
    );
}

fn main() {
    println!("=== 1. Flash sous saturation 9,6 kbit/s (file 4 096 o, Routine + obs 10 Hz) ===");
    run_flash_saturation(None, 6);
    run_flash_saturation(Some(DEFAULT_LINK_CREDIT_FRAMES), 12);

    println!("\n=== 2. Scénarios S1 et S2 (12 graines) ===");
    run_scenario_suite("S1-partition-10m-1kbps", S1);
    run_scenario_suite("S2-perte-30pct-burst", S2);

    println!("\n=== 3. Scénarios revue-externe (toutes graines) ===");
    for (label, text) in REVUE_EXTERNE {
        run_scenario_suite(label, text);
    }
}
