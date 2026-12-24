use std::collections::BTreeSet;

use mx_core::{DataClass, EntityName, Millis, OpId};
use mx_crdt::{Mutation, MutationError};
use mx_engine::{EngineConfig, EngineError};
use mx_ports::{LocalWrite, Store};
use mx_transport_sim::{Random, SplitMix64};

use super::{global, Event, Label, LinkSpec, RunError, Scenario};
use crate::{SimError, SimLinkId, Simulation, SimulationSetup, TraceEntry};

/// Mesures d'un nœud, tirées du journal et de la trace.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NodeOutcome {
    pub name: Label,
    /// Opérations du journal du nœud en fin d'exécution.
    pub operations: usize,
    /// Octets des trames que ses liens ont acceptées en émission.
    pub sent_bytes: u64,
    /// Octets des trames qui lui ont été remises.
    pub delivered_bytes: u64,
    /// Trames qu'il a émises et que le canal a perdues.
    pub lost: u64,
    /// Trames qu'il a émises et que la file de service du lien a refusées.
    pub dropped: u64,
}

/// Résultat d'une exécution : des mesures, pas un verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Outcome {
    pub seed: u64,
    /// Instant de la dernière réunion (dernier `restore`) ; sans `restore`, celui du dernier
    /// événement ; 0 sans événement.
    pub reunion: Millis,
    /// Premier instant de mesure, après le dernier événement, où les journaux et les états
    /// publiés de tous les nœuds sont égaux, compté depuis la réunion. `None` : jamais avant
    /// la fin de la durée.
    pub t_converge: Option<Millis>,
    /// En fin de durée, tous les journaux contiennent les mêmes opérations.
    pub identical_journals: bool,
    /// En fin de durée, tous les nœuds publient le même état pour chaque entité écrite.
    pub identical_states: bool,
    pub nodes: Vec<NodeOutcome>,
}

impl Outcome {
    /// Journaux et états publiés égaux sur tous les nœuds en fin de durée.
    #[must_use]
    pub fn converged(&self) -> bool {
        self.identical_journals && self.identical_states
    }
}

/// Une exécution : ses mesures et la simulation finie, dont la trace permet de comparer deux
/// exécutions de la même graine.
#[derive(Debug)]
#[non_exhaustive]
pub struct Run {
    pub outcome: Outcome,
    pub simulation: Simulation,
}

enum Step<'a> {
    Cut(SimLinkId),
    Restore(SimLinkId, usize, &'a LinkSpec),
    Write(usize, LocalWrite),
}

fn store_error(error: mx_ports::StoreError) -> SimError {
    SimError::Engine(EngineError::Store(error))
}

fn burst_seed(seed: u64, link: usize, backward: bool) -> u64 {
    let lane = u64::try_from(link)
        .unwrap_or(u64::MAX)
        .saturating_mul(2)
        .saturating_add(u64::from(backward))
        .saturating_add(1);
    SplitMix64::new(seed ^ lane.wrapping_mul(0x9e37_79b9_7f4a_7c15)).next_u64()
}

fn payload(entity: &EntityName, len: usize, round: u32) -> Result<Vec<u8>, MutationError> {
    let byte = u8::try_from(round % 256).unwrap_or(0);
    let bytes = vec![byte; len];
    if entity.class() == DataClass::State {
        return Mutation::Set(bytes).encode();
    }
    Ok(bytes)
}

impl Scenario {
    fn base_config(&self) -> EngineConfig {
        let mut config = EngineConfig::default();
        self.engine.apply(&mut config);
        config
    }

    fn steps(&self, ids: &[SimLinkId]) -> Result<Vec<(Millis, Step<'_>)>, MutationError> {
        // `parse` garantit que chaque lien d'un événement est déclaré : `get` ne rend jamais `None`.
        let mut steps = Vec::new();
        for event in &self.events {
            match event {
                Event::Cut { at, link } => {
                    if let Some(&id) = ids.get(*link) {
                        steps.push((*at, Step::Cut(id)));
                    }
                }
                Event::Restore { at, link } => {
                    if let (Some(&id), Some(spec)) = (ids.get(*link), self.links.get(*link)) {
                        steps.push((*at, Step::Restore(id, *link, spec)));
                    }
                }
                Event::Write {
                    at,
                    node,
                    entity,
                    priority,
                    payload_len,
                    count,
                    every,
                } => {
                    for round in 0..*count {
                        let offset = every.0.saturating_mul(u64::from(round));
                        let write = LocalWrite {
                            entity: entity.clone(),
                            priority: *priority,
                            payload: payload(entity, *payload_len, round)?,
                        };
                        steps.push((
                            Millis(at.0.saturating_add(offset)),
                            Step::Write(*node, write),
                        ));
                    }
                }
            }
        }
        steps.sort_by_key(|(at, _)| *at);
        Ok(steps)
    }

