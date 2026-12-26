//! Relais `Flash` à la réception, réglage éteint puis actif : délai d'un `Flash` à chaque saut et
//! octets émis, sur une chaîne et sur un maillage cyclique, sans perte et avec 10 % de perte.
//!
//! Rejeu : `cargo run --release -p mx-sim --example mesures_relais_flash`

use mx_core::{Millis, Priority, UnixMillis};
use mx_engine::Ingestion;
use mx_ports::LocalWrite;
use mx_sim::{Simulation, SimulationSetup, TraceEntry, START};
use mx_transport_sim::{LinkParams, Permille};

const PERIOD: u64 = 30_000;
// Fenêtre de comptage, la même réglage éteint ou actif : cinq périodes de réconciliation.
const WINDOW: u64 = 5 * PERIOD;
const LIMIT: u64 = 3_600_000;
const SEEDS: u64 = 200;
// Le nœud 0 est l'administrateur, sans lien ; les nœuds reliés commencent à 1, qui écrit.
const WRITER: usize = 1;

/// Liens et distance en sauts de chaque nœud à `WRITER`.
struct Topology {
    name: &'static str,
    links: Vec<(usize, usize)>,
    hops: Vec<(usize, usize)>,
}

/// Cinq nœuds en ligne.
fn chain() -> Topology {
    Topology {
        name: "chaîne de 5",
        links: (1..5).map(|node| (node, node + 1)).collect(),
        hops: (2..=5).map(|node| (node, node - 1)).collect(),
    }
}

/// Grille 3 × 3 écrite depuis un coin : quatre cycles.
fn grid() -> Topology {
    let id = |row: usize, column: usize| WRITER + 3 * row + column;
    let mut links = Vec::new();
    let mut hops = Vec::new();
    for row in 0..3 {
        for column in 0..3 {
            if column < 2 {
                links.push((id(row, column), id(row, column + 1)));
            }
            if row < 2 {
                links.push((id(row, column), id(row + 1, column)));
            }
            if row + column > 0 {
                hops.push((id(row, column), row + column));
            }
        }
    }
    Topology {
        name: "grille 3×3",
        links,
        hops,
    }
}

struct Run {
    /// Saut et délai de chaque nœud atteint.
    delays: Vec<(usize, u64)>,
    frames: u64,
    bytes: u64,
}

fn run(topology: &Topology, seed: u64, loss: u16, relay: bool) -> Run {
    let nodes = topology.hops.len() + 2;
    let mut sim =
        Simulation::from_setup(SimulationSetup::new(seed, nodes, 1).with_fail_closed(false))
            .expect("simulation")
            .with_periodic_reconciliation();
    for &(from, to) in &topology.links {
        let params = LinkParams {
            latency: Millis(50),
            loss: Permille::try_from(loss).expect("au plus 1000"),
        };
        let link = sim.connect(from, to, params).expect("lien");
        sim.set_flash_relay(link, relay).expect("lien connu");
    }
    // Phase variable par graine face aux périodes des nœuds.
    let written = 4 * PERIOD + seed * 997 % PERIOD;
    let at = |offset: u64| UnixMillis(START.0 + offset);
    sim.run_until(at(written)).expect("amorçage");
    let before = sim.trace().len();
    let write = LocalWrite {
        entity: "/t1/c42/state/alert/1".parse().expect("nom conforme"),
        priority: Priority::Flash,
        payload: mx_crdt::Mutation::Set(vec![7; 32])
            .encode()
            .expect("encodable"),
    };
    sim.write(WRITER, write).expect("écriture");
    sim.run_until(at(written + WINDOW)).expect("fenêtre");
    let (mut frames, mut bytes) = (0, 0);
    for entry in &sim.trace()[before..] {
        if let TraceEntry::Sent { len, .. } = entry {
            frames += 1;
            bytes += *len as u64;
        }
    }
    let mut until = written + WINDOW;
    loop {
        let delays: Vec<(usize, u64)> = topology
            .hops
            .iter()
            .filter_map(|&(node, hop)| {
                sim.trace()[before..].iter().find_map(|entry| match entry {
                    TraceEntry::Ingested {
                        at,
                        node: held,
                        ingestion: Ingestion::Inserted(_),
                    } if *held == node => Some((hop, at.0 - START.0 - written)),
                    _ => None,
                })
            })
            .collect();
        if delays.len() == topology.hops.len() || until >= written + LIMIT {
            return Run {
                delays,
                frames,
                bytes,
            };
        }
        until += PERIOD;
        sim.run_until(at(until)).expect("période");
    }
}

/// Valeur de rang `⌊(n − 1) × num / den⌋`.
fn quantile(mut values: Vec<u64>, num: usize, den: usize) -> u64 {
    values.sort_unstable();
    values
        .get((values.len().saturating_sub(1) * num) / den)
        .copied()
        .unwrap_or(0)
}

fn report(topology: &Topology, loss: u16, relay: bool) {
    let runs: Vec<Run> = (1..=SEEDS)
        .map(|seed| run(topology, seed, loss, relay))
        .collect();
    println!(
        "{}, perte {loss} pour mille, relais {} : {SEEDS} graines",
        topology.name,
        if relay { "actif" } else { "éteint" },
    );
    let farthest = topology.hops.iter().map(|&(_, hop)| hop).max().unwrap_or(0);
    for hop in 1..=farthest {
        let expected = topology.hops.iter().filter(|&&(_, at)| at == hop).count();
        let delays: Vec<u64> = runs
            .iter()
            .flat_map(|run| &run.delays)
            .filter(|&&(at, _)| at == hop)
            .map(|&(_, delay)| delay)
            .collect();
        println!(
            "  saut {hop} : {}/{} atteints, délai p50 {} ms, p99 {} ms",
            delays.len(),
            expected * runs.len(),
            quantile(delays.clone(), 1, 2),
            quantile(delays, 99, 100),
        );
    }
    let frames: Vec<u64> = runs.iter().map(|run| run.frames).collect();
    let bytes: Vec<u64> = runs.iter().map(|run| run.bytes).collect();
    println!(
        "  émis en {} s : trames p50 {}, p99 {} ; octets p50 {}, p99 {}",
        WINDOW / 1000,
        quantile(frames.clone(), 1, 2),
        quantile(frames, 99, 100),
        quantile(bytes.clone(), 1, 2),
        quantile(bytes, 99, 100),
    );
}

fn main() {
    for topology in [chain(), grid()] {
        for loss in [0, 100] {
            for relay in [false, true] {
                report(&topology, loss, relay);
            }
        }
    }
}
