//! Compteurs par nœud et par lien : énergie lue au moteur, issues d'envoi comptées par le
//! transport simulé, et identité des octets qui survit à une coupure.

use mx_core::{EntityName, Millis, Priority, UnixMillis};
use mx_engine::EngineConfig;
use mx_ports::LocalWrite;
use mx_sim::clock::NodeClock;
use mx_sim::{Direction, SimLinkId, Simulation, SimulationSetup, TraceEntry, WireCounts, START};
use mx_transport_sim::{LinkParams, LinkProfile, Permille};
use proptest::prelude::*;

fn link(loss: u16) -> LinkParams {
    LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(loss).expect("au plus 1000"),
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

fn sim(nodes: usize) -> Simulation {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    Simulation::with_config(1, nodes, config).expect("simulation")
}

fn forward(sim: &Simulation, id: SimLinkId) -> WireCounts {
    sim.link_counts(id, Direction::Forward).expect("lien")
}

fn sent_lens(sim: &Simulation, since: usize) -> Vec<usize> {
    sim.trace()[since..]
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Sent { node: 0, len, .. }
            | TraceEntry::Lost { node: 0, len, .. }
            | TraceEntry::Dropped { node: 0, len, .. } => Some(*len),
            _ => None,
        })
        .collect()
}

fn identity_holds(counts: &WireCounts) -> bool {
    let in_flight = counts.in_flight();
    counts.emitted.frames
        == counts.delivered.frames
            + counts.lost.frames
            + counts.dropped.frames
            + counts.lost_asleep.frames
            + counts.discarded.frames
            + counts.refused_cut.frames
            + in_flight.frames
        && counts.emitted.bytes
            == counts.delivered.bytes
                + counts.lost.bytes
                + counts.dropped.bytes
                + counts.lost_asleep.bytes
                + counts.discarded.bytes
                + counts.refused_cut.bytes
                + in_flight.bytes
}

#[test]
fn energy_and_link_counters_match_a_known_exchange() {
    let mut sim = sim(2);
    let id = sim.connect(0, 1, link(0)).expect("lien");
    sim.run_until_idle().expect("empreintes");
    let before = sim.energy(0).expect("nœud");
    let verified = sim.energy(1).expect("nœud").verify_strict;
    let counted = forward(&sim, id);
    let mark = sim.trace().len();
    for payload in 1..=3 {
        sim.write(0, obs(payload)).expect("écriture");
    }
    sim.run_until_idle().expect("exécution");
    let lens = sent_lens(&sim, mark);
    assert_eq!(lens.len(), 3);
    let total: u64 = lens.iter().map(|len| *len as u64).sum();
    let energy = sim.energy(0).expect("nœud");
    assert_eq!(energy.frames_tx - before.frames_tx, 3);
    assert_eq!(energy.bytes_tx - before.bytes_tx, total);
    assert_eq!(energy.ed25519_signs - before.ed25519_signs, 3);
    assert_eq!(sim.energy(1).expect("nœud").verify_strict - verified, 3);
    let after = forward(&sim, id);
    assert_eq!(after.emitted.frames - counted.emitted.frames, 3);
    assert_eq!(after.emitted.bytes - counted.emitted.bytes, total);
    assert_eq!(after.delivered.frames - counted.delivered.frames, 3);
    assert_eq!(after.delivered.bytes - counted.delivered.bytes, total);
    assert_eq!(after.in_flight().frames, 0);
    let engine = sim.metrics(0).expect("nœud");
    assert_eq!(engine.node().frames(), engine.energy().frames_tx);
}

#[test]
fn lost_frames_are_counted_by_sender_and_link_and_never_as_dropped() {
    let mut sim = sim(3);
    let lossy = sim.connect(0, 1, link(1000)).expect("lien");
    let clean = sim.connect(0, 2, link(0)).expect("lien");
    let mark = sim.trace().len();
    for payload in 1..=3 {
        sim.write(0, obs(payload)).expect("écriture");
    }
    sim.run_until_idle().expect("exécution");
    let on_lossy = forward(&sim, lossy);
    let on_clean = forward(&sim, clean);
    assert!(on_lossy.lost.frames >= 3);
    assert_eq!(on_lossy.lost.frames, on_lossy.emitted.frames);
    assert_eq!(on_lossy.lost.bytes, on_lossy.emitted.bytes);
    assert_eq!(on_lossy.delivered.frames, 0);
    assert_eq!(on_lossy.dropped.frames, 0);
    assert_eq!(on_clean.lost.frames, 0);
    assert!(on_clean.delivered.frames >= 3);
    let node = sim.node_counts(0).expect("nœud");
    assert_eq!(node.lost.frames, on_lossy.lost.frames);
    assert_eq!(
        node.emitted.frames,
        on_lossy.emitted.frames + on_clean.emitted.frames
    );
    assert_eq!(sim.node_counts(2).expect("nœud").lost.frames, 0);
    assert!(sent_lens(&sim, mark).len() >= 3);
}

