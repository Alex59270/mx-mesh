//! Un écart d'un seul côté de plusieurs milliers d'opérations, et un nœud à nombreux liens
//! (#414) : la réconciliation va à son terme, sur un lien lent à file courte comme sur huit liens.

use std::num::NonZeroU64;

use mx_core::{Millis, Priority, UnixMillis};
use mx_crdt::Mutation;
use mx_ports::{LocalWrite, Store};
use mx_sim::clock::NodeClock;
use mx_sim::{Simulation, SimulationSetup, START};
use mx_transport_sim::{GilbertElliott, LinkParams, LinkProfile, Permille};

const RATE_BPS: u64 = 9_600;
const QUEUE_BYTES: usize = 4_096;
const COUNT: usize = 2_000;
/// Temps de transport de 2 000 opérations d'environ 200 o à 9,6 kbit/s.
const TRANSPORT_S: u64 = 333;

fn params() -> LinkParams {
    LinkParams {
        latency: Millis(50),
        loss: Permille::try_from(0).expect("permille"),
    }
}

fn slow() -> LinkProfile {
    LinkProfile::default()
        .rate_bps(NonZeroU64::new(RATE_BPS).expect("non nul"))
        .queue_bytes(QUEUE_BYTES)
}

fn obs(i: usize) -> LocalWrite {
    LocalWrite {
        entity: format!("/t1/c42/obs/track/e{i}").parse().expect("nom"),
        priority: Priority::Routine,
        payload: vec![7; 16],
    }
}