    fn written_entities(&self) -> BTreeSet<EntityName> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Write { entity, .. } => Some(entity.clone()),
                _ => None,
            })
            .collect()
    }

    /// Exécute le scénario pour `seed` : clés, aléa de la perte et rafales en dérivent, rien
    /// d'autre ne varie. Le moteur ne réconcilie qu'au `Tick` périodique de l'hôte, toutes les
    /// `sync_period` de chaque nœud qui a un lien actif (30 s par défaut) ; une écriture donne
    /// aussi un `Tick` au nœud qui écrit.
    ///
    /// Le résultat est une mesure : `Ok` ne dit pas que les nœuds ont convergé, lire
    /// [`Outcome::converged`] et [`Outcome::t_converge`].
    ///
    /// # Errors
    ///
    /// [`RunError::Sim`] si le simulateur refuse la construction ou une étape : moteur en erreur
    /// (écriture refusée, par exemple une entité `state` dont le type n'est pas un registre),
    /// nœud en veille à l'instant d'une écriture ou d'un rétablissement ; [`RunError::Mutation`]
    /// si le contenu d'une écriture `state` ne s'encode pas.
    pub fn run(&self, seed: u64) -> Result<Run, RunError> {
        let mut setup = SimulationSetup::new(seed, self.nodes.len(), self.administrators)
            .with_engine_config(self.base_config())
            .with_fail_closed(self.fail_closed);
        for (index, node) in self.nodes.iter().enumerate() {
            if let Some(settings) = node.engine {
                let mut config = self.base_config();
                settings.apply(&mut config);
                setup = setup.with_node_engine_config(index, config);
            }
            setup = setup.with_node_clock(index, node.clock.clone());
        }
        let mut sim = Simulation::from_setup(setup)?.with_periodic_reconciliation();
        let mut ids: Vec<SimLinkId> = Vec::with_capacity(self.links.len());
        for (index, link) in self.links.iter().enumerate() {
            ids.push(sim.connect_with_profiles(
                link.a,
                link.b,
                link.params,
                link.forward.profile(burst_seed(seed, index, false)),
                link.backward.profile(burst_seed(seed, index, true)),
            )?);
        }
        let steps = self.steps(&ids)?;
        let mut last = Millis(0);
        let mut reunion = None;
        for (at, step) in steps {
            sim.run_until(global(at))?;
            last = at;
            match step {
                Step::Cut(id) => sim.disconnect_link(id)?,
                Step::Restore(id, link, spec) => {
                    reunion = Some(at);
                    sim.reconnect_link_with_profiles(
                        id,
                        spec.params,
                        spec.forward.profile(burst_seed(seed, link, false)),
                        spec.backward.profile(burst_seed(seed, link, true)),
                    )?;
                }
                Step::Write(node, write) => sim.write(node, write)?,
            }
        }
        let reunion = reunion.unwrap_or(last);
        let entities = self.written_entities();
        let mut t_converge = None;
        let remaining = self.duration.0.saturating_sub(last.0);
        for round in 0..=remaining / self.probe.0 {
            let at = Millis(last.0.saturating_add(round.saturating_mul(self.probe.0)));
            sim.run_until(global(at))?;
            let (journals, states) = agreement(&sim, self.nodes.len(), &entities)?;
            if journals && states {
                t_converge = Some(Millis(at.0.saturating_sub(reunion.0)));
                break;
            }
        }
        sim.run_until(global(self.duration))?;
        let (identical_journals, identical_states) = agreement(&sim, self.nodes.len(), &entities)?;
        let nodes = self.node_outcomes(&sim)?;
        Ok(Run {
            outcome: Outcome {
                seed,
                reunion,
                t_converge,
                identical_journals,
                identical_states,
                nodes,
            },
            simulation: sim,
        })
    }

    fn node_outcomes(&self, sim: &Simulation) -> Result<Vec<NodeOutcome>, SimError> {
        let mut nodes: Vec<NodeOutcome> = Vec::with_capacity(self.nodes.len());
        for (index, node) in self.nodes.iter().enumerate() {
            nodes.push(NodeOutcome {
                name: node.name.clone(),
                operations: journal(sim, index)?.len(),
                sent_bytes: 0,
                delivered_bytes: 0,
                lost: 0,
                dropped: 0,
            });
        }
        for entry in sim.trace() {
            match entry {
                TraceEntry::Sent { node, len, .. } => {
                    if let Some(held) = nodes.get_mut(*node) {
                        held.sent_bytes = held.sent_bytes.saturating_add(bytes(*len));
                    }
                }
                TraceEntry::Delivered { node, len, .. } => {
                    if let Some(held) = nodes.get_mut(*node) {
                        held.delivered_bytes = held.delivered_bytes.saturating_add(bytes(*len));
                    }
                }
                TraceEntry::Lost { node, .. } => {
                    if let Some(held) = nodes.get_mut(*node) {
                        held.lost = held.lost.saturating_add(1);
                    }
                }
                TraceEntry::Dropped { node, .. } => {
                    if let Some(held) = nodes.get_mut(*node) {
                        held.dropped = held.dropped.saturating_add(1);
                    }
                }
                _ => {}
            }
        }
        Ok(nodes)
    }
}

fn bytes(len: usize) -> u64 {
    u64::try_from(len).unwrap_or(u64::MAX)
}

fn journal(sim: &Simulation, node: usize) -> Result<Vec<OpId>, SimError> {
    let engine = sim.engine(node).ok_or(SimError::NoSuchNode(node))?;
    let mut ids: Vec<OpId> = engine
        .store()
        .sync_keys(None, usize::MAX)
        .map_err(store_error)?
        .iter()
        .map(|key| key.id)
        .collect();
    ids.sort();
    Ok(ids)
}

fn agreement(
    sim: &Simulation,
    count: usize,
    entities: &BTreeSet<EntityName>,
) -> Result<(bool, bool), SimError> {
    let first = journal(sim, 0)?;
    let mut journals = true;
    for node in 1..count {
        journals &= journal(sim, node)? == first;
    }
    let states = entities.iter().all(|entity| {
        let reference = sim.published_state(0, entity);
        (1..count).all(|node| sim.published_state(node, entity) == reference)
    });
    Ok((journals, states))
}
