use std::collections::{BTreeMap, BTreeSet};

use mx_core::{DataClass, EntityName, Hlc, Millis, Priority, PublicKey};
use mx_crdt::{Mutation, MutationError};
use mx_custody::{RetransmitConfig, RetransmitSeed};
use mx_engine::EngineConfig;
use mx_metrics::Energy;
use mx_ports::LocalWrite;
use mx_transport_sim::{Random, SplitMix64};

use super::{global, Event, Label, LinkSpec, RunError, Scenario};
use crate::convergence::{identical_among, journal, JournalProbe};
use crate::observe::Mark;
use crate::{preload, SimError, SimLinkId, Simulation, SimulationSetup, WireCounts, THEATRE};

/// Mesures d'un nœud, tirées du journal et de la trace.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NodeOutcome {
    pub name: Label,
    /// Opérations du journal du nœud en fin d'exécution.
    pub operations: usize,
    /// Sort des trames qu'il a émises, tel que le simulateur le compte.
    pub counts: WireCounts,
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
    /// publiés des nœuds ni perdus ni révoqués sont égaux, compté depuis la réunion. `None` :
    /// pas d'accord à une sonde avant la fin de la durée.
    pub t_converge: Option<Millis>,
    /// En fin de durée, les journaux des nœuds ni perdus ni révoqués contiennent les mêmes
    /// opérations, hors celles d'un nœud révoqué postérieures à son horizon.
    pub identical_journals: bool,
    /// En fin de durée, ces nœuds publient le même état pour chaque entité écrite.
    pub identical_states: bool,
    pub nodes: Vec<NodeOutcome>,
    /// Compteurs au premier accord (à la sonde près), `None` sans accord : ce que la
    /// convergence a coûté, sans la réconciliation périodique qui continue ensuite.
    pub at_convergence: Option<AtConvergence>,
}

/// Compteurs de tous les nœuds, dans l'ordre des nœuds du scénario, à un instant de sonde.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AtConvergence {
    pub counts: Vec<WireCounts>,
    pub energy: Vec<Energy>,
}

