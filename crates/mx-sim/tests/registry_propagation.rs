//! Propagation de `_mx` sur des liens stables : relais, réparation par l'empreinte `05`
//! périodique et coût au repos.

use mx_core::{EntityName, Hlc, Millis, Priority, UnixMillis};
use mx_engine::{EngineConfig, Ingestion};
use mx_ports::{LocalWrite, Store};
use mx_sim::clock::NodeClock;
use mx_sim::{Simulation, SimulationSetup, TraceEntry, START};
use mx_transport_sim::{LinkParams, Permille};

const A: usize = 0;
const B: usize = 1;
const C: usize = 2;
const VICTIM: usize = 3;
const PERIOD: u64 = 30_000;
const WRITE_AT: u64 = 10_000;
const STATE: &str = "/t1/c42/state/track/7f3a";

fn at(offset: u64) -> UnixMillis {
    UnixMillis(START.0 + offset)
}

fn link(loss: u16) -> LinkParams {
    LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(loss).expect("au plus 1000"),
    }
}

fn entity() -> EntityName {
    STATE.parse().expect("nom conforme")
}

fn state() -> LocalWrite {
    LocalWrite {
        entity: entity(),
        priority: Priority::Flash,
        payload: mx_crdt::Mutation::Set(vec![7]).encode().expect("encodable"),
    }
}

fn horizon() -> Hlc {
    Hlc::from_raw(START.0 << 16)
}

fn revoke_victim(sim: &mut Simulation) {
    let victim = sim.key(VICTIM).expect("clé");
    assert_eq!(revocations(sim, A), 0);
    sim.revoke(A, &victim, horizon()).expect("révocation");
    assert_eq!(revocations(sim, A), 1, "A tient la révocation");
}

/// Révocations de `VICTIM` dans le journal de `node`, lues par leur contenu.
fn revocations(sim: &Simulation, node: usize) -> usize {
    let victim = sim.key(VICTIM).expect("clé");
    let (entity, payload) = mx_registry::revocation("t1", &victim, horizon()).expect("contenu");
    let store = sim.engine(node).expect("nœud").store();
    store
        .entity_ops(&entity)
        .expect("lecture")
        .iter()
        .filter_map(|id| store.get(id).expect("lecture"))
        .filter(|op| op.op().payload() == payload.as_slice())
        .count()
}

fn knows(sim: &Simulation, node: usize) -> bool {
    revocations(sim, node) == 1
}

/// `A–B–C`, liens stables et amorcés, sans perte.
fn chain() -> Simulation {
    let mut sim = Simulation::from_setup(SimulationSetup::new(7, 4, 1).with_fail_closed(false))
        .expect("simulation")
        .with_periodic_reconciliation();
    sim.connect(A, B, link(0)).expect("lien A-B");
    sim.connect(B, C, link(0)).expect("lien B-C");
    sim.run_until(at(WRITE_AT)).expect("amorçage");
    sim
}

/// `writer–B`, `k = 0`, lien stable ; `B` dort 100 ms autour de `write_at` : la trame écrite
/// alors est perdue.
fn pair_losing_the_frame(writer: usize, write_at: u64) -> Simulation {
    let clock = NodeClock::identity()
        .with_sleep(at(write_at - 1), at(write_at + 100))
        .expect("veille");
    let mut sim = Simulation::from_setup(
        SimulationSetup::new(7, 4, 1)
            .with_fail_closed(false)
            .with_node_clock(B, clock),
    )
    .expect("simulation")
    .with_periodic_reconciliation();
    sim.connect(writer, B, link(0)).expect("lien");
    sim.run_until(at(write_at)).expect("amorçage");
    sim
}

fn lost(sim: &Simulation) -> usize {
    sim.trace()
        .iter()
        .filter(|entry| matches!(entry, TraceEntry::LostAsleep { node: B, .. }))
        .count()
}

#[test]
fn a_revocation_crosses_two_hops_on_stable_links() {
    let mut sim = chain();
    revoke_victim(&mut sim);
    sim.run_until(at(WRITE_AT + 20 * PERIOD))
        .expect("20 périodes");
    assert!(
        knows(&sim, B),
        "B, voisin direct, doit connaître la révocation"
    );
    assert!(
        knows(&sim, C),
        "C ignore la révocation après 20 sync_period"
    );
}

#[test]
fn an_ordinary_state_crosses_the_same_two_hops() {
    let mut sim = chain();
    // `C` est enrôlé ; l'administrateur `A` ne l'est pas comme auteur.
    sim.write(C, state()).expect("écriture");
    sim.run_until(at(WRITE_AT + 20 * PERIOD))
        .expect("20 périodes");
    assert_eq!(sim.published_state(A, &entity()), Some(&[7][..]));
}

#[test]
fn a_new_link_up_between_b_and_c_delivers_the_revocation() {
    let mut sim = chain();
    revoke_victim(&mut sim);
    sim.run_until(at(WRITE_AT + 20 * PERIOD))
        .expect("20 périodes");
    sim.disconnect(B, C).expect("coupure");
    sim.reconnect(B, C, link(0)).expect("nouveau LinkUp");
    sim.run_until(at(WRITE_AT + 21 * PERIOD))
        .expect("1 période");
    assert!(knows(&sim, C));
}

