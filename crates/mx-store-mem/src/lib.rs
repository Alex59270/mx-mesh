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

mod sync_index;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Bound;

use mx_core::{DataClass, EntityName, Hlc, OpId, ParentPrefix, Priority, PublicKey, VerifiedOp};
use mx_ports::{Inserted, Store, StoreError, SyncDigest, SyncKey, SyncRange};

use sync_index::PriorityIndex;

const RESERVED_CELL: &str = "_mx";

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
    author_non_obs_max_hlc: HashMap<PublicKey, Hlc>,
    author_obs_hlcs: HashMap<PublicKey, BTreeMap<Hlc, usize>>,
    missing: BTreeSet<OpId>,
    keys: BTreeSet<SyncKey>,
    sync_flash: PriorityIndex,
    sync_immediate: PriorityIndex,
    sync_routine: PriorityIndex,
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

    /// Nombre d'opérations que les lectures peuvent rendre : une `obs` supplantée ou enlevée par
    /// [`Store::remove_obs`] n'en est plus.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    fn obs_rank(&self, id: &OpId) -> Option<(Hlc, PublicKey, OpId)> {
        let op = self.ops.get(id)?.op();
        Some((op.hlc(), op.author(), *id))
    }

    fn priority_index(&self, priority: Priority) -> &PriorityIndex {
        match priority {
            Priority::Flash => &self.sync_flash,
            Priority::Immediate => &self.sync_immediate,
            Priority::Routine => &self.sync_routine,
        }
    }

    fn priority_index_mut(&mut self, priority: Priority) -> &mut PriorityIndex {
        match priority {
            Priority::Flash => &mut self.sync_flash,
            Priority::Immediate => &mut self.sync_immediate,
            Priority::Routine => &mut self.sync_routine,
        }
    }

    /// Retire des index l'`obs` `id` de `entity`, hors `latest_obs`.
    fn forget_obs(&mut self, entity: &EntityName, id: OpId) {
        let Some(forgotten) = self.ops.remove(&id) else {
            return;
        };
        self.op_ids.remove(&id);
        let hlc = forgotten.op().hlc();
        let key = SyncKey { hlc, id };
        self.keys.remove(&key);
        if forgotten.op().id().cell() != RESERVED_CELL {
            self.priority_index_mut(forgotten.op().priority())
                .remove(&key);
        }
        let author = forgotten.op().author();
        if let Some(entities) = self.author_entities.get_mut(&author) {
            entities.remove(entity);
        }
        self.remove_author_obs_hlc(author, hlc);
    }

    fn add_author_obs_hlc(&mut self, author: PublicKey, hlc: Hlc) {
        let entry = self
            .author_obs_hlcs
            .entry(author)
            .or_default()
            .entry(hlc)
            .or_insert(0);
        *entry = entry.saturating_add(1);
    }

    fn remove_author_obs_hlc(&mut self, author: PublicKey, hlc: Hlc) {
        let mut remove_author = false;
        if let Some(hlcs) = self.author_obs_hlcs.get_mut(&author) {
            let mut remove_hlc = false;
            if let Some(count) = hlcs.get_mut(&hlc) {
                *count = count.saturating_sub(1);
                remove_hlc = *count == 0;
            }
            if remove_hlc {
                hlcs.remove(&hlc);
            }
            remove_author = hlcs.is_empty();
        }
        if remove_author {
            self.author_obs_hlcs.remove(&author);
        }
    }
}

impl Store for MemStore {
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
        let priority = op.op().priority();
        let parents = op.op().parents().to_vec();
        let key = SyncKey { hlc, id };
        if class == DataClass::Obs {
            let rank = (hlc, author, id);
            if let Some(current) = self.latest_obs.get(&entity).copied() {
                if self.obs_rank(&current).is_some_and(|latest| latest >= rank) {
                    return Ok(Inserted::AlreadyPresent);
                }
                self.forget_obs(&entity, current);
            }
            self.latest_obs.insert(entity.clone(), id);
            self.add_author_obs_hlc(author, hlc);
        } else {
            self.author_non_obs_max_hlc
                .entry(author)
                .and_modify(|best| *best = (*best).max(hlc))
                .or_insert(hlc);
        }
        self.ops.insert(id, op);
        self.op_ids.insert(id);
        self.keys.insert(key);
        if entity.cell() != RESERVED_CELL {
            self.priority_index_mut(priority).insert(key);
        }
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

