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

use mx_core::{DataClass, EntityName, OpId, ParentPrefix, PublicKey, VerifiedOp};
use mx_ports::{Inserted, Store, StoreError, SyncKey};

/// Store en mémoire : aucune méthode n'échoue ni ne panique.
///
/// Les résultats de [`Store::heads`], [`Store::missing_parents`], [`Store::ops_by_prefix`] et
/// [`Store::entity_ops`] sont triés par `OpId` ; ceux de [`Store::entities_by_author`] et de
/// [`Store::entities_by_author_page`] sont uniques, triés par `EntityName`, et la page ne rend
/// que les noms strictement après le curseur reçu.
#[derive(Debug, Default)]
pub struct MemStore {
    ops: HashMap<OpId, VerifiedOp>,
    op_ids: BTreeSet<OpId>,
    state_ops: HashMap<EntityName, BTreeSet<OpId>>,
    cited: HashSet<OpId>,
    heads: HashMap<EntityName, BTreeSet<OpId>>,
    latest_obs: HashMap<EntityName, OpId>,
    author_entities: HashMap<PublicKey, BTreeSet<EntityName>>,
    missing: BTreeSet<OpId>,
    keys: BTreeSet<SyncKey>,
    /// Compteur de test : nombre d'appels à [`Store::entities_by_author`].
    #[cfg(test)]
    author_list_reads: std::cell::Cell<usize>,
}

fn prefix_bounds(prefix: ParentPrefix) -> (OpId, OpId) {
    let mut low = [0u8; 32];
    let mut high = [u8::MAX; 32];
    for ((lo, hi), byte) in low.iter_mut().zip(high.iter_mut()).zip(prefix.0) {
        *lo = byte;
        *hi = byte;
    }
    (OpId(low), OpId(high))
}

