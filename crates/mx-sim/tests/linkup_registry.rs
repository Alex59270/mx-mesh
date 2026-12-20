use mx_core::{EntityName, Millis, Priority};
use mx_crypto::author_fingerprint;
use mx_engine::Ingestion;
use mx_ports::LocalWrite;
use mx_sim::{SimError, Simulation, TraceEntry};
use mx_transport_sim::{LinkParams, Permille};

const ENTITY: &str = "/t1/c42/state/track/7f3a";
const ADMINISTRATOR: usize = 0;
const EXISTING: usize = 1;
const NEWCOMER: usize = 2;

fn link() -> LinkParams {
    LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(0).expect("au plus 1000"),
    }
}

fn entity() -> EntityName {
    ENTITY.parse().expect("nom conforme")
}

fn state(payload: u8) -> LocalWrite {
    LocalWrite {
        entity: entity(),
        priority: Priority::Routine,
        payload: mx_crdt::Mutation::Set(vec![payload])
            .encode()
            .expect("encodable"),
    }
}

#[test]
fn a_newcomer_learns_the_registry_before_receiving_unknown_authors_operations() {
    assert_eq!(
        Simulation::with_administrator_and_stale(7, 3, 3, &[]).err(),
        Some(SimError::NoSuchNode(3))
    );
    assert_eq!(
        Simulation::with_administrator_and_stale(7, 3, ADMINISTRATOR, &[3]).err(),
        Some(SimError::NoSuchNode(3))
    );
    let mut sim = Simulation::with_administrator_and_stale(7, 3, ADMINISTRATOR, &[NEWCOMER])
        .expect("simulation");
    sim.connect(ADMINISTRATOR, EXISTING, link()).expect("lien");
    sim.run_until_idle().expect("amorçage");
    let existing_key = sim.key(EXISTING).expect("clé du nœud existant");
    sim.enrol(ADMINISTRATOR, &existing_key).expect("enrôlement");
    sim.run_until_idle().expect("enrôlement reçu");

    sim.connect(EXISTING, NEWCOMER, link())
        .expect("arrivée du nouveau nœud");
    sim.write(EXISTING, state(7)).expect("écriture");
    sim.run_until_idle().expect("livraison");

    let unknown_author = author_fingerprint(&existing_key);
    let waiting: Vec<_> = sim
        .trace()
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Ingested {
                node: NEWCOMER,
                ingestion,
                ..
            } => Some(ingestion),
            _ => None,
        })
        .filter(|ingestion| {
            matches!(
                ingestion,
                Ingestion::AwaitingReferences { missing, .. }
                    if missing.authors.contains(&unknown_author)
            )
        })
        .collect();
    assert!(
        waiting.is_empty(),
        "le nouveau nœud ne doit pas mettre en attente une opération d'auteur inconnu : {waiting:?}"
    );
    assert!(
        sim.published(NEWCOMER)
            .iter()
            .any(|update| update.entity == entity() && update.value == vec![7]),
        "l'état reçu doit être publié : {:?}",
        sim.published(NEWCOMER)
    );
}