impl Outcome {
    /// Journaux et états publiés égaux en fin de durée, au sens des deux champs.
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
    Cut(usize, SimLinkId),
    Restore(SimLinkId, usize, &'a LinkSpec),
    Write(usize, LocalWrite),
    Lose(Vec<(usize, SimLinkId)>),
}

/// Les nœuds entre lesquels la convergence se juge, et les horizons des nœuds révoqués.
struct Witnesses {
    nodes: Vec<usize>,
    horizons: Vec<(PublicKey, Hlc)>,
    /// Aucun nœud perdu ni révoqué : la sonde qui ne recompare pas des journaux inchangés suffit.
    everyone: bool,
}

/// Dernier HLC de la milliseconde `at` de la simulation.
fn horizon_at(at: Millis) -> Hlc {
    Hlc::from_raw((global(at).0 << 16) | 0xffff)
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
    let [byte, ..] = round.to_le_bytes();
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

    fn steps(
        &self,
        sim: &Simulation,
        ids: &[SimLinkId],
    ) -> Result<Vec<(Millis, Step<'_>)>, RunError> {
        let mut steps = Vec::new();
        for event in &self.events {
            match event {
                Event::Cut { at, link } => {
                    let id = ids.get(*link).copied().ok_or(RunError::NoSuchLink(*link))?;
                    steps.push((*at, Step::Cut(*link, id)));
                }
                Event::Restore { at, link } => {
                    let id = ids.get(*link).copied().ok_or(RunError::NoSuchLink(*link))?;
                    let spec = self.links.get(*link).ok_or(RunError::NoSuchLink(*link))?;
                    steps.push((*at, Step::Restore(id, *link, spec)));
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
                Event::Lose { at, node } => {
                    let links = self
                        .links
                        .iter()
                        .zip(ids)
                        .enumerate()
                        .filter(|(_, (spec, _))| spec.a == *node || spec.b == *node)
                        .map(|(index, (_, id))| (index, *id))
                        .collect();
                    steps.push((*at, Step::Lose(links)));
                }
                Event::Revoke {
                    at,
                    writer,
                    target,
                    horizon,
                } => {
                    let key = sim.key(*target).ok_or(SimError::NoSuchNode(*target))?;
                    let (entity, payload) =
                        mx_registry::revocation(THEATRE, &key, horizon_at(*horizon))
                            .map_err(SimError::from)?;
                    let write = LocalWrite {
                        entity,
                        priority: Priority::Flash,
                        payload,
                    };
                    steps.push((*at, Step::Write(*writer, write)));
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

    fn witnesses(&self, sim: &Simulation) -> Result<Witnesses, SimError> {
        let mut excluded = BTreeSet::new();
        let mut horizons = Vec::new();
        for event in &self.events {
            match event {
                Event::Lose { node, .. } => {
                    excluded.insert(*node);
                }
                Event::Revoke {
                    target, horizon, ..
                } => {
                    excluded.insert(*target);
                    let key = sim.key(*target).ok_or(SimError::NoSuchNode(*target))?;
                    horizons.push((key, horizon_at(*horizon)));
                }
                _ => {}
            }
        }
        Ok(Witnesses {
            nodes: (0..self.nodes.len())
                .filter(|node| !excluded.contains(node))
                .collect(),
            horizons,
            everyone: excluded.is_empty(),
        })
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
        self.execute(seed, false)
    }

    pub(super) fn execute(&self, seed: u64, observed: bool) -> Result<Run, RunError> {
        let mut setup = SimulationSetup::new(seed, self.nodes.len(), self.administrators)
            .with_engine_config(self.base_config())
            .with_fail_closed(self.fail_closed)
            .with_reconciler(self.reconciler);
        if let Some(custody) = &self.custody {
            let retransmit = RetransmitConfig::new(
                custody.retransmit_after,
                custody.retransmit_max,
                RetransmitSeed(seed),
            );
            setup = setup.with_custody(&custody.guardians, custody.factor, retransmit);
        }
        let mut origin = Millis(0);
        if let Some(plan) = &self.preload {
            let forged = preload::forge(seed, self.nodes.len(), self.administrators, plan)?;
            origin = Millis(forged.span.0.saturating_add(1));
            for (node, ops) in forged.ops.into_iter().enumerate() {
                setup = setup.with_preloaded(node, ops);
            }
        }
        for (index, node) in self.nodes.iter().enumerate() {
            if let Some(settings) = node.engine {
                let mut config = self.base_config();
                settings.apply(&mut config);
                setup = setup.with_node_engine_config(index, config);
            }
            setup = setup.with_node_clock(index, node.clock.clone());
        }
        let mut sim = Simulation::from_setup(setup)?.with_periodic_reconciliation();
        if observed {
            sim.observe()?;
        }
        sim.run_until(global(origin))?;
        let mut ids: Vec<SimLinkId> = Vec::with_capacity(self.links.len());
        let mut channels = BTreeMap::new();
        for (index, link) in self.links.iter().enumerate() {
            let forward = link.forward.profile(burst_seed(seed, index, false));
            let backward = link.backward.profile(burst_seed(seed, index, true));
            ids.push(match &link.channel {
                Some(name) => {
                    let channel = *channels.entry(name.as_str()).or_insert_with(|| {
                        match self.radios.iter().find(|held| held.name == *name) {
                            Some(held) => sim.add_radio_channel(held.radio, held.hops),
                            None => sim.add_channel(),
                        }
                    });
                    sim.connect_on_channel(channel, link.a, link.b, link.params, forward, backward)?
                }
                None => {
                    sim.connect_with_profiles(link.a, link.b, link.params, forward, backward)?
                }
            });
        }
        let steps = self.steps(&sim, &ids)?;
        let witnesses = self.witnesses(&sim)?;
        let mut down = BTreeSet::new();
        let mut last = origin;
        let mut reunion = None;
        for (at, step) in steps {
            sim.run_until(global(at))?;
            last = at;
            match step {
                Step::Cut(link, id) => {
                    down.insert(link);
                    sim.mark(Mark::Cut { link });
                    sim.disconnect_link(id)?;
                }
                Step::Lose(links) => {
                    for (link, id) in links {
                        if down.insert(link) {
                            sim.mark(Mark::Cut { link });
                            sim.disconnect_link(id)?;
                        }
                    }
                }
                Step::Restore(id, link, spec) => {
                    down.remove(&link);
                    sim.mark(Mark::Restore { link });
                    reunion = Some(at);
                    sim.reconnect_link_with_profiles(
                        id,
                        spec.params,
                        spec.forward.profile(burst_seed(seed, link, false)),
                        spec.backward.profile(burst_seed(seed, link, true)),
                    )?;
                }
                Step::Write(node, write) => {
                    sim.mark(Mark::Write {
                        node,
                        entity: write.entity.clone(),
                        priority: write.priority,
                    });
                    sim.write(node, write)?;
                }
            }
        }
        let reunion = reunion.unwrap_or(last);
        let entities = self.written_entities();
        let mut probe = JournalProbe::default();
        let mut t_converge = None;
        let mut at_convergence = None;
        let mut settled = self.duration;
        let remaining = self.duration.0.saturating_sub(last.0);
        for round in 0..=remaining / self.probe.0 {
            let at = Millis(last.0.saturating_add(round.saturating_mul(self.probe.0)));
            sim.run_until(global(at))?;
            let (journals, states) = agreement(&mut probe, &sim, &entities, &witnesses)?;
            if journals && states {
                t_converge = Some(Millis(at.0.saturating_sub(reunion.0)));
                at_convergence = Some(self.snapshot(&sim)?);
                if let Some(tail) = self.tail {
                    settled = Millis(self.duration.0.min(at.0.saturating_add(tail.0)));
                }
                break;
            }
        }
        sim.run_until(global(settled))?;
        let (identical_journals, identical_states) =
            agreement(&mut probe, &sim, &entities, &witnesses)?;
        let nodes = self.node_outcomes(&sim)?;
        Ok(Run {
            outcome: Outcome {
                seed,
                reunion,
                t_converge,
                identical_journals,
                identical_states,
                nodes,
                at_convergence,
            },
            simulation: sim,
        })
    }

    fn snapshot(&self, sim: &Simulation) -> Result<AtConvergence, SimError> {
        let mut counts = Vec::with_capacity(self.nodes.len());
        let mut energy = Vec::with_capacity(self.nodes.len());
        for index in 0..self.nodes.len() {
            counts.push(sim.node_counts(index).ok_or(SimError::NoSuchNode(index))?);
            energy.push(sim.energy(index).ok_or(SimError::NoSuchNode(index))?);
        }
        Ok(AtConvergence { counts, energy })
    }

    fn node_outcomes(&self, sim: &Simulation) -> Result<Vec<NodeOutcome>, SimError> {
        let mut nodes: Vec<NodeOutcome> = Vec::with_capacity(self.nodes.len());
        for (index, node) in self.nodes.iter().enumerate() {
            nodes.push(NodeOutcome {
                name: node.name.clone(),
                operations: journal(sim, index)?.len(),
                counts: sim.node_counts(index).ok_or(SimError::NoSuchNode(index))?,
            });
        }
        Ok(nodes)
    }
}

fn agreement(
    probe: &mut JournalProbe,
    sim: &Simulation,
    entities: &BTreeSet<EntityName>,
    witnesses: &Witnesses,
) -> Result<(bool, bool), SimError> {
    let journals = if witnesses.everyone {
        probe.identical(sim)?
    } else {
        identical_among(sim, &witnesses.nodes, &witnesses.horizons)?
    };
    let states = entities.iter().all(|entity| {
        let mut published = witnesses
            .nodes
            .iter()
            .map(|&node| sim.published_state(node, entity));
        let reference = published.next();
        published.all(|state| Some(state) == reference)
    });
    Ok((journals, states))
}
