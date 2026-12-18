//! Courbe de croissance : état matérialisé et journal, rapportés aux éléments vivants et au
//! nombre d'opérations. 3 nœuds sans liens, écritures concurrentes, livraison complète par
//! injection dans `mx-sim` à chaque point de mesure.
//!
//! Marqueurs : `EntityState` n'expose pas sa taille. On reconstruit l'état d'une entité depuis le
//! journal (comme `Merged::load`) et on compte les `OpId(` du rendu `Debug` : un `OpId` par ajout
//! ou retrait que l'état retient. C'est un compte, pas des octets (voir docs/RESULTATS.md).

use std::collections::{BTreeMap, BTreeSet};

use mx_core::{EntityName, Hlc, OpId, Priority, UnixMillis, Value};
use mx_crdt::{Causality, EntityState, Entry, Mutation};
use mx_engine::{encode_envelope_frame, EngineConfig, LinkId};
use mx_ports::{LocalWrite, Store, StoreError};
use mx_sim::Simulation;
use mx_transport_sim::{Random, SplitMix64};

use crate::stats::{count, line};

pub(crate) const NODES: usize = 3;
pub(crate) const OPS: usize = 1_000;
pub(crate) const STEP: usize = 100;
const UNIVERSE: u64 = 32;
/// Budget d'encodage des trames injectées : une opération à 3 parents (253 o) dépasse les 200 o
/// du budget par défaut, que le moteur contourne en émettant la forme compressée.
const INJECTION_BUDGET: usize = 1_000;

pub(crate) const TYPES: [&str; 4] = ["lww", "set", "map", "mapset"];
const NAMES: [[&str; 2]; 4] = [
    ["/t1/c42/state/track/r1", "/t1/c42/state/track/r2"],
    ["/t1/c42/state/set-crew/s1", "/t1/c42/state/set-crew/s2"],
    ["/t1/c42/state/map-tags/m1", "/t1/c42/state/map-tags/m2"],
    [
        "/t1/c42/state/mapset-tags/ms1",
        "/t1/c42/state/mapset-tags/ms2",
    ],
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Workload {
    /// Univers borné : les mêmes 32 éléments ou clés sont ajoutés et retirés sans cesse.
    Churn,
    /// Éléments toujours nouveaux : 2 mutations sur 3 ajoutent, 1 sur 3 retire un ancien.
    Growing,
}

impl Workload {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Churn => "roulement",
            Self::Growing => "croissant",
        }
    }
}

fn name(text: &str) -> EntityName {
    text.parse().expect("nom conforme")
}

fn element(index: u64) -> Vec<u8> {
    format!("{index:06}").into_bytes()
}

struct Journal<'a, S>(&'a S);

impl<S: Store> Causality for Journal<'_, S> {
    type Error = StoreError;

    fn parents(&self, id: &OpId) -> Result<Option<Vec<OpId>>, StoreError> {
        Ok(self.0.get(id)?.map(|op| op.op().parents().to_vec()))
    }
}

struct Generator {
    rng: SplitMix64,
    workload: Workload,
    fresh: u64,
    written: Vec<u64>,
}

impl Generator {
    fn below(&mut self, bound: u64) -> u64 {
        self.rng.next_u64() % bound
    }

    /// Un élément pour la clé d'une mutation : réutilisé (roulement) ou nouveau (croissant).
    fn pick(&mut self, remove: bool) -> Vec<u8> {
        match self.workload {
            Workload::Churn => element(self.below(UNIVERSE)),
            Workload::Growing if remove && !self.written.is_empty() => {
                let at = self.below(u64::try_from(self.written.len()).unwrap_or(1));
                element(self.written[usize::try_from(at).unwrap_or(0)])
            }
            Workload::Growing => {
                self.fresh += 1;
                self.written.push(self.fresh);
                element(self.fresh)
            }
        }
    }