fn check_a_lost_revocation_is_repaired(write_at: u64) {
    let mut sim = pair_losing_the_frame(A, write_at);
    revoke_victim(&mut sim);
    sim.run_until(at(write_at + 100)).expect("perte");
    assert_eq!(lost(&sim), 1, "seule la trame de la révocation est perdue");
    sim.run_until(at(write_at + 20 * PERIOD))
        .expect("20 périodes");
    assert!(
        knows(&sim, B),
        "B ignore la révocation après 20 sync_period"
    );
}

#[test]
fn a_lost_revocation_is_repaired_on_a_stable_direct_link() {
    check_a_lost_revocation_is_repaired(WRITE_AT);
}

#[test]
fn a_revocation_lost_after_twelve_quiet_periods_is_still_repaired() {
    check_a_lost_revocation_is_repaired(12 * PERIOD + WRITE_AT);
}

#[test]
fn an_ordinary_state_lost_the_same_way_is_repaired() {
    let mut sim = pair_losing_the_frame(C, WRITE_AT);
    sim.write(C, state()).expect("écriture");
    sim.run_until(at(WRITE_AT + 100)).expect("perte");
    assert_eq!(lost(&sim), 1, "seule la trame de l'état est perdue");
    sim.run_until(at(WRITE_AT + 20 * PERIOD))
        .expect("20 périodes");
    assert_eq!(sim.published_state(B, &entity()), Some(&[7][..]));
}

/// La feuille `A`, qui administre, et son voisin `B` : `A` révoque pendant une coupure.
fn check_a_revocation_written_by_a_leaf_during_a_cut_arrives(loss: u16) {
    let mut config = EngineConfig::default();
    config.leaf = true;
    for seed in 1..=30 {
        let setup = SimulationSetup::new(seed, 4, 1)
            .with_fail_closed(false)
            .with_node_engine_config(A, config);
        let mut sim = Simulation::from_setup(setup)
            .expect("simulation")
            .with_periodic_reconciliation();
        sim.connect(A, B, link(loss)).expect("lien");
        sim.run_until(at(WRITE_AT)).expect("amorçage");
        sim.disconnect(A, B).expect("coupure");
        revoke_victim(&mut sim);
        sim.reconnect(A, B, link(loss)).expect("retour");
        sim.run_until(at(WRITE_AT + 20 * PERIOD))
            .expect("20 périodes");
        assert!(knows(&sim, B), "graine {seed}, pertes {loss} pour mille");
    }
}

#[test]
fn a_leafs_revocation_survives_a_cut_without_loss() {
    check_a_revocation_written_by_a_leaf_during_a_cut_arrives(0);
}

#[test]
fn a_leafs_revocation_survives_a_cut_with_ten_percent_loss() {
    check_a_revocation_written_by_a_leaf_during_a_cut_arrives(100);
}

#[test]
fn on_a_full_mesh_the_relay_stops_after_a_bounded_number_of_copies() {
    let mut sim = Simulation::from_setup(SimulationSetup::new(7, 5, 1).with_fail_closed(false))
        .expect("simulation");
    let mesh = [A, B, C, 4];
    for (index, &from) in mesh.iter().enumerate() {
        for &to in &mesh[index + 1..] {
            sim.connect(from, to, link(0)).expect("lien");
        }
    }
    sim.run_until_idle().expect("amorçage");
    let before = sim.trace().len();

    revoke_victim(&mut sim);
    sim.run_until_idle().expect("fin du relais");

    let received: Vec<&Ingestion> = sim.trace()[before..]
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Ingested {
                node, ingestion, ..
            } if *node != A => Some(ingestion),
            _ => None,
        })
        .collect();
    // `A` envoie à ses trois voisins, chacun d'eux une fois à ses deux autres.
    assert_eq!(received.len(), 9);
    assert!(mesh.iter().all(|&node| knows(&sim, node)));
}

/// Deux nœuds, registres égaux et sans réconciliation : il ne reste que les empreintes `05`.
/// `B` reçoit son `Tick` `offset_b` après `A`.
fn check_idle_bytes(offset_b: u64) {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    let mut sim = Simulation::with_config(7, 2, config).expect("simulation");
    sim.connect(A, B, link(0)).expect("lien");
    sim.run_until_idle().expect("amorçage");

    for period in 1..=12 {
        let before = sim.trace().len();
        sim.run_until(at(period * PERIOD)).expect("période");
        sim.tick(A).expect("Tick");
        sim.run_until(at(period * PERIOD + offset_b))
            .expect("phase de B");
        sim.tick(B).expect("Tick");
        sim.run_until(at(period * PERIOD + offset_b + 1_000))
            .expect("réponses");
        let mut received = [0; 2];
        for entry in &sim.trace()[before..] {
            if let TraceEntry::Delivered { node, len, .. } = entry {
                received[*node] += len;
            }
        }
        assert_eq!(received, [35, 35], "période {period}");
    }
}

#[test]
fn equal_registries_cost_35_bytes_per_direction_and_per_period() {
    check_idle_bytes(0);
}

#[test]
fn nodes_out_of_phase_cost_the_same_and_both_keep_hearing_the_other() {
    check_idle_bytes(PERIOD / 3);
}
