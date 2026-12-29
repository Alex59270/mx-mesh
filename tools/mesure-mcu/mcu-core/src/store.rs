use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::ops::Bound;

use mx_core::{DataClass, EntityName, Hlc, OpId, ParentPrefix, PublicKey, VerifiedOp};
use mx_ports::{Inserted, Store, StoreError, SyncKey};

#[cfg(feature = "detail")]
static REBUILDS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Appels à `entity_ops` depuis la dernière lecture, puis remise à zéro. Pendant un recalcul, le
/// moteur en fait un par entité reconstruite.
#[cfg(feature = "detail")]
pub(crate) fn take_rebuilds() -> usize {
    REBUILDS.swap(0, core::sync::atomic::Ordering::Relaxed)
}

/// Store en mémoire `no_std + alloc` fondé sur `BTreeMap`/`BTreeSet`.
///
/// Implémente nativement [`Store::ops_by_prefix`], [`Store::entity_ops`],
/// [`Store::entities_by_author`] et [`Store::entities_by_author_page`] sans parcourir
/// tout le journal.
#[derive(Debug, Default)]
pub struct BTreeStore {
    ops: BTreeMap<OpId, VerifiedOp>,
    state_ops: BTreeMap<EntityName, BTreeSet<OpId>>,
    cited: BTreeSet<OpId>,
    heads: BTreeMap<EntityName, BTreeSet<OpId>>,
    latest_obs: BTreeMap<EntityName, OpId>,
    author_entities: BTreeMap<PublicKey, BTreeSet<EntityName>>,
    missing: BTreeSet<OpId>,
    keys: BTreeSet<SyncKey>,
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

impl BTreeStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Retire des index l'`obs` `id` de `entity`, hors `latest_obs`.
    fn forget_obs(&mut self, entity: &EntityName, id: OpId) {
        let Some(forgotten) = self.ops.remove(&id) else {
            return;
        };
        self.keys.remove(&SyncKey {
            hlc: forgotten.op().hlc(),
            id,
        });
        if let Some(entities) = self.author_entities.get_mut(&forgotten.op().author()) {
            entities.remove(entity);
        }
    }

    fn obs_rank(&self, id: &OpId) -> Option<(Hlc, PublicKey, OpId)> {
        let op = self.ops.get(id)?.op();
        Some((op.hlc(), op.author(), *id))
    }
}