fn state(i: usize, entities: usize) -> LocalWrite {
    LocalWrite {
        entity: format!("/t1/c42/state/track/r{}", i % entities)
            .parse()
            .expect("nom"),
        priority: Priority::Routine,
        payload: Mutation::Set(vec![7; 16]).encode().expect("encodage"),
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

/// Écrit `COUNT` opérations sur le nœud 1 pendant une coupure, rétablit le lien lent, et rend le
/// temps (en secondes) que le nœud 0 met à les recevoir toutes, `None` au-delà de `limit_s`.
fn catch_up(write: impl Fn(usize) -> LocalWrite, limit_s: u64) -> Option<u64> {
    let setup = SimulationSetup::new(1, 2, 1).with_fail_closed(false);
    let mut sim = Simulation::from_setup(setup)
        .expect("simulation")
        .with_periodic_reconciliation();
    let link = sim
        .connect_with_profiles(0, 1, params(), slow(), slow())
        .expect("lien");
    sim.run_until(UnixMillis(START.0 + 5_000))
        .expect("amorçage");
    sim.disconnect_link(link).expect("coupure");
    for i in 0..COUNT {
        let at = START.0 + 5_000 + u64::try_from(i).expect("petit") * 100;
        sim.run_until(UnixMillis(at)).expect("écritures");
        sim.write(1, write(i)).expect("écriture");
    }
    let start = sim.now().0;
    sim.reconnect_link_with_profiles(link, params(), slow(), slow())
        .expect("rétablissement");
    for second in (10..=limit_s).step_by(10) {
        sim.run_until(UnixMillis(start + second * 1_000))
            .expect("rattrapage");
        if held(&sim, 0) == COUNT {
            return Some(second);
        }
    }
    None
}

#[test]
fn two_thousand_independent_operations_written_on_one_side_arrive_within_three_transports() {
    let seconds = catch_up(obs, 3 * TRANSPORT_S);
    assert!(
        seconds.is_some(),
        "pas toutes reçues en {} s",
        3 * TRANSPORT_S
    );
}

#[test]
fn two_thousand_chained_operations_of_ten_entities_arrive_within_three_transports() {
    let seconds = catch_up(|i| state(i, 10), 3 * TRANSPORT_S);
    assert!(
        seconds.is_some(),
        "pas toutes reçues en {} s",
        3 * TRANSPORT_S
    );
}

#[test]
fn two_thousand_chained_operations_of_one_entity_arrive() {
    let seconds = catch_up(|i| state(i, 1), 2 * 3_600);
    assert!(seconds.is_some(), "pas toutes reçues en 2 h");
}

#[test]
fn a_node_with_eight_links_catches_up_an_operation_lost_on_any_of_them() {
    let spokes = 7;
    let sleep = NodeClock::identity()
        .with_sleep(UnixMillis(START.0 + 10_000), UnixMillis(START.0 + 12_000))
        .expect("veille");
    let setup = SimulationSetup::new(1, 2 + 2 * spokes, 1)
        .with_fail_closed(false)
        .with_node_clock(0, sleep);
    let mut sim = Simulation::from_setup(setup)
        .expect("simulation")
        .with_periodic_reconciliation();
    sim.connect(0, 1, params()).expect("lien");
    for k in 0..spokes {
        sim.connect(0, 2 + k, params()).expect("rayon");
        sim.connect(1, 2 + spokes + k, params()).expect("rayon");
    }
    sim.run_until(UnixMillis(START.0 + 11_000)).expect("veille");
    sim.write(1, obs(1)).expect("écriture");

    sim.run_until(UnixMillis(START.0 + 3_600_000))
        .expect("heure");

    assert_eq!(
        held(&sim, 0),
        1,
        "le nœud central rattrape l'opération perdue"
    );
    assert_eq!(held(&sim, 1), 1);
}

/// Canal de S2 : perte moyenne de 30 % en rafales (6 s de bon état à 10 %, 2 s de mauvais à 90 %).
fn bursty(seed: u64) -> LinkProfile {
    let permille = |value| Permille::try_from(value).expect("permille");
    slow().burst_loss(
        GilbertElliott {
            mean_good: Millis(6_000),
            mean_bad: Millis(2_000),
            loss_good: permille(100),
            loss_bad: permille(900),
        },
        seed,
    )
}

/// Trois nœuds comme S2 (a = nœud 1, relais = nœud 0, c = nœud 2), mêmes canaux ; `a` écrit `COUNT` opérations pendant la
/// coupure de son lien. Rend le temps, en secondes simulées, que le relais et `c` mettent à toutes
/// les détenir, `None` au-delà de `limit_s`.
fn catch_up_through_bursts(
    seed: u64,
    write: impl Fn(usize) -> LocalWrite,
    limit_s: u64,
) -> Option<u64> {
    let setup = SimulationSetup::new(seed, 3, 1).with_fail_closed(false);
    let mut sim = Simulation::from_setup(setup)
        .expect("simulation")
        .with_periodic_reconciliation();
    let channels = |base: u64| (bursty(seed * 10 + base), bursty(seed * 10 + base + 1));
    let (forward, backward) = channels(0);
    let first = sim
        .connect_with_profiles(1, 0, params(), forward, backward)
        .expect("lien a-relais");
    let (forward, backward) = channels(2);
    sim.connect_with_profiles(0, 2, params(), forward, backward)
        .expect("lien relais-c");
    sim.run_until(UnixMillis(START.0 + 5_000))
        .expect("amorçage");
    sim.disconnect_link(first).expect("coupure");
    for i in 0..COUNT {
        let at = START.0 + 5_000 + u64::try_from(i).expect("petit") * 100;
        sim.run_until(UnixMillis(at)).expect("écritures");
        sim.write(1, write(i)).expect("écriture");
    }
    let start = sim.now().0;
    let (forward, backward) = channels(4);
    sim.reconnect_link_with_profiles(first, params(), forward, backward)
        .expect("rétablissement");
    for second in (100..=limit_s).step_by(100) {
        sim.run_until(UnixMillis(start + second * 1_000))
            .expect("rattrapage");
        if held(&sim, 0) == COUNT && held(&sim, 2) == COUNT {
            return Some(second);
        }
    }
    None
}

fn independent_operations_arrive_through_the_bursts(seed: u64) {
    let obs_s = catch_up_through_bursts(seed, obs, 40_000);
    println!("S2 graine {seed} : obs {obs_s:?} s");
    assert!(
        obs_s.is_some(),
        "obs, graine {seed} : pas toutes reçues en 40 000 s"
    );
}

fn chained_operations_arrive_through_the_bursts(seed: u64) {
    let chain_s = catch_up_through_bursts(seed, |i| state(i, 1), 80_000);
    println!("S2 graine {seed} : state d'une entité {chain_s:?} s");
    assert!(
        chain_s.is_some(),
        "state, graine {seed} : pas toutes reçues en 80 000 s"
    );
}

#[test]
fn two_thousand_independent_operations_arrive_through_the_bursts_of_s2_seed_1() {
    independent_operations_arrive_through_the_bursts(1);
}

#[test]
fn two_thousand_independent_operations_arrive_through_the_bursts_of_s2_seed_2() {
    independent_operations_arrive_through_the_bursts(2);
}

#[test]
fn two_thousand_chained_operations_arrive_through_the_bursts_of_s2_seed_1() {
    chained_operations_arrive_through_the_bursts(1);
}

#[test]
fn two_thousand_chained_operations_arrive_through_the_bursts_of_s2_seed_2() {
    chained_operations_arrive_through_the_bursts(2);
}
