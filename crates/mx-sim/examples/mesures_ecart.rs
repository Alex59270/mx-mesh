//! Temps simulé qu'un écart de 2 000 opérations, écrit par `a` pendant la coupure de son lien, met
//! à arriver au relais puis à `c`, une fois le lien rétabli. Mêmes canaux que les scénarios S1 et
//! S2, et un lien IP rapide, à trames de 200 o puis de 1 200 o. Une ligne par graine, puis médiane
//! et p99 (avec moins de 100 graines, le maximum) par profil et par forme d'écart.
//!
//! `cargo run --release -p mx-sim --example mesures_ecart [profil …]`

use std::num::NonZeroU64;

use mx_core::{Millis, Priority, UnixMillis};
use mx_crdt::Mutation;
use mx_engine::{EngineConfig, FrameBudget};
use mx_ports::{LocalWrite, Store};
use mx_sim::{Simulation, SimulationSetup, START};
use mx_transport_sim::{GilbertElliott, LinkParams, LinkProfile, Permille};

const COUNT: usize = 2_000;
const LIMIT_S: u64 = 6 * 3_600;

#[derive(Clone, Copy)]
struct Profile {
    name: &'static str,
    rate_bps: u64,
    queue_bytes: usize,
    latency_ms: u64,
    frame: usize,
    bursts: bool,
    seeds: u64,
}

const PROFILES: [Profile; 4] = [
    Profile {
        name: "S1",
        rate_bps: 1_000,
        queue_bytes: 2_048,
        latency_ms: 50,
        frame: 200,
        bursts: false,
        seeds: 5,
    },
    Profile {
        name: "S2",
        rate_bps: 9_600,
        queue_bytes: 4_096,
        latency_ms: 50,
        frame: 200,
        bursts: true,
        seeds: 12,
    },
    Profile {
        name: "IP-200",
        rate_bps: 10_000_000,
        queue_bytes: 1_048_576,
        latency_ms: 5,
        frame: 200,
        bursts: false,
        seeds: 5,
    },
    Profile {
        name: "IP-1200",
        rate_bps: 10_000_000,
        queue_bytes: 1_048_576,
        latency_ms: 5,
        frame: 1_200,
        bursts: false,
        seeds: 5,
    },
];

fn permille(value: u16) -> Permille {
    Permille::try_from(value).expect("permille")
}

fn channel(profile: Profile, seed: u64) -> LinkProfile {
    let link = LinkProfile::default()
        .rate_bps(NonZeroU64::new(profile.rate_bps).expect("non nul"))
        .queue_bytes(profile.queue_bytes);
    if !profile.bursts {
        return link;
    }
    link.burst_loss(
        GilbertElliott {
            mean_good: Millis(6_000),
            mean_bad: Millis(2_000),
            loss_good: permille(100),
            loss_bad: permille(900),
        },
        seed,
    )
}

fn write(index: usize, entities: Option<usize>) -> LocalWrite {
    let (entity, payload) = match entities {
        None => (format!("/t1/c42/obs/track/e{index}"), vec![7; 16]),
        Some(count) => (
            format!("/t1/c42/state/track/r{}", index % count),
            Mutation::Set(vec![7; 16]).encode().expect("encodage"),
        ),
    };
    LocalWrite {
        entity: entity.parse().expect("nom"),
        priority: Priority::Routine,
        payload,
    }
}

fn held(sim: &Simulation, node: usize) -> usize {
    sim.engine(node)
        .expect("nœud")
        .store()
        .sync_keys(None, usize::MAX)
        .expect("lecture")
        .len()
}

fn catch_up(profile: Profile, seed: u64, entities: Option<usize>) -> Option<u64> {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(profile.frame);
    let setup = SimulationSetup::new(seed, 3, 1)
        .with_fail_closed(false)
        .with_engine_config(config);
    let mut sim = Simulation::from_setup(setup)
        .expect("simulation")
        .with_periodic_reconciliation();
    let params = LinkParams {
        latency: Millis(profile.latency_ms),
        loss: permille(0),
    };
    let channels = |base: u64| {
        (
            channel(profile, seed * 10 + base),
            channel(profile, seed * 10 + base + 1),
        )
    };
    let (forward, backward) = channels(0);
    let first = sim
        .connect_with_profiles(1, 0, params, forward, backward)
        .expect("lien a-relais");
    let (forward, backward) = channels(2);
    sim.connect_with_profiles(0, 2, params, forward, backward)
        .expect("lien relais-c");
    sim.run_until(UnixMillis(START.0 + 5_000))
        .expect("amorçage");
    sim.disconnect_link(first).expect("coupure");
    for index in 0..COUNT {
        let at = START.0 + 5_000 + index as u64 * 100;
        sim.run_until(UnixMillis(at)).expect("écritures");
        sim.write(1, write(index, entities)).expect("écriture");
    }
    let start = sim.now().0;
    let (forward, backward) = channels(4);
    sim.reconnect_link_with_profiles(first, params, forward, backward)
        .expect("rétablissement");
    for second in 1..=LIMIT_S {
        sim.run_until(UnixMillis(start + second * 1_000))
            .expect("rattrapage");
        if held(&sim, 0) == COUNT && held(&sim, 2) == COUNT {
            return Some(second);
        }
    }
    None
}

fn main() {
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    for profile in PROFILES {
        if !wanted.is_empty() && !wanted.iter().any(|name| name == profile.name) {
            continue;
        }
        for (form, entities) in [("obs", None), ("state-10", Some(10))] {
            let mut times = Vec::new();
            for seed in 1..=profile.seeds {
                let time = catch_up(profile, seed, entities).unwrap_or(u64::MAX);
                println!("{} {form} graine {seed} : {time} s", profile.name);
                times.push(time);
            }
            times.sort_unstable();
            println!(
                "{} {form} : médiane {} s, p99 {} s",
                profile.name,
                times[times.len() / 2],
                times[times.len() - 1]
            );
        }
    }
}