impl MemStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn obs_rank(&self, id: &OpId) -> Option<(mx_core::Hlc, PublicKey, OpId)> {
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
        let author = op.op().author();
        let hlc = op.op().hlc();
        let class = op.op().class();
        let parents = op.op().parents().to_vec();
        if class == DataClass::Obs {
            let rank = (hlc, author, id);
            if let Some(current) = self.latest_obs.get(&entity).copied() {
                if self.obs_rank(&current).is_some_and(|latest| latest >= rank) {
                    return Ok(Inserted::AlreadyPresent);
                }
                if let Some(superseded) = self.ops.remove(&current) {
                    self.op_ids.remove(&current);
                    self.keys.remove(&SyncKey {
                        hlc: superseded.op().hlc(),
                        id: current,
                    });
                    let prev_author = superseded.op().author();
                    if let Some(entities) = self.author_entities.get_mut(&prev_author) {
                        entities.remove(&entity);
                    }
                }
            }
            self.latest_obs.insert(entity.clone(), id);
        }
        self.ops.insert(id, op);
        self.op_ids.insert(id);
        self.keys.insert(SyncKey { hlc, id });
        self.author_entities
            .entry(author)
            .or_default()
            .insert(entity.clone());
        self.missing.remove(&id);
        for parent in parents {
            match self.ops.get(&parent) {
                Some(parent_op) => {
                    if let Some(heads) = self.heads.get_mut(parent_op.op().id()) {
                        heads.remove(&parent);
                    }
                }
                None => {
                    self.missing.insert(parent);
                }
            }
            self.cited.insert(parent);
        }
        if class == DataClass::State {
            if !self.cited.contains(&id) {
                self.heads.entry(entity.clone()).or_default().insert(id);
            }
            self.state_ops.entry(entity).or_default().insert(id);
        }
        Ok(Inserted::New)
    }

    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        Ok(self.ops.get(id).cloned())
    }

    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        Ok(self
            .heads
            .get(entity)
            .into_iter()
            .flatten()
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

    fn ops_by_prefix(&self, prefix: ParentPrefix) -> Result<Vec<OpId>, StoreError> {
        let (low, high) = prefix_bounds(prefix);
        Ok(self.op_ids.range(low..=high).copied().collect())
    }

    fn entity_ops(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        match entity.class() {
            DataClass::State => Ok(self
                .state_ops
                .get(entity)
                .into_iter()
                .flatten()
                .copied()
                .collect()),
            DataClass::Obs => Ok(self.latest_obs.get(entity).copied().into_iter().collect()),
            _ => Ok(Vec::new()),
        }
    }

    fn entities_by_author(&self, author: &PublicKey) -> Result<Vec<EntityName>, StoreError> {
        #[cfg(test)]
        self.author_list_reads
            .set(self.author_list_reads.get().saturating_add(1));
        Ok(self
            .author_entities
            .get(author)
            .into_iter()
            .flatten()
            .cloned()
            .collect())
    }

    fn entities_by_author_page(
        &self,
        author: &PublicKey,
        after: Option<&EntityName>,
        limit: usize,
    ) -> Result<Vec<EntityName>, StoreError> {
        let lower = after.map_or(Bound::Unbounded, Bound::Excluded);
        Ok(self
            .author_entities
            .get(author)
            .into_iter()
            .flat_map(|entities| entities.range((lower, Bound::Unbounded)))
            .take(limit)
            .cloned()
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use mx_core::{
        Attestation, EntityName, Hlc, Operation, Priority, PublicKey, Signature, UnixMillis,
    };

    use super::*;

    fn dummy_op(id_byte: u8, entity: &str, author: PublicKey, ms: u64) -> VerifiedOp {
        let hlc = Hlc::default()
            .local_write(UnixMillis(ms))
            .expect("horloge valide");
        let op = Operation::new(
            entity.parse().expect("nom valide"),
            Vec::new(),
            hlc,
            author,
            Priority::Routine,
            vec![id_byte],
        )
        .expect("opération valide");
        VerifiedOp::assume_verified(
            OpId([id_byte; 32]),
            op,
            Attestation::Unit(Signature([0; 64])),
        )
    }

    #[test]
    fn indexed_queries_do_not_scan_sync_keys() {
        let mut store = MemStore::new();
        let alice = PublicKey([1; 32]);
        let state_entity: EntityName = "/t1/c1/state/track/a".parse().expect("nom");
        let obs_entity: EntityName = "/t1/c1/obs/pos/a".parse().expect("nom");
        let state_op = dummy_op(0x11, "/t1/c1/state/track/a", alice, 10);
        let obs_op = dummy_op(0x22, "/t1/c1/obs/pos/a", alice, 20);
        store.insert(state_op.clone()).expect("insertion state");
        store.insert(obs_op.clone()).expect("insertion obs");

        // Vider l'index de pagination : toute méthode qui reposerait sur sync_keys rendrait vide.
        store.keys.clear();

        assert_eq!(
            store.ops_by_prefix(state_op.id().prefix()),
            Ok(vec![state_op.id()])
        );
        assert_eq!(
            store.ops_by_prefix(obs_op.id().prefix()),
            Ok(vec![obs_op.id()])
        );
        assert_eq!(store.entity_ops(&state_entity), Ok(vec![state_op.id()]));
        assert_eq!(store.entity_ops(&obs_entity), Ok(vec![obs_op.id()]));
        let list_reads = store.author_list_reads.get();
        assert_eq!(
            store.entities_by_author_page(&alice, None, 1),
            Ok(vec![obs_entity.clone()])
        );
        assert_eq!(
            store.entities_by_author_page(&alice, Some(&obs_entity), 1),
            Ok(vec![state_entity.clone()])
        );
        assert_eq!(
            store.entities_by_author_page(&alice, None, 0),
            Ok(Vec::new())
        );
        assert_eq!(
            store.entities_by_author_page(&alice, Some(&state_entity), 10),
            Ok(Vec::new())
        );
        assert_eq!(store.author_list_reads.get(), list_reads);
        assert_eq!(
            store.entities_by_author(&alice),
            Ok(vec![obs_entity, state_entity])
        );
        assert_eq!(store.author_list_reads.get(), list_reads + 1);
    }

    #[test]
    fn heads_are_served_without_scanning_the_entity_operations() {
        let mut store = MemStore::new();
        let alice = PublicKey([1; 32]);
        let entity: EntityName = "/t1/c1/state/track/a".parse().expect("nom");
        let op = dummy_op(0x11, "/t1/c1/state/track/a", alice, 10);
        store.insert(op.clone()).expect("insertion state");

        store.state_ops.clear();

        assert_eq!(store.heads(&entity), Ok(vec![op.id()]));
    }
}