#[test]
fn a_full_service_queue_is_counted_as_dropped_and_never_as_lost() {
    let mut sim = sim(2);
    let closed = LinkProfile::default().queue_bytes(0);
    let id = sim
        .connect_with_profiles(0, 1, link(0), closed, LinkProfile::default())
        .expect("lien");
    for payload in 1..=2 {
        sim.write(0, obs(payload)).expect("écriture");
    }
    sim.run_until_idle().expect("exécution");
    let counts = forward(&sim, id);
    assert!(counts.dropped.frames >= 2);
    assert_eq!(counts.dropped.frames, counts.emitted.frames);
    assert_eq!(counts.dropped.bytes, counts.emitted.bytes);
    assert_eq!(counts.lost.frames, 0);
    assert_eq!(counts.delivered.frames, 0);
    let backward = sim.link_counts(id, Direction::Backward).expect("lien");
    assert_eq!(backward.dropped.frames, 0);
}

#[test]
fn frames_reaching_a_sleeping_node_are_counted_on_the_sender_wire() {
    let clock = NodeClock::identity()
        .with_sleep(UnixMillis(START.0 + 2), UnixMillis(START.0 + 100))
        .expect("veille");
    let setup = SimulationSetup::new(1, 2, 1)
        .with_fail_closed(false)
        .with_node_clock(1, clock);
    let mut sim = Simulation::from_setup(setup).expect("simulation");
    let id = sim.connect(0, 1, link(0)).expect("lien");
    for payload in 1..=3 {
        sim.write(0, obs(payload)).expect("écriture");
    }
    sim.run_until(UnixMillis(START.0 + 50)).expect("exécution");
    let counts = forward(&sim, id);
    let traced = sim
        .trace()
        .iter()
        .filter(|entry| matches!(entry, TraceEntry::LostAsleep { node: 1, .. }))
        .count();
    assert!(traced >= 3);
    assert_eq!(counts.lost_asleep.frames, traced as u64);
    assert_eq!(counts.lost.frames, 0);
    assert_eq!(counts.delivered.frames, 0);
    assert!(identity_holds(&counts));
}

#[test]
fn frames_in_flight_are_counted_then_kept_as_discarded_by_a_cut() {
    let mut sim = sim(2);
    let id = sim.connect(0, 1, link(0)).expect("lien");
    sim.run_until_idle().expect("empreintes");
    let base = forward(&sim, id);
    let mark = sim.trace().len();
    for payload in 1..=3 {
        sim.write(0, obs(payload)).expect("écriture");
    }
    let lens = sent_lens(&sim, mark);
    let total: u64 = lens.iter().map(|len| *len as u64).sum();
    let flying = forward(&sim, id).in_flight();
    assert_eq!(flying.frames, 3);
    assert_eq!(flying.bytes, total);
    sim.disconnect_link(id).expect("coupure");
    let cut = forward(&sim, id);
    assert_eq!(cut.in_flight().frames, 0);
    assert_eq!(cut.discarded.frames - base.discarded.frames, 3);
    assert_eq!(cut.discarded.bytes - base.discarded.bytes, total);
    assert_eq!(cut.emitted.bytes - base.emitted.bytes, total);
    assert_eq!(cut.delivered.frames, base.delivered.frames);
    assert!(identity_holds(&cut));
    sim.reconnect_link(id, link(0)).expect("rétablissement");
    sim.run_until_idle().expect("exécution");
    let back = forward(&sim, id);
    assert!(back.emitted.frames > cut.emitted.frames);
    assert_eq!(back.discarded.frames, cut.discarded.frames);
    assert!(identity_holds(&back));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(30))]

    #[test]
    fn the_identity_holds_per_link_and_direction_and_matches_the_engine(
        seed in 0u64..1_000_000,
        loss in 0u16..600,
        steps in proptest::collection::vec((0u8..4, 0usize..2, 1u64..30), 1..14),
    ) {
        let mut config = EngineConfig::default();
        config.reconcile = false;
        let mut sim = Simulation::with_config(seed, 2, config).expect("simulation");
        let ids = [
            sim.connect(0, 1, link(loss)).expect("lien"),
            sim.connect(0, 1, link(0)).expect("lien"),
        ];
        let mut payload = 0u8;
        for (op, which, wait) in steps {
            let id = ids[which];
            match op {
                0 | 1 => {
                    payload = payload.wrapping_add(1);
                    sim.write(which, obs(payload)).expect("écriture");
                }
                2 => {
                    let _ = sim.disconnect_link(id);
                }
                _ => {
                    let _ = sim.reconnect_link(id, link(loss));
                }
            }
            sim.run_until(UnixMillis(sim.now().0 + wait)).expect("exécution");
        }
        for node in 0..2 {
            let engine = sim.metrics(node).expect("nœud").node().clone();
            let counted = sim.node_counts(node).expect("nœud");
            prop_assert_eq!(counted.emitted.frames, engine.frames());
            let engine_bytes: u64 = mx_metrics::Category::ALL
                .iter()
                .map(|category| engine.bytes(*category))
                .sum();
            prop_assert_eq!(counted.emitted.bytes, engine_bytes);
            prop_assert!(identity_holds(&counted));
        }
        for id in ids {
            for direction in [Direction::Forward, Direction::Backward] {
                let counts = sim.link_counts(id, direction).expect("lien");
                prop_assert!(identity_holds(&counts));
            }
        }
    }
}
