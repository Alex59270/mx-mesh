//! Partition puis reconnexion de 3 à 5 nœuds : écritures concurrentes de part et d'autre sur un
//! registre LWW, un OR-set, une OR-map à valeurs registres et une à valeurs OR-set. Après
//! livraison complète, tous les nœuds publient l'état que prévoit la règle « l'ajout gagne »,
//! écrit ici à la main et non calculé par le code testé.
//!
//! Variantes : liens sans perte ; 10 à 30 % de perte avec les relances par défaut ; dérive
//! d'horloge dans le plafond de tirage (5 s) puis bien au-delà. `mx-sim` n'a pas d'horloge par
//! nœud : la dérive est émulée en datant l'écriture d'un nœud de son décalage, ce qui fixe le
//! même HLC puisque les deux côtés sont coupés pendant les écritures.
//! Rejouer une graine : `SEED=<n> cargo test -p mx-sim --test crdt_partition`.

use mx_core::{EntityName, Millis, OpId, Priority, UnixMillis, Value};
use mx_crdt::Mutation;
use mx_engine::{encode_envelope_frame, EngineConfig, LinkId};
use mx_ports::{LocalWrite, Store};
use mx_sim::{Simulation, TraceEntry, START};
use mx_transport_sim::{LinkParams, Permille, Random, SplitMix64};

const REGISTER: &str = "/t1/c42/state/track/r1";
const SET: &str = "/t1/c42/state/set-crew/s1";
const MAP: &str = "/t1/c42/state/map-tags/m1";
const MAPSET: &str = "/t1/c42/state/mapset-tags/ms1";
const SEEDS: u64 = 30;
const LATENCY: Millis = Millis(5);
const PULL_CAP_MS: u64 = 5_000;

fn name(text: &str) -> EntityName {
    text.parse().expect("nom conforme")
}

fn bytes(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

fn link(loss: u16) -> LinkParams {
    LinkParams {
        latency: LATENCY,
        loss: Permille::try_from(loss).expect("au plus 1000"),
    }
}

fn encoded(items: Vec<Value>) -> Vec<u8> {
    Value::Array(items).encode().expect("encodable")
}

fn blob(text: &str) -> Value {
    Value::Bytes(bytes(text))
}

fn set_of(items: &[&str]) -> Vec<u8> {
    encoded(items.iter().map(|item| blob(item)).collect())
}

fn entry(key: &str, held: Value) -> Value {
    Value::Array(vec![blob(key), held])
}

struct Writer<'a> {
    sim: &'a mut Simulation,
    offsets: Vec<i64>,
    gap: u64,
    phase: u64,
}

impl Writer<'_> {
    /// Avance au début de la phase `phase`, puis fait écrire `node` à l'instant que lit son
    /// horloge décalée : un nœud en avance écrit plus tôt sur l'horloge commune.
    fn at(&mut self, phase: u64, node: usize) {
        self.phase = phase;
        let nominal = START.0 + phase * self.gap;
        let offset = self.offsets.get(node).copied().unwrap_or(0);
        let target = nominal.saturating_add_signed(-offset);
        self.sim.run_until(UnixMillis(target)).expect("avance");
    }

    fn put(&mut self, node: usize, entity: &str, mutation: &Mutation) {
        let write = LocalWrite {
            entity: name(entity),
            priority: Priority::Routine,
            payload: mutation.encode().expect("encodable"),
        };
        self.sim.write(node, write).expect("écriture");
    }
}

fn ids(sim: &Simulation, node: usize) -> Vec<OpId> {
    let mut ids: Vec<OpId> = sim
        .engine(node)
        .expect("nœud")
        .store()
        .sync_keys(None, usize::MAX)
        .expect("lecture")
        .iter()
        .map(|key| key.id)
        .collect();
    ids.sort();
    ids
}