impl Store for BTreeStore {
    fn commit(&mut self) -> Result<(), StoreError> {
        Ok(())
    }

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
                self.forget_obs(&entity, current);
            }
            self.latest_obs.insert(entity.clone(), id);
        }
        self.ops.insert(id, op);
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

    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
        if let Some(current) = self.latest_obs.remove(entity) {
            self.forget_obs(entity, current);
        }
        Ok(())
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
        Ok(self.ops.range(low..=high).map(|(id, _)| *id).collect())
    }

    fn entity_ops(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        #[cfg(feature = "detail")]
        REBUILDS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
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
    use alloc::format;
    use alloc::vec;
    use alloc::vec::Vec;

    use mx_core::{
        Attestation, EntityName, Hlc, OpId, Operation, Priority, PublicKey, Signature, UnixMillis,
        VerifiedOp,
    };
    use mx_ports::{Inserted, Store, SyncKey};
    use mx_store_mem::MemStore;
    use proptest::prelude::*;

    use super::BTreeStore;

    fn make_op(
        id_byte: u8,
        entity: &str,
        parents: Vec<OpId>,
        author: PublicKey,
        ms: u64,
    ) -> VerifiedOp {
        let hlc = Hlc::default()
            .local_write(UnixMillis(ms))
            .expect("hlc valide");
        let op = Operation::new(
            entity.parse().expect("nom valide"),
            parents,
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
    fn btree_store_contract_and_author_pagination() {
        let mut store = BTreeStore::new();
        let alice = PublicKey([1; 32]);
        let bob = PublicKey([2; 32]);

        let e_a: EntityName = "/t1/c1/state/track/0001".parse().expect("nom");
        let e_b: EntityName = "/t1/c1/state/track/0002".parse().expect("nom");
        let e_obs: EntityName = "/t1/c1/obs/pos/0001".parse().expect("nom");

        let op1 = make_op(0x11, "/t1/c1/state/track/0001", vec![], alice, 10);
        let op2 = make_op(0x22, "/t1/c1/state/track/0001", vec![op1.id()], alice, 20);
        let op3 = make_op(
            0x33,
            "/t1/c1/state/track/0002",
            vec![OpId([0x99; 32])],
            alice,
            30,
        );
        let obs_old = make_op(0x44, "/t1/c1/obs/pos/0001", vec![], bob, 40);
        let obs_new = make_op(0x55, "/t1/c1/obs/pos/0001", vec![], alice, 50);

        assert_eq!(store.insert(op1.clone()), Ok(Inserted::New));
        assert_eq!(store.insert(op1.clone()), Ok(Inserted::AlreadyPresent));
        assert_eq!(store.insert(op2.clone()), Ok(Inserted::New));
        assert_eq!(store.insert(op3.clone()), Ok(Inserted::New));
        assert_eq!(store.insert(obs_old.clone()), Ok(Inserted::New));
        assert_eq!(store.insert(obs_new.clone()), Ok(Inserted::New));
        assert_eq!(store.insert(obs_old.clone()), Ok(Inserted::AlreadyPresent));

        assert_eq!(store.get(&op1.id()), Ok(Some(op1.clone())));
        assert_eq!(store.get(&obs_old.id()), Ok(None));
        assert_eq!(store.latest_obs(&e_obs), Ok(Some(obs_new.clone())));
        assert_eq!(store.heads(&e_a), Ok(vec![op2.id()]));
        assert_eq!(store.missing_parents(), Ok(vec![OpId([0x99; 32])]));
        assert_eq!(store.ops_by_prefix(op2.id().prefix()), Ok(vec![op2.id()]));
        assert_eq!(store.entity_ops(&e_a), Ok(vec![op1.id(), op2.id()]));
        assert_eq!(store.entity_ops(&e_obs), Ok(vec![obs_new.id()]));
        assert_eq!(store.entities_by_author(&bob), Ok(Vec::new()));

        assert_eq!(
            store.entities_by_author(&alice),
            Ok(vec![e_obs.clone(), e_a.clone(), e_b.clone()])
        );
        assert_eq!(
            store.entities_by_author_page(&alice, None, 2),
            Ok(vec![e_obs.clone(), e_a.clone()])
        );
        assert_eq!(
            store.entities_by_author_page(&alice, Some(&e_a), 2),
            Ok(vec![e_b.clone()])
        );
        assert_eq!(
            store.entities_by_author_page(&alice, Some(&e_b), 2),
            Ok(Vec::new())
        );
        assert_eq!(
            store.entities_by_author_page(&alice, None, 0),
            Ok(Vec::new())
        );

        let k1 = SyncKey {
            hlc: op1.op().hlc(),
            id: op1.id(),
        };
        let k2 = SyncKey {
            hlc: op2.op().hlc(),
            id: op2.id(),
        };
        assert_eq!(store.sync_keys(None, 2), Ok(vec![k1, k2]));
        assert_eq!(store.sync_keys(Some(&k1), 1), Ok(vec![k2]));
    }

    #[test]
    fn remove_obs_drops_the_kept_obs_from_every_index_like_mem_store() {
        let alice = PublicKey([1; 32]);
        let entity: EntityName = "/t1/c1/obs/pos/0001".parse().expect("nom");
        let state: EntityName = "/t1/c1/state/track/0001".parse().expect("nom");
        let older = make_op(0x11, "/t1/c1/obs/pos/0001", vec![], alice, 10);
        let kept = make_op(0x22, "/t1/c1/obs/pos/0001", vec![], alice, 20);
        let other = make_op(0x33, "/t1/c1/state/track/0001", vec![], alice, 30);
        let mut store = BTreeStore::new();
        store.insert(kept.clone()).expect("obs");
        store.insert(other.clone()).expect("state");

        store.remove_obs(&state).expect("rien à enlever");
        store.remove_obs(&entity).expect("retrait");

        assert_eq!(store.get(&kept.id()), Ok(None));
        assert_eq!(store.latest_obs(&entity), Ok(None));
        assert_eq!(store.entity_ops(&entity), Ok(Vec::new()));
        assert_eq!(store.ops_by_prefix(kept.id().prefix()), Ok(Vec::new()));
        assert_eq!(store.entities_by_author(&alice), Ok(vec![state.clone()]));
        assert_eq!(
            store.sync_keys(None, 10),
            Ok(vec![SyncKey {
                hlc: other.op().hlc(),
                id: other.id(),
            }])
        );
        assert_eq!(store.len(), 1);
        assert_eq!(store.insert(older), Ok(Inserted::New));
    }

    proptest! {
        #[test]
        fn btree_store_matches_mem_store_on_random_sequences(
            ops in prop::collection::vec((0u8..4, 0u8..3, 1u64..100, any::<bool>(), 0u8..255), 1..25)
        ) {
            let mut btree = BTreeStore::new();
            let mut mem = MemStore::new();
            let mut inserted_ids = Vec::new();
            for (entity_idx, author_idx, ms, is_obs, salt) in ops {
                let author = PublicKey([author_idx + 1; 32]);
                let entity = if is_obs {
                    format!("/t1/c1/obs/p/e{entity_idx}")
                } else {
                    format!("/t1/c1/state/t/e{entity_idx}")
                };
                let mut id_bytes = [0u8; 32];
                id_bytes[0] = salt;
                id_bytes[1] = entity_idx;
                id_bytes[2] = author_idx;
                id_bytes[3..11].copy_from_slice(&ms.to_be_bytes());
                let parents = if !is_obs && !inserted_ids.is_empty() && (salt % 2 == 0) {
                    vec![inserted_ids[(salt as usize) % inserted_ids.len()]]
                } else {
                    Vec::new()
                };
                let hlc = Hlc::default().local_write(UnixMillis(ms)).expect("hlc");
                let op = Operation::new(
                    entity.parse().expect("nom"),
                    parents,
                    hlc,
                    author,
                    Priority::Routine,
                    vec![salt],
                ).expect("op");
                let verified = VerifiedOp::assume_verified(
                    OpId(id_bytes),
                    op,
                    Attestation::Unit(Signature([0; 64])),
                );
                if !is_obs {
                    inserted_ids.push(verified.id());
                }
                prop_assert_eq!(btree.insert(verified.clone()), mem.insert(verified));
            }
            prop_assert_eq!(btree.missing_parents(), mem.missing_parents());
            prop_assert_eq!(btree.sync_keys(None, 100), mem.sync_keys(None, 100));
            for author_idx in 0u8..3 {
                let author = PublicKey([author_idx + 1; 32]);
                prop_assert_eq!(
                    btree.entities_by_author(&author),
                    mem.entities_by_author(&author)
                );
                prop_assert_eq!(
                    btree.entities_by_author_page(&author, None, 2),
                    mem.entities_by_author_page(&author, None, 2)
                );
            }
        }
    }
}
