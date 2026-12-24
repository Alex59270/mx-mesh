//! Veille d'un nœud : inactif, ni `Tick` ni écriture, trames reçues perdues et tracées ; au
//! réveil, les échéances passées déclenchent un `Tick`, sans défaut d'horloge.

use mx_core::{EntityName, Millis, Priority, UnixMillis};
use mx_crdt::Mutation;
use mx_custody::{GuardFactor, RetransmitConfig, RetransmitSeed};
use mx_engine::EngineConfig;
use mx_ports::LocalWrite;
use mx_sim::clock::NodeClock;
use mx_sim::{SimError, Simulation, SimulationSetup, TraceEntry, START};
use mx_transport_sim::{LinkParams, Permille};

fn at(offset: u64) -> UnixMillis {
    UnixMillis(START.0 + offset)
}

fn link(loss: u16) -> LinkParams {
    LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(loss).expect("au plus 1000"),
    }
}

fn obs(index: u8) -> LocalWrite {
    LocalWrite {
        entity: format!("/t1/c42/obs/track/7f{index:02x}")
            .parse::<EntityName>()
            .expect("nom"),
        priority: Priority::Routine,
        payload: vec![index; 32],
    }
}

fn state() -> LocalWrite {
    LocalWrite {
        entity: "/t1/c42/state/track/r1".parse::<EntityName>().expect("nom"),
        priority: Priority::Routine,
        payload: Mutation::Set(b"v".to_vec()).encode().expect("encodable"),
    }
}

const HOUR: u64 = 3_600_000;

#[test]
fn a_node_wakes_after_a_long_sleep_with_its_overdue_retransmission_and_no_clock_fault() {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    let retransmit = RetransmitConfig::new(Millis(500), Millis(4_000), RetransmitSeed(7));
    let clock = NodeClock::identity()
        .with_sleep(at(1_000), at(HOUR))
        .expect("veille");
    let setup = SimulationSetup::new(7, 4, 1)
        .with_fail_closed(false)
        .with_engine_config(config)
        .with_custody(&[1, 2, 3], GuardFactor::DEFAULT, retransmit)
        .with_node_clock(0, clock);
    let mut sim = Simulation::from_setup(setup).expect("simulation");
    for guardian in 1..4 {
        sim.connect(0, guardian, link(1_000)).expect("lien");
    }
    sim.write(0, state()).expect("écriture");
    sim.run_until(at(HOUR + 10_000)).expect("exécution");
    let ticks: Vec<u64> = sim
        .trace()
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Ticked { at, node: 0 } => Some(at.0 - START.0),
            _ => None,
        })
        .collect();
    assert!(
        ticks.iter().all(|t| *t < 1_000 || *t >= HOUR),
        "tick pendant la veille : {ticks:?}"
    );
    assert!(ticks.contains(&HOUR), "pas de tick au réveil : {ticks:?}");
    assert!(!sim
        .trace()
        .iter()
        .any(|entry| matches!(entry, TraceEntry::ClockFault { .. })));
}

#[test]
fn frames_reaching_a_sleeping_node_are_lost_and_traced() {
    let clock = NodeClock::identity()
        .with_sleep(at(2), at(100))
        .expect("veille");
    let setup = SimulationSetup::new(1, 2, 1)
        .with_fail_closed(false)
        .with_node_clock(1, clock);
    let mut sim = Simulation::from_setup(setup).expect("simulation");
    sim.connect(0, 1, link(0)).expect("lien");
    sim.write(0, obs(1)).expect("écriture");
    sim.run_until(at(50)).expect("exécution");
    assert!(sim
        .trace()
        .iter()
        .any(|entry| matches!(entry, TraceEntry::LostAsleep { node: 1, .. })));
    assert!(!sim.trace().iter().any(
        |entry| matches!(entry, TraceEntry::Delivered { node: 1, at, .. } if at.0 < START.0 + 100)
    ));
    assert!(sim.published(1).is_empty());
}

#[test]
fn a_sleeping_node_refuses_host_writes_and_ticks() {
    let clock = NodeClock::identity()
        .with_sleep(at(10), at(100))
        .expect("veille");
    let setup = SimulationSetup::new(1, 2, 1)
        .with_fail_closed(false)
        .with_node_clock(1, clock);
    let mut sim = Simulation::from_setup(setup).expect("simulation");
    sim.run_until(at(20)).expect("exécution");
    assert!(matches!(sim.write(1, obs(1)), Err(SimError::Asleep(1))));
    assert!(matches!(sim.tick(1), Err(SimError::Asleep(1))));
    sim.tick_all()
        .expect("les nœuds éveillés seuls reçoivent le tick");
}

#[test]
fn run_until_idle_ends_when_the_only_deadline_falls_inside_a_sleep() {
    let clock = NodeClock::identity()
        .with_sleep(at(1_000), at(10 * 60_000))
        .expect("veille");
    let setup = SimulationSetup::new(3, 2, 1)
        .with_fail_closed(false)
        .with_node_clock(1, clock);
    let mut sim = Simulation::from_setup(setup)
        .expect("simulation")
        .with_periodic_reconciliation();
    sim.connect(0, 1, link(0)).expect("lien");
    sim.run_until_idle().expect("terminaison");
    assert!(sim.now().0 >= at(10 * 60_000).0);
    assert!(!sim.trace().iter().any(|entry| matches!(
        entry,
        TraceEntry::Ticked { node: 1, at }
            if (START.0 + 1_000..START.0 + 10 * 60_000).contains(&at.0)
    )));
}

#[test]
fn a_link_cannot_be_raised_on_a_sleeping_node() {
    let clock = NodeClock::identity()
        .with_sleep(at(10), at(100))
        .expect("veille");
    let setup = SimulationSetup::new(1, 2, 1).with_node_clock(1, clock);
    let mut sim = Simulation::from_setup(setup).expect("simulation");
    sim.run_until(at(20)).expect("exécution");
    assert!(matches!(
        sim.connect(0, 1, link(0)),
        Err(SimError::Asleep(1))
    ));
}
