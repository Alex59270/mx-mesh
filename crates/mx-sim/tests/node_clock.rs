//! Horloges par nœud branchées sur le simulateur : datation par l'horloge murale du nœud,
//! échéances du moteur converties en temps global.

use mx_core::{EntityName, Hlc, Millis, Priority, UnixMillis};
use mx_crdt::Mutation;
use mx_custody::{GuardFactor, RetransmitConfig, RetransmitSeed};
use mx_engine::EngineConfig;
use mx_ports::LocalWrite;
use mx_sim::clock::NodeClock;
use mx_sim::{Simulation, SimulationSetup, TraceEntry, START};
use mx_transport_sim::{LinkParams, Permille};

fn link(loss: u16) -> LinkParams {
    LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(loss).expect("au plus 1000"),
    }
}

fn state_write() -> LocalWrite {
    LocalWrite {
        entity: "/t1/c42/state/track/r1".parse::<EntityName>().expect("nom"),
        priority: Priority::Routine,
        payload: Mutation::Set(b"v".to_vec()).encode().expect("encodable"),
    }
}

#[test]
fn a_write_is_dated_by_the_wall_clock_of_its_node() {
    let setup = SimulationSetup::new(1, 2, 1)
        .with_fail_closed(false)
        .with_node_clock(1, NodeClock::identity().with_offset(2_000));
    let mut sim = Simulation::from_setup(setup).expect("simulation");
    sim.connect(0, 1, link(0)).expect("lien");
    sim.write(0, state_write()).expect("écriture");
    sim.write(1, state_write()).expect("écriture");
    let first = |node| sim.published(node).first().map(|update| update.hlc);
    assert_eq!(first(0), Some(Hlc::from_raw(START.0 << 16)));
    assert_eq!(first(1), Some(Hlc::from_raw((START.0 + 2_000) << 16)));
}

fn retransmissions(slow: bool, horizon: u64) -> Vec<u64> {
    let retransmit = RetransmitConfig::new(Millis(500), Millis(4_000), RetransmitSeed(7));
    let mut config = EngineConfig::default();
    config.reconcile = false;
    let mut setup = SimulationSetup::new(7, 4, 1)
        .with_fail_closed(false)
        .with_engine_config(config)
        .with_custody(&[1, 2, 3], GuardFactor::DEFAULT, retransmit);
    if slow {
        let clock = NodeClock::identity()
            .with_drift_ppm(-500_000)
            .expect("dérive");
        setup = setup.with_node_clock(0, clock);
    }
    let mut sim = Simulation::from_setup(setup).expect("simulation");
    sim.connect(0, 1, link(1_000)).expect("lien");
    sim.connect(0, 2, link(1_000)).expect("lien");
    sim.connect(0, 3, link(1_000)).expect("lien");
    sim.write(0, state_write()).expect("écriture");
    sim.run_until(UnixMillis(START.0 + horizon))
        .expect("exécution");
    sim.trace()
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Lost { at, node: 0, .. } => Some(at.0 - START.0),
            _ => None,
        })
        .collect()
}

#[test]
fn a_node_running_at_half_speed_retransmits_twice_as_late_in_global_time() {
    let fast = retransmissions(false, 10_000);
    let slow = retransmissions(true, 20_000);
    assert!(fast.len() >= 4, "{fast:?}");
    assert!(slow.len() >= fast.len(), "{slow:?}");
    for (fast, slow) in fast.iter().zip(&slow) {
        assert!(slow.abs_diff(fast * 2) <= 2, "{fast} -> {slow}");
    }
}
