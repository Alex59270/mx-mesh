//! Implémentation en mémoire du port `Store`, pour les tests et la simulation.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::unreachable,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::as_conversions
    )
)]

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Bound;

use mx_core::{DataClass, EntityName, OpId, VerifiedOp};
use mx_ports::{Inserted, Store, StoreError, SyncKey};

/// Store en mémoire : aucune méthode n'échoue ni ne panique.
///
/// Les résultats de [`Store::heads`] et de [`Store::missing_parents`] sont triés par `OpId`.
#[derive(Debug, Default)]
pub struct MemStore {
    ops: HashMap<OpId, VerifiedOp>,
    state_ops: HashMap<EntityName, BTreeSet<OpId>>,
    cited: HashSet<OpId>,
    latest_obs: HashMap<EntityName, OpId>,
    missing: BTreeSet<OpId>,
    keys: BTreeSet<SyncKey>,
}

impl MemStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn obs_rank(&self, id: &OpId) -> Option<(mx_core::Hlc, mx_core::PublicKey, OpId)> {
        let op = self.ops.get(id)?.op();
        Some((op.hlc(), op.author(), *id))
    }
}

impl Store for MemStore {
    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        let id = op.id();
        if self.ops.contains_key(&id) {
            return Ok(Inserted::AlreadyPresent);
        }
        let entity = op.op().id().clone();
        let hlc = op.op().hlc();
        let class = op.op().class();
        let parents = op.op().parents().to_vec();
        if class == DataClass::Obs {
            let rank = (hlc, op.op().author(), id);
            if let Some(current) = self.latest_obs.get(&entity).copied() {
                if self.obs_rank(&current).is_some_and(|latest| latest >= rank) {
                    return Ok(Inserted::AlreadyPresent);
                }
                if let Some(superseded) = self.ops.remove(&current) {
                    self.keys.remove(&SyncKey {
                        hlc: superseded.op().hlc(),
                        id: current,
                    });
                }
            }
            self.latest_obs.insert(entity.clone(), id);
        }
        self.ops.insert(id, op);
        self.keys.insert(SyncKey { hlc, id });
        self.missing.remove(&id);
        for parent in parents {
            if !self.ops.contains_key(&parent) {
                self.missing.insert(parent);
            }
            self.cited.insert(parent);
        }
        if class == DataClass::State {
            self.state_ops.entry(entity).or_default().insert(id);
        }
        Ok(Inserted::New)
    }

    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        Ok(self.ops.get(id).cloned())
    }

    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        Ok(self
            .state_ops
            .get(entity)
            .into_iter()
            .flatten()
            .filter(|id| !self.cited.contains(id))
            .copied()
            .collect())
    }

    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        Ok(self
            .latest_obs
            .get(entity)
            .and_then(|id| self.ops.get(id))
            .cloned())
    }

    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        Ok(self.missing.iter().copied().collect())
    }

    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        let lower = after.map_or(Bound::Unbounded, Bound::Excluded);
        Ok(self
            .keys
            .range((lower, Bound::Unbounded))
            .take(limit)
            .copied()
            .collect())
    }
}
