use std::num::NonZeroUsize;

use mx_core::{EntityName, Millis, Priority, UnixMillis};
use mx_crypto::name_short_id;
use mx_engine::{EngineConfig, Ingestion, MissingData};
use mx_ports::LocalWrite;
use mx_sim::{SimError, Simulation, TraceEntry, START};
use mx_transport_sim::{LinkParams, Permille};

const SEEDS: u64 = 10;
const INACTIVITY: u64 = 1_000;
const CAPACITY: usize = 6;
const WRITER: usize = 0;
const RECEIVER: usize = 1;
const FLOODER: usize = 2;

fn link() -> LinkParams {
    LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(0).expect("au plus 1000"),
    }
}

fn entity(index: usize) -> EntityName {
    format!("/t1/c42/obs/track/e{index:02}")
        .parse()
        .expect("nom conforme")
}

fn obs(index: usize, payload: u8) -> LocalWrite {
    LocalWrite {
        entity: entity(index),
        priority: Priority::Routine,
        payload: vec![payload; 100],
    }
}

fn config() -> EngineConfig {
    let mut config = EngineConfig::default();
    config.name_dictionary_capacity = NonZeroUsize::new(CAPACITY).expect("non nul");
    config.entity_inactivity = Millis(INACTIVITY);
    config
}

fn missing_names(sim: &Simulation, node: usize, since: usize) -> Vec<mx_core::ShortNameId> {
    sim.trace()[since..]
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Ingested {
                node: at,
                ingestion:
                    Ingestion::AwaitingReferences {
                        missing: MissingData { names, .. },
                        ..
                    },
                ..
            } if *at == node => Some(names.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

#[test]
fn under_name_load_eviction_chooses_inactive_entities_first_on_10_seeds() {
    for seed in 1..=SEEDS {
        let mut sim = Simulation::with_config(seed, 3, config()).expect("simulation");
        sim.connect(WRITER, RECEIVER, link()).expect("lien");
        sim.connect(FLOODER, RECEIVER, link()).expect("lien");

        // Six entités remplissent le dictionnaire du récepteur (capacité 6) et de l'écrivain.
        let shift = usize::try_from(seed).expect("graine") % CAPACITY;
        let active: Vec<usize> = (0..3).map(|i| (shift + i * 2) % CAPACITY).collect();
        let inactive: Vec<usize> = (0..CAPACITY).filter(|i| !active.contains(i)).collect();

        for i in 0..CAPACITY {
            sim.write(WRITER, obs(i, 1)).expect("écriture initiale");
        }
        sim.run_until(UnixMillis(START.0 + 600)).expect("livraison");

        // Seules les trois entités actives reçoivent une nouvelle opération avant le seuil.
        for &i in &active {
            sim.write(WRITER, obs(i, 2)).expect("rafraîchissement");
        }
        sim.run_until(UnixMillis(START.0 + INACTIVITY + 100))
            .expect("avance");
        sim.tick_all().expect("tic");

        assert_eq!(
            sim.engine(RECEIVER).expect("récepteur").deactivated(),
            3,
            "graine {seed} : exactement les trois entités sans activité sont désactivées"
        );

        // Un second voisin charge le récepteur avec trois nouveaux noms : trois évictions.
        for i in CAPACITY..(CAPACITY + 3) {
            sim.write(FLOODER, obs(i, 3)).expect("charge de noms");
        }
        sim.run_until(UnixMillis(START.0 + INACTIVITY + 200))
            .expect("charge");

        // L'écrivain (qui n'a jamais dépassé sa capacité) émet en identifiant court pour les
        // actives : le récepteur les résout sans aucune demande de nom.
        let mark_active = sim.trace().len();
        for &i in &active {
            sim.write(WRITER, obs(i, 4)).expect("écriture active");
        }
        sim.run_until_idle().expect("livraison actives");
        assert!(
            missing_names(&sim, RECEIVER, mark_active).is_empty(),
            "graine {seed} : aucune entité active ne doit avoir été évincée"
        );

        // L'écrivain émet en identifiant court pour les inactives : le récepteur les a évincées
        // et doit redemander chaque nom manquant, puis les publie une fois réappris.
        let mark_inactive = sim.trace().len();
        let published_before = sim.published(RECEIVER).len();
        for &i in &inactive {
            sim.write(WRITER, obs(i, 5)).expect("écriture inactive");
        }
        sim.run_until_idle().expect("rattrapage inactives");
        let requested = missing_names(&sim, RECEIVER, mark_inactive);
        for &i in &inactive {
            let short = name_short_id(&entity(i));
            assert!(
                requested.contains(&short),
                "graine {seed} : l'entité inactive {i} aurait dû être évincée"
            );
        }
        assert_eq!(
            sim.published(RECEIVER).len(),
            published_before + inactive.len(),
            "graine {seed} : les opérations des entités évincées finissent publiées après demande"
        );
    }
}

#[test]
fn ticking_a_missing_node_is_an_error() {
    let mut sim = Simulation::with_config(1, 2, config()).expect("simulation");
    assert_eq!(sim.tick(2), Err(SimError::NoSuchNode(2)));
    assert_eq!(sim.tick(0), Ok(()));
    assert!(matches!(
        sim.trace().last(),
        Some(TraceEntry::Ticked { node: 0, .. })
    ));
}