/// Livraison complète : chaque nœud de `to` reçoit, dans l'ordre des HLC, toutes les
/// opérations de chaque nœud de `from`, par son premier lien. Le moteur n'a pas encore de
/// réconciliation au `LinkUp` (tranche 6) : sans elle, rien ne rattrape une écriture manquée.
fn deliver(
    sim: &mut Simulation,
    from: &[usize],
    to: &[usize],
    budget: usize,
) -> Result<(), String> {
    for &target in to {
        for &source in from.iter().filter(|&&source| source != target) {
            let engine = sim.engine(source).ok_or("nœud")?;
            let store = engine.store();
            let mut frames = Vec::new();
            for key in store
                .sync_keys(None, usize::MAX)
                .map_err(|e| e.to_string())?
            {
                let op = store
                    .get(&key.id)
                    .map_err(|e| e.to_string())?
                    .ok_or("opération")?;
                frames.push(
                    encode_envelope_frame(&op.to_envelope(), budget).map_err(|e| e.to_string())?,
                );
            }
            for frame in frames {
                sim.inject(target, LinkId(0), mx_core::NodeId([0; 32]), frame)
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    sim.run_until_idle().map_err(|e| e.to_string())
}

fn last(sim: &Simulation, node: usize, entity: &str) -> Option<Vec<u8>> {
    let wanted = name(entity);
    sim.published(node)
        .iter()
        .rfind(|update| update.entity == wanted)
        .map(|update| update.value.clone())
}

struct Scenario {
    seed: u64,
    nodes: usize,
    loss: u16,
    max_drift: u64,
    config: EngineConfig,
}

impl Scenario {
    fn new(seed: u64) -> Self {
        Self {
            seed,
            nodes: 3 + usize::try_from(seed % 3).expect("petit"),
            loss: 0,
            max_drift: 0,
            config: EngineConfig::default(),
        }
    }

    fn lossy(mut self) -> Self {
        self.loss = 100 + 10 * u16::try_from(self.seed % 21).expect("petit");
        self
    }

    fn drifting(mut self, max_drift: u64) -> Self {
        self.max_drift = max_drift;
        self
    }
}

struct Outcome {
    lost: usize,
}

/// Côté A : nœuds `0..split`, côté B : nœuds `split..nodes`. A écrit en deux temps (le nœud 1
/// retire ce que le nœud 0 a ajouté, après l'avoir reçu), B écrit en entier plus tard.
fn run(scenario: &Scenario) -> Result<Outcome, String> {
    let seed = scenario.seed;
    let nodes = scenario.nodes;
    let split = nodes / 2 + 1;
    let (a0, a1, b) = (0, 1, nodes - 1);
    let side_a: Vec<usize> = (0..split).collect();
    let side_b: Vec<usize> = (split..nodes).collect();
    let budget = scenario.config.frame_budget.0;
    let mut sim =
        Simulation::with_config(seed, nodes, scenario.config).map_err(|e| e.to_string())?;
    let params = link(scenario.loss);
    for side in [0..split, split..nodes] {
        for x in side.clone() {
            for y in side.clone().filter(|y| *y > x) {
                sim.connect(x, y, params).map_err(|e| e.to_string())?;
            }
        }
    }

    let mut rng = SplitMix64::new(seed ^ 0xD71F);
    let span = scenario.max_drift.saturating_mul(2).saturating_add(1);
    let offsets: Vec<i64> = (0..nodes)
        .map(|_| {
            if scenario.max_drift == 0 {
                0
            } else {
                i64::try_from(rng.next_u64() % span).expect("petit")
                    - i64::try_from(scenario.max_drift).expect("petit")
            }
        })
        .collect();
    let gap = 20_000 + 4 * scenario.max_drift;
    let mut w = Writer {
        sim: &mut sim,
        offsets,
        gap,
        phase: 0,
    };

    w.at(1, a0);
    for element in ["x", "y", "z"] {
        w.put(a0, SET, &Mutation::Add(bytes(element)));
    }
    w.put(
        a0,
        MAP,
        &Mutation::Put {
            key: bytes("k1"),
            value: bytes("v1"),
        },
    );
    w.put(
        a0,
        MAP,
        &Mutation::Put {
            key: bytes("k2"),
            value: bytes("a2"),
        },
    );
    for (key, element) in [("k1", "e1"), ("k1", "e2"), ("k3", "e5"), ("k4", "f1")] {
        w.put(
            a0,
            MAPSET,
            &Mutation::AddTo {
                key: bytes(key),
                element: bytes(element),
            },
        );
    }
    w.put(a0, REGISTER, &Mutation::Set(bytes("1")));
    w.put(a0, REGISTER, &Mutation::Set(bytes("2")));
    w.sim.run_until_idle().map_err(|e| e.to_string())?;
    deliver(w.sim, &side_a, &side_a, budget)?;
    if ids(w.sim, a0) != ids(w.sim, a1) {
        return Err("précondition : le nœud 1 n'a pas reçu les écritures du nœud 0".into());
    }

    w.at(2, a1);
    w.put(a1, SET, &Mutation::Remove(bytes("y")));
    w.put(a1, SET, &Mutation::Remove(bytes("x")));
    w.put(a1, MAP, &Mutation::RemoveKey { key: bytes("k1") });
    w.put(
        a1,
        MAPSET,
        &Mutation::DropFrom {
            key: bytes("k1"),
            element: bytes("e2"),
        },
    );
    w.put(a1, MAPSET, &Mutation::RemoveKey { key: bytes("k3") });
    w.put(a1, REGISTER, &Mutation::Set(bytes("3")));
    w.sim.run_until_idle().map_err(|e| e.to_string())?;
    deliver(w.sim, &side_a, &side_a, budget)?;

    w.at(3, b);
    for element in ["x", "w", "v"] {
        w.put(b, SET, &Mutation::Add(bytes(element)));
    }
    w.put(b, SET, &Mutation::Remove(bytes("v")));
    w.put(
        b,
        MAP,
        &Mutation::Put {
            key: bytes("k1"),
            value: bytes("vB"),
        },
    );
    w.put(
        b,
        MAP,
        &Mutation::Put {
            key: bytes("k2"),
            value: bytes("b2"),
        },
    );
    for (key, element) in [("k1", "e2"), ("k1", "e3")] {
        w.put(
            b,
            MAPSET,
            &Mutation::AddTo {
                key: bytes(key),
                element: bytes(element),
            },
        );
    }
    w.put(b, MAPSET, &Mutation::RemoveKey { key: bytes("k4") });
    w.put(b, REGISTER, &Mutation::Set(bytes("9")));
    w.sim.run_until_idle().map_err(|e| e.to_string())?;

    for x in 0..split {
        for y in split..nodes {
            sim.connect(x, y, params).map_err(|e| e.to_string())?;
        }
    }
    sim.run_until_idle().map_err(|e| e.to_string())?;
    deliver(&mut sim, &side_b, &side_b, budget)?;
    deliver(&mut sim, &side_a, &side_b, budget)?;
    deliver(&mut sim, &side_b, &side_a, budget)?;

    let reference = ids(&sim, 0);
    for node in 1..nodes {
        if ids(&sim, node) != reference {
            return Err(format!(
                "livraison incomplète : le nœud {node} détient {} opérations, le nœud 0 {}",
                ids(&sim, node).len(),
                reference.len()
            ));
        }
    }
    let expected = [
        (REGISTER, bytes("9")),
        (SET, set_of(&["w", "x", "z"])),
        (
            MAP,
            encoded(vec![entry("k1", blob("vB")), entry("k2", blob("b2"))]),
        ),
        (
            MAPSET,
            encoded(vec![
                entry("k1", Value::Array(vec![blob("e1"), blob("e2"), blob("e3")])),
                entry("k4", Value::Array(vec![blob("f1")])),
            ]),
        ),
    ];
    for node in 0..nodes {
        for (entity, want) in &expected {
            let got = last(&sim, node, entity);
            if got.as_ref() != Some(want) {
                return Err(format!(
                    "le nœud {node} publie {got:?} pour {entity}, attendu {want:?}"
                ));
            }
        }
    }
    let lost = sim
        .trace()
        .iter()
        .filter(|entry| matches!(entry, TraceEntry::Lost { .. }))
        .count();
    Ok(Outcome { lost })
}

fn seeds() -> Vec<u64> {
    match std::env::var("SEED").ok().and_then(|s| s.parse().ok()) {
        Some(seed) => vec![seed],
        None => (1..=SEEDS).collect(),
    }
}

fn sweep(build: impl Fn(u64) -> Scenario) -> usize {
    let mut lost = 0;
    for seed in seeds() {
        let scenario = build(seed);
        match run(&scenario) {
            Ok(outcome) => lost += outcome.lost,
            Err(message) => panic!(
                "graine {seed} ({} nœuds, perte {} pour mille, dérive {} ms) : {message}",
                scenario.nodes, scenario.loss, scenario.max_drift
            ),
        }
    }
    lost
}

#[test]
fn partition_then_reconnection_converges_on_add_wins_state_on_30_seeds() {
    sweep(Scenario::new);
}

#[test]
fn partition_then_reconnection_converges_with_10_to_30_percent_loss_and_default_retries() {
    let lost = sweep(|seed| Scenario::new(seed).lossy());
    assert!(lost > 0, "aucune perte : le scénario est vide");
}

#[test]
fn partition_then_reconnection_converges_with_clock_drift_within_the_pull_cap() {
    sweep(|seed| Scenario::new(seed).drifting(PULL_CAP_MS));
}

#[test]
fn partition_then_reconnection_converges_with_loss_and_clock_drift_together() {
    sweep(|seed| Scenario::new(seed).lossy().drifting(PULL_CAP_MS));
}

#[test]
fn partition_then_reconnection_converges_with_drift_far_beyond_the_pull_cap() {
    sweep(|seed| Scenario::new(seed).drifting(3_600_000));
}

#[test]
fn partition_then_reconnection_converges_with_the_class_0_profile_on_30_seeds() {
    sweep(|seed| Scenario {
        config: EngineConfig::class_0(),
        ..Scenario::new(seed)
    });
}
