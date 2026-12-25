//! Journaux préchargés : des opérations déjà présentes dans les journaux de deux nœuds au départ,
//! communes ou propres à un seul, sans qu'aucune trame ne les transporte.
//!
//! Les opérations sont écrites par de vrais moteurs d'une simulation à part (même graine, donc
//! mêmes clés), à une milliseconde d'écart, puis relues dans leurs journaux. Chaque opération
//! porte une entité distincte : le journal compte autant d'opérations que d'entités, aucune ne
//! cite une autre (une chaîne de `state` dépendants passe à une opération par `Tick`, L-24).

use std::collections::BTreeSet;

use mx_core::{EntityName, Millis, OpId, Priority, UnixMillis, VerifiedOp};
use mx_crdt::Mutation;
use mx_ports::{LocalWrite, Store};
use mx_transport_sim::{Random, SplitMix64};

use crate::{SimError, Simulation, SimulationSetup, START};

/// Où tombent les opérations propres à un nœud.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Gaps {
    /// Les plus récentes en HLC : le retard d'une coupure.
    Recent,
    /// Tirées au hasard sur toute la durée : des retards isolés.
    Scattered,
    /// Les plus récentes, contiguës, toutes propres à `first` : un seul côté a écrit pendant la
    /// coupure. `Plan::own` est alors le nombre d'opérations que `first` est seul à détenir.
    RecentOneSide,
}

/// Plan d'un journal préchargé sur deux nœuds `first` et `second`. `own` opérations propres à
/// chacun des deux, sauf pour [`Gaps::RecentOneSide`] (à `first` seul).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Plan {
    /// Opérations présentes des deux côtés.
    pub common: usize,
    /// Opérations que chacun des deux nœuds est seul à détenir.
    pub own: usize,
    pub gaps: Gaps,
    pub first: usize,
    pub second: usize,
}

impl Plan {
    /// `common` opérations communes et `own` propres à chacun de `first` et `second`.
    #[must_use]
    pub fn new(common: usize, own: usize, gaps: Gaps, first: usize, second: usize) -> Self {
        Self {
            common,
            own,
            gaps,
            first,
            second,
        }
    }
}

/// Journaux forgés : `ops[nœud]` est le contenu à précharger, `span` l'instant (en ms depuis
/// [`START`]) de la dernière écriture ; la simulation mesurée doit commencer après lui.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Forged {
    pub ops: Vec<Vec<VerifiedOp>>,
    pub span: Millis,
}

fn entity(index: usize) -> Result<(EntityName, bool), SimError> {
    let obs = index.is_multiple_of(5);
    let name = if obs {
        format!("/t1/c42/obs/track/o{index}")
    } else {
        format!("/t1/c42/state/track/s{index}")
    };
    let parsed: EntityName = name
        .parse()
        .map_err(|source| SimError::PreloadEntity { index, source })?;
    Ok((parsed, obs))
}

fn priority(index: usize) -> Priority {
    match index % 50 {
        0 => Priority::Flash,
        1..=9 => Priority::Immediate,
        _ => Priority::Routine,
    }
}

/// Qui détient chaque position : 0 commune, 1 `first` seul, 2 `second` seul.
fn owners(plan: &Plan, seed: u64) -> Vec<u8> {
    let sides = if plan.gaps == Gaps::RecentOneSide {
        1
    } else {
        2
    };
    let own = sides * plan.own;
    let total = plan.common + own;
    let mut owner = vec![0_u8; total];
    let mut rng = SplitMix64::new(seed ^ 0x005e_ed0f_ab1e);
    let mut positions: Vec<usize> = match plan.gaps {
        Gaps::Recent | Gaps::RecentOneSide => (total - own..total).collect(),
        Gaps::Scattered => {
            let mut all: Vec<usize> = (0..total).collect();
            for i in 0..own {
                let span = total - i;
                let pick =
                    usize::try_from(rng.next_u64() % u64::try_from(span).unwrap_or(1)).unwrap_or(0);
                all.swap(i, i + pick);
            }
            all.truncate(own);
            all
        }
    };
    for i in (1..positions.len()).rev() {
        let pick = usize::try_from(rng.next_u64() % u64::try_from(i + 1).unwrap_or(1)).unwrap_or(0);
        positions.swap(i, pick);
    }
    for (rank, position) in positions.into_iter().enumerate() {
        if let Some(slot) = owner.get_mut(position) {
            *slot = if sides == 1 || rank % 2 == 0 { 1 } else { 2 };
        }
    }
    owner
}