    fn sync_keys_by_priority(
        &self,
        priority: Priority,
        after: Option<&SyncKey>,
        limit: usize,
    ) -> Result<Vec<SyncKey>, StoreError> {
        Ok(self.priority_index(priority).keys_after(after, limit))
    }

    fn sync_digest(&self, range: SyncRange, priority: Priority) -> Result<SyncDigest, StoreError> {
        Ok(self.priority_index(priority).digest(range))
    }

    fn max_local_hlc(&self, author: &PublicKey) -> Result<Option<Hlc>, StoreError> {
        let non_obs = self.author_non_obs_max_hlc.get(author).copied();
        let obs = self
            .author_obs_hlcs
            .get(author)
            .and_then(|hlcs| hlcs.keys().next_back().copied());
        Ok(match (non_obs, obs) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        })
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

        let expected_keys = vec![
            SyncKey {
                hlc: state_op.op().hlc(),
                id: state_op.id(),
            },
            SyncKey {
                hlc: obs_op.op().hlc(),
                id: obs_op.id(),
            },
        ];
        assert_eq!(
            store.sync_keys_by_priority(Priority::Routine, None, 10),
            Ok(expected_keys)
        );
        assert_eq!(
            store.sync_digest(SyncRange::ALL, Priority::Routine),
            Ok(SyncDigest::singleton(&state_op.id()).combine(SyncDigest::singleton(&obs_op.id())))
        );
        assert_eq!(store.max_local_hlc(&alice), Ok(Some(obs_op.op().hlc())));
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

    fn dummy_op_full(
        id: OpId,
        entity: &str,
        author: PublicKey,
        ms: u64,
        priority: Priority,
    ) -> VerifiedOp {
        let hlc = Hlc::default()
            .local_write(UnixMillis(ms))
            .expect("horloge valide");
        let op = Operation::new(
            entity.parse().expect("nom valide"),
            Vec::new(),
            hlc,
            author,
            priority,
            Vec::new(),
        )
        .expect("opération valide");
        VerifiedOp::assume_verified(id, op, Attestation::Unit(Signature([0; 64])))
    }

    #[test]
    fn sync_digest_is_sublinear_and_avl_stays_balanced_on_inserts_and_removals() {
        let mut store = MemStore::new();
        let alice = PublicKey([1; 32]);
        let count: u32 = 1_024;
        let mut keys = Vec::with_capacity(usize::try_from(count).expect("taille"));

        for i in 1..=count {
            let mut bytes = [0_u8; 32];
            bytes[0..4].copy_from_slice(&i.to_be_bytes());
            let id = OpId(bytes);
            let op = dummy_op_full(
                id,
                "/t1/c1/state/track/a",
                alice,
                u64::from(i),
                Priority::Flash,
            );
            keys.push(SyncKey {
                hlc: op.op().hlc(),
                id,
            });
            store.insert(op).expect("insertion");
        }
        store.sync_flash.assert_invariants();
        // Hauteur AVL pour 1 024 nœuds : strictement bornée par 1.44 * log2(1026) <= 15.
        let height = store.sync_flash.height();
        assert!(height <= 15, "hauteur AVL trop grande : {height}");

        // Une requête de plage sur 1 024 clés visite au plus 2 * hauteur nœuds (pas O(N)).
        let range = SyncRange::new(Some(keys[100]), Some(keys[900]));
        let digest = store.sync_digest(range, Priority::Flash).expect("digest");
        assert_eq!(digest.count, 800);
        let visits = store.sync_flash.last_digest_visits();
        assert!(
            visits <= usize::from(height) * 2,
            "sync_digest a visité {visits} nœuds (hauteur {height})"
        );

        // Insertion d'une clé au milieu de la plage : empreinte mise à jour immédiatement.
        let mid_id = OpId([0xee; 32]);
        let mid_op = dummy_op_full(mid_id, "/t1/c1/state/track/a", alice, 500, Priority::Flash);
        store.insert(mid_op).expect("insertion milieu");
        store.sync_flash.assert_invariants();
        let updated = store.sync_digest(range, Priority::Flash).expect("digest");
        assert_eq!(updated, digest.combine(SyncDigest::singleton(&mid_id)));
    }

