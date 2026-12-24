//! Liens identifiés d'une paire, profils par sens, issues d'envoi et défauts d'horloge tracés.

use mx_core::{EntityName, Millis, Priority, UnixMillis};
use mx_engine::{ClockFault, EngineConfig};
use mx_ports::LocalWrite;
use mx_sim::clock::NodeClock;
use mx_sim::{SimError, Simulation, SimulationSetup, TraceEntry, START};
use mx_transport_sim::{GilbertElliott, LinkParams, LinkProfile, Permille, Window};

fn link() -> LinkParams {
    LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(0).expect("au plus 1000"),
    }
}

fn obs(payload: u8) -> LocalWrite {
    LocalWrite {
        entity: format!("/t1/c42/obs/track/7f{payload:02x}")
            .parse::<EntityName>()
            .expect("nom"),
        priority: Priority::Routine,
        payload: vec![payload; 32],
    }
}

fn no_reconcile() -> EngineConfig {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    config
}

fn sim(nodes: usize) -> Simulation {
    Simulation::with_config(1, nodes, no_reconcile()).expect("simulation")
}

fn links_used_by(sim: &Simulation, node: usize, since: usize) -> Vec<u32> {
    let mut used: Vec<u32> = sim.trace()[since..]
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Sent { node: at, link, .. } if *at == node => Some(link.0),
            _ => None,
        })
        .collect();
    used.sort_unstable();
    used.dedup();
    used
}