/// Forge les journaux de `plan` pour `nodes` nœuds (dont `administrators` ancres) de la graine
/// `seed` ; les clés sont celles de la simulation mesurée de même graine. Les opérations communes
/// sont écrites tour à tour par `first` et `second` ; tout autre nœud (le relais) reçoit les
/// opérations communes et aucune autre.
///
/// # Errors
///
/// [`SimError::NoSuchNode`] si `first` ou `second` n'existe pas ; [`SimError::PreloadSameNode`] si
/// `first == second` ; [`SimError::PreloadEntity`] si un nom d'entité est refusé ;
/// [`SimError::PreloadPayload`] si un contenu `state` ne s'encode pas ; [`SimError::Engine`] si un
/// moteur refuse une écriture ou si un journal ne se lit pas ; les erreurs de construction de la
/// simulation (registre, administrateurs) remontent telles quelles.
pub fn forge(
    seed: u64,
    nodes: usize,
    administrators: usize,
    plan: &Plan,
) -> Result<Forged, SimError> {
    for node in [plan.first, plan.second] {
        if node >= nodes {
            return Err(SimError::NoSuchNode(node));
        }
    }
    if plan.first == plan.second {
        return Err(SimError::PreloadSameNode(plan.first));
    }
    let mut sim = Simulation::from_setup(
        SimulationSetup::new(seed, nodes, administrators).with_fail_closed(false),
    )?;
    let owner = owners(plan, seed);
    for (index, who) in owner.iter().enumerate() {
        let writer = match who {
            1 => plan.first,
            2 => plan.second,
            _ if index % 2 == 0 => plan.first,
            _ => plan.second,
        };
        let (name, obs) = entity(index)?;
        let len = if obs { 24 } else { 16 };
        let bytes = vec![u8::try_from(index % 251).unwrap_or(0); len];
        let payload = if obs {
            bytes
        } else {
            Mutation::Set(bytes)
                .encode()
                .map_err(|source| SimError::PreloadPayload { index, source })?
        };
        let at = u64::try_from(index).unwrap_or(u64::MAX);
        sim.run_until(UnixMillis(START.0.saturating_add(at)))?;
        sim.write(
            writer,
            LocalWrite {
                entity: name,
                priority: priority(index),
                payload,
            },
        )?;
    }
    let mut held: Vec<Vec<VerifiedOp>> = vec![Vec::new(); nodes];
    for node in [plan.first, plan.second] {
        let engine = sim.engine(node).ok_or(SimError::NoSuchNode(node))?;
        let store = engine.store();
        let keys = store
            .sync_keys(None, usize::MAX)
            .map_err(|error| SimError::Engine(mx_engine::EngineError::Store(error)))?;
        for key in keys {
            let op = store
                .get(&key.id)
                .map_err(|error| SimError::Engine(mx_engine::EngineError::Store(error)))?;
            if let Some(op) = op {
                if let Some(slot) = held.get_mut(node) {
                    slot.push(op);
                }
            }
        }
    }
    // Les opérations communes sont chez leur auteur ; l'autre nœud les reçoit ici.
    let mut common_names = BTreeSet::new();
    for (index, who) in owner.iter().enumerate() {
        if *who == 0 {
            common_names.insert(entity(index)?.0.as_str().to_owned());
        }
    }
    let common: Vec<VerifiedOp> = held
        .iter()
        .flatten()
        .filter(|op| common_names.contains(op.op().id().as_str()))
        .cloned()
        .collect();
    for node in 0..nodes {
        if let Some(slot) = held.get_mut(node) {
            let have: BTreeSet<OpId> = slot.iter().map(VerifiedOp::id).collect();
            for op in &common {
                if !have.contains(&op.id()) {
                    slot.push(op.clone());
                }
            }
        }
    }
    Ok(Forged {
        ops: held,
        span: Millis(u64::try_from(owner.len()).unwrap_or(u64::MAX)),
    })
}
