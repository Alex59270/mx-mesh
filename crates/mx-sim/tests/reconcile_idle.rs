//! Réconciliation périodique dans le simulateur et critère d'arrêt de `run_until_idle`.

use mx_core::{EntityName, Hlc, Millis, Priority};
use mx_ports::LocalWrite;
use mx_sim::{SimError, Simulation, SimulationSetup};
use mx_transport_sim::{LinkParams, LinkProfile, Permille};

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

#[test]
fn periodic_reconciliation_heals_a_gap_left_by_a_lossy_link() {
    let mut sim = Simulation::new(11, 2)
        .expect("simulation")
        .with_periodic_reconciliation();
    sim.connect(0, 1, link(200)).expect("lien");
    sim.run_until_idle().expect("empreintes");
    for index in 0..8 {
        sim.write(0, obs(index)).expect("écriture");
    }
    sim.run_until_idle().expect("exécution");
    assert_eq!(sim.published(1).len(), 8);
}

#[test]
fn an_unresolvable_gap_does_not_keep_run_until_idle_going() {
    let setup = SimulationSetup::new(3, 2, 1).with_fail_closed(false);
    let mut sim = Simulation::from_setup(setup)
        .expect("simulation")
        .with_periodic_reconciliation();
    sim.write(1, obs(1)).expect("écriture");
    let key = sim.key(1).expect("clé");
    sim.revoke(0, &key, Hlc::from_raw(0)).expect("révocation");
    sim.connect(0, 1, link(0)).expect("lien");
    sim.run_until_idle().expect("terminaison malgré l'écart");
    assert!(sim.published(0).is_empty());
}

#[test]
fn a_gap_that_never_closes_is_reported_not_declared_converged() {
    let mut sim = Simulation::new(5, 2)
        .expect("simulation")
        .with_periodic_reconciliation()
        .with_max_reconcile_rounds(6);
    let refused = LinkProfile::default().queue_bytes(0);
    sim.connect_with_profiles(0, 1, link(0), refused, LinkProfile::default())
        .expect("lien");
    sim.write(0, obs(1)).expect("écriture");
    assert!(matches!(
        sim.run_until_idle(),
        Err(SimError::NotQuiescent { rounds: 6 })
    ));
    assert!(sim.published(1).is_empty());
}

#[test]
fn without_the_option_run_until_idle_sends_no_periodic_tick() {
    let mut sim = Simulation::new(11, 2).expect("simulation");
    sim.connect(0, 1, link(0)).expect("lien");
    sim.run_until_idle().expect("empreintes");
    let before = sim.now();
    sim.run_until_idle().expect("exécution");
    assert_eq!(sim.now(), before);
}