    fn mutation(&mut self, kind: usize) -> Mutation {
        let remove = match self.workload {
            Workload::Churn => self.below(10) < 4,
            Workload::Growing => self.below(3) == 0,
        };
        match kind {
            0 => Mutation::Set(element(self.rng.next_u64() % 1_000_000)),
            1 if remove => Mutation::Remove(self.pick(true)),
            1 => Mutation::Add(self.pick(false)),
            2 if remove => Mutation::RemoveKey {
                key: self.pick(true),
            },
            2 => Mutation::Put {
                key: self.pick(false),
                value: element(self.rng.next_u64() % 1_000_000),
            },
            _ => {
                let key = element(self.below(8));
                match self.below(10) {
                    0..=1 => Mutation::RemoveKey { key },
                    2..=4 if self.workload == Workload::Churn || !self.written.is_empty() => {
                        Mutation::DropFrom {
                            key,
                            element: self.pick(true),
                        }
                    }
                    _ => Mutation::AddTo {
                        key,
                        element: self.pick(false),
                    },
                }
            }
        }
    }
}

/// Livraison complète : chaque nœud reçoit, dans l'ordre des HLC, ce qu'il lui manque.
fn deliver(sim: &mut Simulation, budget: usize) -> Result<(), String> {
    let mut union: BTreeMap<(Hlc, OpId), usize> = BTreeMap::new();
    let mut held: Vec<BTreeSet<OpId>> = Vec::new();
    for node in 0..NODES {
        let engine = sim.engine(node).ok_or("nœud")?;
        let keys = engine
            .store()
            .sync_keys(None, usize::MAX)
            .map_err(|e| e.to_string())?;
        held.push(keys.iter().map(|k| k.id).collect());
        for key in keys {
            union.entry((key.hlc, key.id)).or_insert(node);
        }
    }
    let mut frames = Vec::new();
    for (target, have) in held.iter().enumerate() {
        for ((_, id), source) in &union {
            if have.contains(id) {
                continue;
            }
            let op = sim
                .engine(*source)
                .ok_or("nœud")?
                .store()
                .get(id)
                .map_err(|e| e.to_string())?
                .ok_or("opération")?;
            frames.push((
                target,
                encode_envelope_frame(&op.to_envelope(), budget).map_err(|e| e.to_string())?,
            ));
        }
    }
    for (target, frame) in frames {
        sim.inject(target, LinkId(0), frame)
            .map_err(|e| e.to_string())?;
    }
    sim.run_until_idle().map_err(|e| e.to_string())
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Row {
    pub(crate) live: f64,
    pub(crate) published: f64,
    pub(crate) markers: f64,
    pub(crate) journal_ops: f64,
    pub(crate) journal_bytes: f64,
    pub(crate) payload_bytes: f64,
}

fn live(kind: usize, value: &[u8]) -> Result<usize, String> {
    if kind == 0 {
        return Ok(1);
    }
    let Value::Array(items) = Value::decode(value).map_err(|e| e.to_string())? else {
        return Err("tableau attendu".into());
    };
    Ok(match kind {
        3 => items
            .iter()
            .map(|entry| match entry {
                Value::Array(pair) => match pair.get(1) {
                    Some(Value::Array(elements)) => elements.len(),
                    _ => 0,
                },
                _ => 0,
            })
            .sum(),
        _ => items.len(),
    })
}

/// Mesure à l'instant `ops` : une ligne par type, sur le nœud 0 après livraison complète.
fn measure(sim: &Simulation) -> Result<[Row; 4], String> {
    let engine = sim.engine(0).ok_or("nœud")?;
    let keys = engine
        .store()
        .sync_keys(None, usize::MAX)
        .map_err(|e| e.to_string())?;
    let mut by_entity: BTreeMap<EntityName, Vec<mx_core::VerifiedOp>> = BTreeMap::new();
    for key in keys {
        let op = engine
            .store()
            .get(&key.id)
            .map_err(|e| e.to_string())?
            .ok_or("opération")?;
        by_entity.entry(op.op().id().clone()).or_default().push(op);
    }
    let dag = Journal(engine.store());
    let mut rows = [Row::default(); 4];
    for (kind, names) in NAMES.iter().enumerate() {
        for text in names {
            let entity = name(text);
            let ops = by_entity.get(&entity).map_or(&[][..], Vec::as_slice);
            let row = rows.get_mut(kind).ok_or("type")?;
            row.journal_ops += count(ops.len());
            for op in ops {
                row.journal_bytes += count(op.to_envelope().encode().len());
                row.payload_bytes += count(op.op().payload().len());
            }
            let state = EntityState::rebuild(&entity, ops.iter().map(Entry::of), &dag)
                .map_err(|e| format!("{e:?}"))?;
            row.markers += count(format!("{state:?}").matches("OpId(").count());
            let Some(snapshot) = state.snapshot() else {
                continue;
            };
            let published = sim
                .published(0)
                .iter()
                .rfind(|update| update.entity == entity)
                .map(|update| &update.value);
            if published != Some(&snapshot.value) {
                return Err(format!(
                    "{text} : l'état publié diffère de l'état reconstruit"
                ));
            }
            row.published += count(snapshot.value.len());
            row.live += count(live(kind, &snapshot.value)?);
        }
    }
    Ok(rows)
}

/// Une graine : `OPS / STEP` points de mesure, dans l'ordre.
pub(crate) fn run(workload: Workload, seed: u64) -> Result<Vec<[Row; 4]>, String> {
    let config = EngineConfig::default();
    let budget = INJECTION_BUDGET;
    let mut sim = Simulation::with_config(seed, NODES, config).map_err(|e| e.to_string())?;
    let mut generator = Generator {
        rng: SplitMix64::new(seed ^ 0xC4D7 ^ u64::from(workload == Workload::Growing)),
        workload,
        fresh: 0,
        written: Vec::new(),
    };
    let mut points = Vec::new();
    for done in 1..=OPS {
        let node = usize::try_from(generator.below(u64::try_from(NODES).unwrap_or(1)))
            .map_err(|e| e.to_string())?;
        let which = usize::try_from(generator.below(8)).map_err(|e| e.to_string())?;
        let (kind, copy) = (which / 2, which % 2);
        let mutation = generator.mutation(kind);
        let entity = name(NAMES[kind][copy]);
        sim.write(
            node,
            LocalWrite {
                entity,
                priority: Priority::Routine,
                payload: mutation.encode().map_err(|e| e.to_string())?,
            },
        )
        .map_err(|e| e.to_string())?;
        if done % STEP == 0 {
            sim.run_until_idle().map_err(|e| e.to_string())?;
            deliver(&mut sim, budget)?;
            points.push(measure(&sim)?);
            let now = sim.now();
            sim.run_until(UnixMillis(now.0 + 1_000))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(points)
}

pub(crate) fn report(workload: Workload, seeds: u64) -> Result<(), String> {
    let mut runs = Vec::new();
    for seed in 1..=seeds {
        runs.push(run(workload, seed)?);
    }
    println!(
        "\n## Croissance ({}) : {NODES} nœuds, 8 entités, {OPS} opérations, {seeds} graines\n",
        workload.name()
    );
    for (kind, ty) in TYPES.iter().enumerate() {
        for point in 0..OPS / STEP {
            let ops = (point + 1) * STEP;
            let pick = |f: fn(&Row) -> f64| -> Vec<f64> {
                runs.iter()
                    .filter_map(|run| run.get(point)?.get(kind).map(f))
                    .collect()
            };
            let label = |metric: &str| format!("{} {ty} N={ops:04} {metric}", workload.name());
            line(&label("vivants"), "él", &pick(|r| r.live));
            line(&label("état publié"), "o", &pick(|r| r.published));
            line(&label("marqueurs retenus"), "ids", &pick(|r| r.markers));
            line(
                &label("journal opérations"),
                "ops",
                &pick(|r| r.journal_ops),
            );
            line(
                &label("journal enveloppes"),
                "o",
                &pick(|r| r.journal_bytes),
            );
            line(&label("journal contenus"), "o", &pick(|r| r.payload_bytes));
            let ratio = |num: fn(&Row) -> f64, den: fn(&Row) -> f64| -> Vec<f64> {
                runs.iter()
                    .filter_map(|run| {
                        let row = run.get(point)?.get(kind)?;
                        (den(row) > 0.0).then(|| num(row) / den(row))
                    })
                    .collect()
            };
            line(
                &label("marqueurs par vivant"),
                "ids/él",
                &ratio(|r| r.markers, |r| r.live),
            );
            line(
                &label("journal o par opération"),
                "o/op",
                &ratio(|r| r.journal_bytes, |r| r.journal_ops),
            );
            line(
                &label("journal o par vivant"),
                "o/él",
                &ratio(|r| r.journal_bytes, |r| r.live),
            );
        }
    }
    Ok(())
}