#[test]
fn cutting_one_link_of_a_pair_leaves_the_others_active() {
    let mut sim = sim(2);
    let first = sim.connect(0, 1, link()).expect("lien");
    let second = sim.connect(0, 1, link()).expect("lien");
    let third = sim.connect(0, 1, link()).expect("lien");
    assert_ne!(first, second);
    sim.disconnect_link(second).expect("coupure");
    sim.run_until_idle().expect("empreintes");
    let mark = sim.trace().len();
    sim.write(0, obs(1)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    let wanted: Vec<u32> = [first, third]
        .iter()
        .map(|id| sim.link_of(*id, 0).expect("lien du nœud 0").0)
        .collect();
    assert_eq!(links_used_by(&sim, 0, mark), wanted);
    assert_eq!(sim.published(1).len(), 1);
}

#[test]
fn a_cut_link_comes_back_alone_and_cutting_it_twice_is_an_error() {
    let mut sim = sim(2);
    let first = sim.connect(0, 1, link()).expect("lien");
    let second = sim.connect(0, 1, link()).expect("lien");
    sim.disconnect_link(first).expect("coupure");
    sim.disconnect_link(second).expect("coupure");
    assert!(matches!(
        sim.disconnect_link(first),
        Err(SimError::NoSuchLink { .. })
    ));
    sim.reconnect_link(second, link()).expect("rétablissement");
    let mark = sim.trace().len();
    sim.write(0, obs(1)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    let wanted = vec![sim.link_of(second, 0).expect("lien").0];
    assert_eq!(links_used_by(&sim, 0, mark), wanted);
}

#[test]
fn the_pair_api_cuts_and_restores_the_first_matching_link() {
    let mut sim = sim(2);
    let first = sim.connect(0, 1, link()).expect("lien");
    let second = sim.connect(1, 0, link()).expect("lien");
    sim.disconnect(0, 1).expect("coupure");
    let mark = sim.trace().len();
    sim.write(0, obs(1)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    assert_eq!(
        links_used_by(&sim, 0, mark),
        vec![sim.link_of(second, 0).expect("lien").0]
    );
    sim.reconnect(0, 1, link()).expect("rétablissement");
    assert!(sim.link_of(first, 0).is_some());
    sim.disconnect_link(first)
        .expect("le premier lien est rétabli");
}

#[test]
fn a_full_queue_is_traced_as_dropped_and_never_as_lost() {
    let mut sim = sim(2);
    let closed = LinkProfile::default().queue_bytes(0);
    sim.connect_with_profiles(0, 1, link(), closed, LinkProfile::default())
        .expect("lien");
    sim.run_until_idle().expect("empreintes");
    let mark = sim.trace().len();
    sim.write(0, obs(1)).expect("écriture");
    sim.write(1, obs(2)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    let count = |wanted: fn(&TraceEntry) -> Option<usize>| {
        sim.trace()[mark..]
            .iter()
            .filter_map(wanted)
            .collect::<Vec<_>>()
    };
    let dropped = count(|entry| match entry {
        TraceEntry::Dropped { node, .. } => Some(*node),
        _ => None,
    });
    let lost = count(|entry| match entry {
        TraceEntry::Lost { node, .. } => Some(*node),
        _ => None,
    });
    assert!(!dropped.is_empty() && dropped.iter().all(|node| *node == 0));
    assert!(lost.is_empty());
    assert_eq!(sim.published(0).len(), 2);
    assert_eq!(sim.published(1).len(), 1);
}

#[test]
fn a_profile_is_applied_again_on_reconnection() {
    let mut sim = sim(2);
    let id = sim.connect(0, 1, link()).expect("lien");
    sim.disconnect_link(id).expect("coupure");
    let closed = LinkProfile::default().queue_bytes(0);
    sim.reconnect_link_with_profiles(id, link(), closed, LinkProfile::default())
        .expect("rétablissement");
    sim.write(0, obs(1)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    assert!(sim
        .trace()
        .iter()
        .any(|entry| matches!(entry, TraceEntry::Dropped { node: 0, .. })));
    assert!(sim.published(1).is_empty());
}

#[test]
fn a_wall_clock_jump_surfaces_as_a_traced_clock_fault() {
    let jump_at = UnixMillis(START.0 + 5_000);
    let setup = SimulationSetup::new(1, 2, 1)
        .with_fail_closed(false)
        .with_node_clock(0, NodeClock::identity().with_jump(jump_at, 3_600_000));
    let mut sim = Simulation::from_setup(setup).expect("simulation");
    sim.connect(0, 1, link()).expect("lien");
    sim.write(0, obs(1)).expect("écriture");
    sim.run_until(UnixMillis(START.0 + 6_000))
        .expect("exécution");
    sim.tick(0).expect("tick");
    let faults: Vec<_> = sim
        .trace()
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::ClockFault { node, fault, .. } => Some((*node, *fault)),
            _ => None,
        })
        .collect();
    assert!(
        matches!(faults.as_slice(), [(0, ClockFault::Jump { deviation_ms })] if *deviation_ms > 3_000_000),
        "{faults:?}"
    );
}

#[test]
fn link_windows_and_bursts_count_from_start() {
    let mut sim = Simulation::with_config(1, 2, no_reconcile()).expect("simulation");
    let window = Window::new(Millis(0), Millis(5_000)).expect("fenêtre");
    let forward = LinkProfile::default()
        .windows(vec![window])
        .expect("fenêtres");
    sim.connect_with_profiles(0, 1, link(), forward, LinkProfile::default())
        .expect("lien");
    sim.run_until(UnixMillis(START.0 + 1_000)).expect("avance");
    sim.write(0, obs(1)).expect("écriture");
    sim.run_until(UnixMillis(START.0 + 2_000)).expect("avance");
    assert_eq!(sim.published(1).len(), 1, "ouverte à 1 s après START");
    sim.run_until(UnixMillis(START.0 + 9_000)).expect("avance");
    sim.write(0, obs(2)).expect("écriture");
    sim.run_until(UnixMillis(START.0 + 10_000)).expect("avance");
    assert_eq!(sim.published(1).len(), 1, "fermée à 9 s après START");

    let mut sim = Simulation::with_config(1, 2, no_reconcile()).expect("simulation");
    let bad = GilbertElliott {
        mean_good: Millis(1),
        mean_bad: Millis(1_000_000_000),
        loss_good: Permille::try_from(0).expect("permille"),
        loss_bad: Permille::try_from(1_000).expect("permille"),
    };
    let forward = LinkProfile::default().burst_loss(bad, 7);
    sim.connect_with_profiles(0, 1, link(), forward, LinkProfile::default())
        .expect("lien");
    sim.run_until(UnixMillis(START.0 + 1_000)).expect("avance");
    sim.write(0, obs(3)).expect("écriture");
    sim.run_until(UnixMillis(START.0 + 2_000)).expect("avance");
    assert!(sim.published(1).is_empty());
}
