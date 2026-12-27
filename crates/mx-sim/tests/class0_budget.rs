//! Un nœud de classe 0 complet, seau de vérifications compris, au milieu d'un à deux voisins :
//! sans perte, il converge sans rien évincer.
//!
//! Charge : chaque voisin écrit une salve de 4 `obs` par seconde pendant 30 s, soit au plus 8
//! vérifications par seconde, le quart des 33 de la classe 0, et au plus 8 trames au même instant,
//! sous les 16 places d'attente. Une salve dépasse la part d'un lien : des trames attendent.
//! Rejouer une graine : `SEED=<n> cargo test -p mx-sim --test class0_budget`.

mod common;

use common::each_seed;
use mx_core::{Millis, Priority, UnixMillis};
use mx_engine::{EngineConfig, Ingestion};
use mx_ports::LocalWrite;
use mx_sim::{Simulation, SimulationSetup, TraceEntry, START};
use mx_transport_sim::{LinkParams, Permille};

const LEAF: usize = 0;
const SEEDS: u64 = 10;
const SALVOS: u64 = 30;
const SALVO: u64 = 4;

fn seeds() -> Vec<u64> {
    match std::env::var("SEED").ok().and_then(|s| s.parse().ok()) {
        Some(seed) => vec![seed],
        None => (1..=SEEDS).collect(),
    }
}

fn write(neighbour: usize, index: u64) -> LocalWrite {
    LocalWrite {
        entity: format!("/t1/c42/obs/track/{neighbour}-{index}")
            .parse()
            .expect("nom conforme"),
        priority: Priority::Routine,
        payload: vec![0x22; 32],
    }
}

fn converges(seed: u64, neighbours: usize) {
    let nodes = neighbours + 1;
    let setup =
        SimulationSetup::new(seed, nodes, 1).with_node_engine_config(LEAF, EngineConfig::class_0());
    let mut sim = Simulation::from_setup(setup).expect("simulation");
    let params = LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(0).expect("au plus 1000"),
    };
    for a in 0..nodes {
        for b in a + 1..nodes {
            sim.connect(a, b, params).expect("lien");
        }
    }
    // La feuille porte la clé de l'administrateur : elle accorde aux voisins leur préfixe, sans
    // rien à vérifier pour cela.
    let prefix = "c42/obs/track".parse().expect("préfixe conforme");
    for neighbour in 1..nodes {
        let key = sim.key(neighbour).expect("clé");
        sim.grant_acl(LEAF, &key, &prefix).expect("octroi");
    }
    let start = START.0 + 1_000;
    for second in 0..SALVOS {
        for neighbour in 1..nodes {
            // Les salves des deux voisins sont décalées d'une demi-seconde.
            let offset = (neighbour as u64 - 1) * 500;
            sim.run_until(UnixMillis(start + second * 1_000 + offset))
                .expect("exécution");
            for item in 0..SALVO {
                sim.write(neighbour, write(neighbour, second * SALVO + item))
                    .expect("écriture");
            }
        }
    }
    sim.run_until(UnixMillis(start + (SALVOS + 5) * 1_000))
        .expect("exécution");

    let written = neighbours as u64 * SALVOS * SALVO;
    let leaf = sim.engine(LEAF).expect("feuille");
    assert_eq!(leaf.evicted(), 0, "graine {seed} : trame évincée");
    for node in 0..nodes {
        assert_eq!(
            sim.published(node).len() as u64,
            written,
            "graine {seed}, nœud {node} : état incomplet"
        );
        assert_eq!(sim.published(node), sim.published(LEAF), "graine {seed}");
    }
    let count = |wanted: fn(&Ingestion) -> bool| {
        sim.trace()
            .iter()
            .filter(|entry| {
                matches!(entry, TraceEntry::Ingested { node: LEAF, ingestion, .. } if wanted(ingestion))
            })
            .count()
    };
    // Sans trame différée, le test ne dirait rien du seau.
    assert!(
        count(|ingestion| matches!(ingestion, Ingestion::Deferred)) > 0,
        "graine {seed} : le seau n'a rien retenu"
    );
}

#[test]
fn a_class_0_leaf_with_one_neighbour_converges_without_eviction() {
    each_seed(&seeds(), |seed| converges(seed, 1));
}

#[test]
fn a_class_0_leaf_with_two_neighbours_converges_without_eviction() {
    each_seed(&seeds(), |seed| converges(seed, 2));
}