    #[test]
    fn avl_index_handles_all_rotation_and_deletion_patterns() {
        let mut index = PriorityIndex::default();
        let make_key = |v: u64| {
            let mut id = [0_u8; 32];
            id[0..8].copy_from_slice(&v.to_be_bytes());
            SyncKey {
                hlc: Hlc::default().local_write(UnixMillis(v)).expect("horloge"),
                id: OpId(id),
            }
        };

        // Aucune rotation inutile quand |bf| == 1 (évite la dégradation d'équilibre).
        let mut left_lean = PriorityIndex::default();
        left_lean.insert(make_key(2));
        left_lean.insert(make_key(1));
        assert_eq!(left_lean.root_key(), Some(make_key(2)));
        left_lean.assert_invariants();

        let mut right_lean = PriorityIndex::default();
        right_lean.insert(make_key(1));
        right_lean.insert(make_key(2));
        assert_eq!(right_lean.root_key(), Some(make_key(1)));
        right_lean.assert_invariants();

        // Motifs RR, LL, LR, RL explicites et doublon idempotent.
        for seq in [
            vec![1, 2, 3],
            vec![3, 2, 1],
            vec![3, 1, 2],
            vec![1, 3, 2],
            vec![10, 5, 15, 2, 7, 12, 20, 6, 8, 11, 13, 1, 3, 18, 25],
        ] {
            let mut local = PriorityIndex::default();
            for v in &seq {
                local.insert(make_key(*v));
                local.assert_invariants();
            }
            // Doublon sans effet.
            local.insert(make_key(seq[0]));
            local.assert_invariants();
            // Suppressions dans plusieurs ordres : feuille, 1 enfant, 2 enfants, racine, absent.
            local.remove(&make_key(999));
            local.assert_invariants();
            for v in &seq {
                local.remove(&make_key(*v));
                local.assert_invariants();
            }
            assert_eq!(local.digest(SyncRange::ALL), SyncDigest::EMPTY);
        }

        // Séquence pseudo-aléatoire avec insertions et suppressions entrelacées.
        let mut present = BTreeSet::new();
        let mut seed = 0x1234_5678_9abc_def0_u64;
        for _ in 0..400 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let value = (seed >> 48) % 64 + 1;
            let key = make_key(value);
            if (seed & 1) == 0 {
                index.insert(key);
                present.insert(key);
            } else {
                index.remove(&key);
                present.remove(&key);
            }
            index.assert_invariants();
        }
        assert_eq!(
            index.keys_after(None, 1_000),
            present.iter().copied().collect::<Vec<_>>()
        );
        let mut expected = SyncDigest::EMPTY;
        for key in &present {
            expected.add_id(&key.id);
        }
        assert_eq!(index.digest(SyncRange::ALL), expected);
    }

    #[test]
    fn max_local_hlc_keeps_shared_obs_hlc_until_last_entity_is_superseded() {
        let mut store = MemStore::new();
        let alice = PublicKey([1; 32]);
        let bob = PublicKey([2; 32]);

        let obs_a = dummy_op_full(
            OpId([1; 32]),
            "/t1/c1/obs/pos/a",
            alice,
            500,
            Priority::Routine,
        );
        let obs_b = dummy_op_full(
            OpId([2; 32]),
            "/t1/c1/obs/pos/b",
            alice,
            500,
            Priority::Routine,
        );
        let shared_hlc = obs_a.op().hlc();
        store.insert(obs_a).expect("obs a");
        store.insert(obs_b).expect("obs b");
        assert_eq!(store.max_local_hlc(&alice), Ok(Some(shared_hlc)));

        // Bob supplante seulement obs_a : obs_b maintient toujours l'HLC 500 d'Alice.
        let bob_a = dummy_op_full(
            OpId([3; 32]),
            "/t1/c1/obs/pos/a",
            bob,
            600,
            Priority::Routine,
        );
        store.insert(bob_a).expect("bob a");
        assert_eq!(store.max_local_hlc(&alice), Ok(Some(shared_hlc)));

        // Bob supplante aussi obs_b : Alice n'a plus aucune opération dans le journal.
        let bob_b = dummy_op_full(
            OpId([4; 32]),
            "/t1/c1/obs/pos/b",
            bob,
            700,
            Priority::Routine,
        );
        store.insert(bob_b).expect("bob b");
        assert_eq!(store.max_local_hlc(&alice), Ok(None));
    }
}
