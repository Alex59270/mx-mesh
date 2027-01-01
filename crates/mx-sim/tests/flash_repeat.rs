//! Renvoi d'une alerte `Flash` en simulation : l'alerte perdue sur un lien muet arrive au premier
//! renvoi, sans réconciliation.

use mx_core::{EntityName, Millis, Priority, UnixMillis};
use mx_engine::EngineConfig;
use mx_ports::{LocalWrite, Store};
use mx_sim::{Simulation, START};
use mx_transport_sim::{LinkParams, Permille};

fn at(ms: u64) -> UnixMillis {
    UnixMillis(START.0 + ms)
}

/// Écrit une alerte à 1 s sur un lien muet, rétabli à 2 s ; rend l'instant d'arrivée chez l'autre,
/// hôtes qui tournent toutes les 100 ms.
fn arrival(repeat: bool) -> Option<u64> {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    let mut sim = Simulation::with_config(1, 2, config).expect("simulation");
    let params = LinkParams {
        latency: Millis(50),
        loss: Permille::try_from(0).expect("au plus 1000"),
    };
    let link = sim.connect(0, 1, params).expect("lien");
    sim.set_link_flash_repeat(link, repeat).expect("lien");
    sim.run_until(at(900)).expect("avance");
    sim.set_link_muted(link, true).expect("lien");
    sim.run_until(at(1_000)).expect("avance");
    let entity: EntityName = "/t1/c42/obs/alert/x".parse().expect("nom");
    let write = LocalWrite {
        entity: entity.clone(),
        priority: Priority::Flash,
        payload: vec![7; 40],
    };
    sim.write(0, write).expect("écriture");
    sim.run_until(at(2_000)).expect("avance");
    sim.set_link_muted(link, false).expect("lien");
    (21..=120).map(|turn| turn * 100).find(|&ms| {
        sim.run_until(at(ms)).expect("avance");
        sim.tick_all().expect("tour");
        let held = sim.engine(1).expect("nœud").store();
        held.latest_obs(&entity).expect("lu").is_some()
    })
}

#[test]
fn an_alert_lost_on_a_muted_link_arrives_with_the_first_resend() {
    // Premier envoi à 1 s, renvoi à 4 s, aller de 50 ms, hôte au pas de 100 ms.
    assert_eq!(arrival(true), Some(4_100));
}

#[test]
fn without_the_resend_it_never_arrives_without_reconciliation() {
    assert_eq!(arrival(false), None);
}
