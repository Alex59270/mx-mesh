//! Relais `Flash` à la réception sur des liens stables, sans aucune réconciliation.

use mx_core::{EntityName, Millis, Priority, UnixMillis};
use mx_engine::EngineConfig;
use mx_ports::{LocalWrite, Store};
use mx_sim::{Simulation, SimulationSetup, TraceEntry, START};
use mx_transport_sim::{LinkParams, Permille};

// Le nœud 0 est l'administrateur, sans lien : il n'est pas autorisé à écrire hors de `_mx`.
const A: usize = 1;
const B: usize = 2;
const C: usize = 3;
const STATE: &str = "/t1/c42/state/alert/1";

fn at(offset: u64) -> UnixMillis {
    UnixMillis(START.0 + offset)
}

fn entity() -> EntityName {
    STATE.parse().expect("nom conforme")
}

/// Nœuds reliés par `pairs`, amorcés, relais `Flash` réglé à `relay` sur chaque lien.
fn linked(pairs: &[(usize, usize)], relay: bool) -> Simulation {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    let mut sim = Simulation::from_setup(
        SimulationSetup::new(7, 4, 1)
            .with_fail_closed(false)
            .with_engine_config(config),
    )
    .expect("simulation");
    for &(from, to) in pairs {
        let params = LinkParams {
            latency: Millis(50),
            loss: Permille::try_from(0).expect("au plus 1000"),
        };
        let link = sim.connect(from, to, params).expect("lien");
        sim.set_flash_relay(link, relay).expect("lien connu");
    }
    sim.run_until(at(10_000)).expect("amorçage");
    sim
}

fn write_flash(sim: &mut Simulation) {
    let write = LocalWrite {
        entity: entity(),
        priority: Priority::Flash,
        payload: mx_crdt::Mutation::Set(vec![7]).encode().expect("encodable"),
    };
    sim.write(A, write).expect("écriture");
}

fn holds(sim: &Simulation, node: usize) -> bool {
    !sim.engine(node)
        .expect("nœud")
        .store()
        .entity_ops(&entity())
        .expect("lecture")
        .is_empty()
}

fn sent_since(sim: &Simulation, from: usize) -> usize {
    sim.trace()[from..]
        .iter()
        .filter(|entry| matches!(entry, TraceEntry::Sent { .. }))
        .count()
}

#[test]
fn the_third_node_of_a_chain_gets_the_flash_in_two_link_latencies() {
    let mut sim = linked(&[(A, B), (B, C)], true);
    write_flash(&mut sim);

    sim.run_until(at(10_099)).expect("moins de deux latences");
    assert!(!holds(&sim, C));
    sim.run_until(at(10_100)).expect("deux latences");
    assert!(holds(&sim, C));
}

#[test]
fn left_alone_the_third_node_of_a_chain_never_gets_it_without_reconciliation() {
    let mut sim = linked(&[(A, B), (B, C)], false);
    write_flash(&mut sim);

    sim.run_until(at(3_600_000)).expect("une heure");

    assert!(holds(&sim, B));
    assert!(!holds(&sim, C));
}

#[test]
fn on_a_cycle_each_relayed_copy_stops_at_a_node_that_has_it() {
    let mut sim = linked(&[(A, B), (B, C), (C, A)], true);
    let before = sim.trace().len();
    write_flash(&mut sim);

    sim.run_until(at(3_600_000)).expect("une heure");

    assert!(holds(&sim, B) && holds(&sim, C));
    assert_eq!(
        sent_since(&sim, before),
        4,
        "A vers B et C, puis une copie de B vers C et une de C vers B"
    );
}
