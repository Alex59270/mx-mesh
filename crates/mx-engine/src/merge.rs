use alloc::collections::{BTreeMap, BTreeSet, LinkedList};
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use mx_core::{DataClass, EntityName, Hlc, OpId, PublicKey, VerifiedOp};
use mx_crdt::{Causality, EntityState, Entry, Mutation, Snapshot, StateError};
use mx_ports::{AccessPolicy, EntityUpdate, Store, StoreError};

use crate::engine::CutCount;
use crate::engine::{Action, EngineError};
use mx_registry::{Registry, RESERVED_CELL};

/// Relation causale lue dans le journal.
pub(crate) struct JournalCausality<'a, S>(pub(crate) &'a S);

impl<S: Store> Causality for JournalCausality<'_, S> {
    type Error = StoreError;

    fn parents(&self, id: &OpId) -> Result<Option<Vec<OpId>>, StoreError> {
        Ok(self.0.get(id)?.map(|held| held.op().parents().to_vec()))
    }
}

impl From<StateError<StoreError>> for EngineError {
    fn from(error: StateError<StoreError>) -> Self {
        match error {
            StateError::Mutation(error) => Self::Mutation(error),
            StateError::Causality(error) => Self::Store(error),
            StateError::Class(error) => Self::UnsupportedClass(error.0),
            other => Self::Merge(other),
        }
    }
}

/// États matérialisés des entités fusionnées : les `obs` et les `state` hors de `_mx`.
#[derive(Debug)]
pub(crate) struct Merged {
    states: BTreeMap<EntityName, Cached>,
    evicted_digests: BTreeMap<EntityName, EvictedDigest>,
    capacity: Option<NonZeroUsize>,
    tick: Tick,
    unstored: BTreeMap<EntityName, VerifiedOp>,
    awaiting: BTreeMap<PublicKey, RecalcCursor>,
    /// Entités recalculées dont l'`obs` retenue reste à enlever du journal.
    withdrawn: BTreeSet<EntityName>,
    /// Entités recalculées depuis le dernier [`Merged::take_recalculated`] où une écriture peut
    /// être bloquée.
    recalculated: BTreeSet<EntityName>,
}

/// Empreinte compacte du dernier snapshot connu d'une entité hors cache, pour éviter les
/// `Publish`/`Retract` parasites à son prochain recalcul.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SnapshotDigest {
    hlc: Hlc,
    value_hash: u64,
}

/// Empreinte d'une entité évincée, ou recalculée sans être en cache, et instant de sa dernière
/// mise à jour. Avec une borne, `evicted_digests` est une LRU de `4 × capacity` entrées ; sans
/// borne, il n'est pas plafonné. Sans empreinte, le recalcul d'une entité hors cache émet un
/// `Publish`/`Retract`, redondant si la valeur n'a pas changé : ni chargée ni recalculée depuis le
/// démarrage, ou empreinte oubliée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EvictedDigest {
    digest: Option<SnapshotDigest>,
    last_used: Tick,
}

fn snapshot_digest(snapshot: Option<&Snapshot>) -> Option<SnapshotDigest> {
    snapshot.map(|snap| {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &byte in &snap.value {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        SnapshotDigest {
            hlc: snap.hlc,
            value_hash: hash,
        }
    })
}

fn snapshot_to_action(entity: &EntityName, after: Option<Snapshot>) -> Action {
    match after {
        Some(snapshot) => Action::Publish(EntityUpdate {
            entity: entity.clone(),
            hlc: snapshot.hlc,
            value: snapshot.value,
        }),
        None => Action::Retract(entity.clone()),
    }
}

enum RecalcUpdate {
    Cached(EntityState),
    Evicted(Option<SnapshotDigest>),
}

/// Taille d'une page lue dans le journal pendant un parcours de recalcul.
const RECALC_PAGE: usize = 16;

/// Parcours en cours des entités d'un auteur révoqué : dernière entité traitée dans l'ordre
/// trié, entités déjà recalculées hors parcours (au plus `bound`) à sauter sans y consommer le
/// budget, entités `obs` non stockées de cet auteur, et nombre d'entités encore en attente.
#[derive(Debug, Clone)]
struct RecalcCursor {
    after: Option<EntityName>,
    done: BTreeSet<EntityName>,
    unstored: BTreeSet<EntityName>,
    remaining: usize,
    bound: usize,
    /// `remaining` peut être trop bas : le parcours attend tant qu'il n'est pas fini.
    undercounted: bool,
}

/// Recalcul calculé mais pas encore appliqué : une erreur du journal laisse l'état, le cache et
/// les curseurs tels qu'avant l'appel.
struct PendingRecalc {
    entity: EntityName,
    update: RecalcUpdate,
    drop_unstored: bool,
    /// Une révocation écarte l'`obs` retenue par le journal.
    withdraw: bool,
    /// Une écriture de l'entité peut être bloquée.
    may_block: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Tick(u64);

impl Tick {
    fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

#[derive(Debug)]
struct Cached {
    state: EntityState,
    last_used: Tick,
}

pub(crate) fn is_merged(entity: &EntityName) -> bool {
    match entity.class() {
        DataClass::Obs => true,
        DataClass::State => entity.cell() != RESERVED_CELL,
        DataClass::Order => false,
    }
}

impl Merged {
    pub(crate) fn new(capacity: Option<NonZeroUsize>) -> Self {
        Self {
            states: BTreeMap::new(),
            evicted_digests: BTreeMap::new(),
            capacity,
            tick: Tick(0),
            unstored: BTreeMap::new(),
            awaiting: BTreeMap::new(),
            withdrawn: BTreeSet::new(),
            recalculated: BTreeSet::new(),
        }
    }

    fn next_tick(&mut self) -> Tick {
        self.tick = self.tick.next();
        self.tick
    }

    fn record_evicted_digest(&mut self, entity: EntityName, digest: Option<SnapshotDigest>) {
        let now = self.next_tick();
        if let Some(entry) = self.evicted_digests.get_mut(&entity) {
            entry.digest = digest;
            entry.last_used = now;
            return;
        }
        if let Some(capacity) = self.capacity {
            let limit = capacity.get().saturating_mul(4);
            while self.evicted_digests.len() >= limit {
                let Some(oldest) = self
                    .evicted_digests
                    .iter()
                    .min_by_key(|(_, entry)| entry.last_used)
                    .map(|(name, _)| name.clone())
                else {
                    break;
                };
                self.evicted_digests.remove(&oldest);
            }
        }
        self.evicted_digests.insert(
            entity,
            EvictedDigest {
                digest,
                last_used: now,
            },
        );
    }

    fn evict_oldest(&mut self) {
        let oldest = self
            .states
            .iter()
            .min_by_key(|(_, cached)| cached.last_used)
            .map(|(name, _)| name.clone());
        if let Some(oldest) = oldest {
            if let Some(cached) = self.states.remove(&oldest) {
                let digest = snapshot_digest(cached.state.snapshot().as_ref());
                self.record_evicted_digest(oldest, digest);
            }
        }
    }

    /// Retient `op`, une `obs` appliquée sans être stockée et qui a changé l'état de son entité.
    pub(crate) fn keep_unstored(&mut self, op: VerifiedOp) {
        self.unstored.insert(op.op().id().clone(), op);
    }

    /// Oublie l'`obs` non stockée retenue pour l'entité de `stored`, sauf si elle est plus récente
    /// dans l'ordre du journal : après un retrait, celui-ci accepte une `obs` plus ancienne.
    pub(crate) fn clear_unstored(&mut self, stored: &VerifiedOp) {
        let rank = |op: &VerifiedOp| (op.op().hlc(), op.op().author(), op.id());
        let entity = stored.op().id();
        let kept = self.unstored.get(entity);
        if kept.is_some_and(|kept| rank(kept) <= rank(stored)) {
            self.unstored.remove(entity);
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.states.len()
    }

    pub(crate) fn awaiting_len(&self) -> usize {
        self.awaiting.values().fold(0usize, |total, cursor| {
            let floor = usize::from(cursor.undercounted);
            total.saturating_add(cursor.remaining.max(floor))
        })
    }

    /// Charge l'état de `entity` depuis le journal s'il n'est pas en mémoire. À appeler avant
    /// d'insérer une opération de `entity`. Une entité en attente de recalcul est d'abord
    /// recalculée, hors budget : l'action à publier, s'il y en a une, est rendue. Une `obs`
    /// retenue qu'une révocation écarte est enlevée du journal avant : sinon elle ferait écarter
    /// une `obs` plus ancienne.
    pub(crate) fn load<S: Store, A: AccessPolicy>(
        &mut self,
        store: &mut S,
        registry: &Registry,
        access: Option<&A>,
        entity: &EntityName,
    ) -> Result<Option<Action>, EngineError> {
        let awaited = self.awaits_recalc(store, entity)?;
        let mut recalculated = None;
        // Même sans parcours en attente, le journal peut retenir une `obs` écartée : après un
        // retrait en échec, ou quand sa révocation précède dans le même événement. Le cache est
        // alors recalculé avec le retrait.
        if awaited.is_some() || holds_withdrawn_obs(store, registry, entity)? {
            let (action, recalc) = self.preview_recompute(store, registry, access, entity)?;
            // Avant d'appliquer : une erreur laisse l'entité telle quelle et l'action à venir.
            let removed = withdraw(store, registry, entity)?;
            self.commit_recompute(recalc);
            self.withdrawn.remove(entity);
            if let Some(author) = awaited {
                self.mark_recalculated(&author, entity, removed);
            }
            recalculated = action;
        }
        self.load_state(store, registry, access, entity)?;
        Ok(recalculated)
    }

    /// Auteur dont le parcours attend encore `entity`, s'il y en a un.
    fn awaits_recalc<S: Store>(
        &self,
        store: &S,
        entity: &EntityName,
    ) -> Result<Option<PublicKey>, EngineError> {
        if self.awaiting.is_empty() {
            return Ok(None);
        }
        for (&author, cursor) in &self.awaiting {
            if cursor.unstored.contains(entity) {
                return Ok(Some(author));
            }
        }
        for id in store.entity_ops(entity)? {
            let Some(held) = store.get(&id)? else {
                continue;
            };
            let author = held.op().author();
            let Some(cursor) = self.awaiting.get(&author) else {
                continue;
            };
            let passed = cursor.after.as_ref().is_some_and(|after| entity <= after);
            if passed || cursor.done.contains(entity) {
                continue;
            }
            return Ok(Some(author));
        }
        Ok(None)
    }

    /// Retire `entity` des attentes du parcours de `author`, et la note à sauter tant que la liste
    /// n'est pas pleine. `removed` : son `obs` n'est plus au journal ; une entité de la liste non
    /// stockée est traitée de même. Elle quitte alors le compte même liste pleine : une écriture
    /// d'avant l'horizon pouvant la ranger, le parcours la recompterait.
    fn mark_recalculated(&mut self, author: &PublicKey, entity: &EntityName, removed: bool) {
        if let Some(cursor) = self.awaiting.get_mut(author) {
            let removed = cursor.unstored.remove(entity) || removed;
            if cursor.done.len() < cursor.bound {
                cursor.done.insert(entity.clone());
                cursor.remaining = cursor.remaining.saturating_sub(1);
            } else if removed {
                cursor.remaining = cursor.remaining.saturating_sub(1);
                cursor.undercounted = true;
            }
        }
    }

    fn load_state<S: Store, A: AccessPolicy>(
        &mut self,
        store: &S,
        registry: &Registry,
        access: Option<&A>,
        entity: &EntityName,
    ) -> Result<(), EngineError> {
        let now = self.next_tick();
        if let Some(cached) = self.states.get_mut(entity) {
            cached.last_used = now;
            return Ok(());
        }
        let state = if entity.class() == DataClass::State {
            rebuild_state(store, registry, access, entity)?
        } else {
            let mut state = EntityState::new(entity).map_err(StateError::from)?;
            let dag = JournalCausality(store);
            if let Some(op) = store.latest_obs(entity)? {
                if is_op_allowed(registry, access, &op) {
                    state.apply(&Entry::of(&op), &dag)?;
                }
            }
            if let Some(op) = self.unstored.get(entity) {
                if is_op_allowed(registry, access, op) {
                    state.apply(&Entry::of(op), &dag)?;
                }
            }
            state
        };
        if self
            .capacity
            .is_some_and(|capacity| self.states.len() >= capacity.get())
        {
            self.evict_oldest();
        }
        self.evicted_digests.remove(entity);
        self.states.insert(
            entity.clone(),
            Cached {
                state,
                last_used: self.tick,
            },
        );
        Ok(())
    }

    fn unstored_only_for_author<S: Store>(
        &self,
        store: &S,
        author: &PublicKey,
    ) -> Result<BTreeSet<EntityName>, EngineError> {
        let mut entities = BTreeSet::new();
        for (entity, op) in &self.unstored {
            if op.op().author() != *author {
                continue;
            }
            let in_store_for_author = store
                .latest_obs(entity)?
                .is_some_and(|held| held.op().author() == *author);
            if !in_store_for_author {
                entities.insert(entity.clone());
            }
        }
        Ok(entities)
    }

    /// Recalcule les entités de `author` sans ses écritures exclues par un horizon de révocation
    /// ou un retrait ACL, et rend ce qui change pour l'hôte.
    pub(crate) fn recompute<S: Store, A: AccessPolicy>(
        &mut self,
        store: &S,
        registry: &Registry,
        access: Option<&A>,
        author: &PublicKey,
    ) -> Result<Vec<Action>, EngineError> {
        let mut actions = Vec::new();
        let mut after: Option<EntityName> = None;
        loop {
            let page = store.entities_by_author_page(author, after.as_ref(), RECALC_PAGE)?;
            let Some(last) = page.last().cloned() else {
                break;
            };
            for entity in page {
                if is_merged(&entity) {
                    actions.extend(self.recompute_entity(store, registry, access, entity)?);
                }
            }
            after = Some(last);
        }
        for entity in self.unstored_only_for_author(store, author)? {
            actions.extend(self.recompute_entity(store, registry, access, entity)?);
        }
        Ok(actions)
    }

    /// Ouvre le parcours des entités de `author` ; un retrait antérieur non achevé repart du début
    /// du journal. Sans rien à recalculer, aucun parcours n'est gardé.
    pub(crate) fn defer_recompute<S: Store>(
        &mut self,
        store: &S,
        author: &PublicKey,
        budget: usize,
    ) -> Result<(), EngineError> {
        let unstored = self.unstored_only_for_author(store, author)?;
        let unstored_count = unstored.len();
        self.awaiting.insert(
            *author,
            RecalcCursor {
                after: None,
                done: BTreeSet::new(),
                unstored,
                remaining: 0,
                bound: budget,
                undercounted: false,
            },
        );
        let mut remaining = unstored_count;
        let mut after: Option<EntityName> = None;
        let limit = budget.clamp(1, RECALC_PAGE);
        loop {
            let page = store.entities_by_author_page(author, after.as_ref(), limit)?;
            let Some(last) = page.last().cloned() else {
                break;
            };
            remaining =
                remaining.saturating_add(page.iter().filter(|entity| is_merged(entity)).count());
            after = Some(last);
        }
        if remaining == 0 {
            self.awaiting.remove(author);
        } else if let Some(cursor) = self.awaiting.get_mut(author) {
            cursor.remaining = remaining;
        }
        Ok(())
    }

    /// Recalcule au plus `budget` entités en attente.
    pub(crate) fn recompute_due<S: Store, A: AccessPolicy>(
        &mut self,
        store: &S,
        registry: &Registry,
        access: Option<&A>,
        budget: usize,
    ) -> Result<Vec<Action>, EngineError> {
        let mut actions = Vec::new();
        let mut pending = Vec::new();
        let mut cursors = Vec::new();
        let mut remaining_budget = budget;
        let authors: Vec<PublicKey> = self.awaiting.keys().copied().collect();
        for author in authors {
            if remaining_budget == 0 {
                break;
            }
            let Some(original) = self.awaiting.get(&author) else {
                continue;
            };
            let mut cursor = original.clone();
            let limit = remaining_budget.saturating_add(1);
            let page = store.entities_by_author_page(&author, cursor.after.as_ref(), limit)?;
            let full = page.len() == limit;
            for entity in page {
                if remaining_budget == 0 {
                    break;
                }
                if cursor.done.remove(&entity) {
                    cursor.after = Some(entity);
                    continue;
                }
                if is_merged(&entity) {
                    let (action, recalc) =
                        self.preview_recompute(store, registry, access, &entity)?;
                    actions.extend(action);
                    pending.push(recalc);
                    cursor.remaining = cursor.remaining.saturating_sub(1);
                    remaining_budget = remaining_budget.saturating_sub(1);
                }
                cursor.after = Some(entity);
            }
            while remaining_budget > 0 {
                let Some(entity) = cursor.unstored.pop_first() else {
                    break;
                };
                let (action, recalc) = self.preview_recompute(store, registry, access, &entity)?;
                actions.extend(action);
                pending.push(recalc);
                cursor.remaining = cursor.remaining.saturating_sub(1);
                remaining_budget = remaining_budget.saturating_sub(1);
            }
            let more_store = if full {
                !store
                    .entities_by_author_page(&author, cursor.after.as_ref(), 1)?
                    .is_empty()
            } else {
                false
            };
            let more = more_store || !cursor.unstored.is_empty();
            cursors.push((author, more.then_some(cursor)));
        }
        for recalc in pending {
            self.commit_recompute(recalc);
        }
        for (author, cursor) in cursors {
            match cursor {
                Some(cursor) => {
                    self.awaiting.insert(author, cursor);
                }
                None => {
                    self.awaiting.remove(&author);
                }
            }
        }
        Ok(actions)
    }

    fn preview_recompute<S: Store, A: AccessPolicy>(
        &self,
        store: &S,
        registry: &Registry,
        access: Option<&A>,
        entity: &EntityName,
    ) -> Result<(Option<Action>, PendingRecalc), EngineError> {
        let cached = self.states.get(entity);
        let mut cut = CutCount::new(entity);
        let mut state = rebuild_state_counting(store, registry, access, entity, &mut cut)?;
        let mut drop_unstored = false;
        let mut withdraw = false;
        if entity.class() == DataClass::Obs {
            withdraw = holds_withdrawn_obs(store, registry, entity)?;
            if let Some(op) = self.unstored.get(entity) {
                if is_op_allowed(registry, access, op) {
                    state.apply(&Entry::of(op), &JournalCausality(store))?;
                } else {
                    drop_unstored = true;
                }
            }
        }
        let after = state.snapshot();
        let (action, update) = match cached {
            Some(cached) => {
                let action = if after == cached.state.snapshot() {
                    None
                } else {
                    Some(snapshot_to_action(entity, after))
                };
                (action, RecalcUpdate::Cached(state))
            }
            None => {
                let after_digest = snapshot_digest(after.as_ref());
                let action = if self
                    .evicted_digests
                    .get(entity)
                    .is_some_and(|entry| entry.digest == after_digest)
                {
                    None
                } else {
                    Some(snapshot_to_action(entity, after))
                };
                (action, RecalcUpdate::Evicted(after_digest))
            }
        };
        let recalc = PendingRecalc {
            entity: entity.clone(),
            update,
            drop_unstored,
            withdraw,
            may_block: cut.may_block(),
        };
        Ok((action, recalc))
    }

    fn commit_recompute(&mut self, recalc: PendingRecalc) {
        let entity = recalc.entity;
        if recalc.may_block {
            self.recalculated.insert(entity.clone());
        }
        if recalc.drop_unstored {
            self.unstored.remove(&entity);
        }
        if recalc.withdraw {
            self.withdrawn.insert(entity.clone());
        }
        match recalc.update {
            RecalcUpdate::Cached(state) => {
                if let Some(cached) = self.states.get_mut(&entity) {
                    cached.state = state;
                }
            }
            RecalcUpdate::Evicted(digest) => {
                self.record_evicted_digest(entity, digest);
            }
        }
    }

    /// Vrai si le recalcul de `entity` après un changement du registre peut rester à faire, ou si
    /// ses blocages ne sont pas encore relus. Le journal n'est pas lu : une entité qu'un parcours
    /// n'a pas passée compte, même si son auteur n'y a rien écrit.
    pub(crate) fn blocks_may_be_stale(&self, entity: &EntityName) -> bool {
        self.recalculated.contains(entity)
            || self.awaiting.values().any(|cursor| {
                !cursor.done.contains(entity)
                    && cursor.after.as_ref().is_none_or(|after| entity > after)
            })
    }

    pub(crate) fn take_recalculated(&mut self) -> BTreeSet<EntityName> {
        core::mem::take(&mut self.recalculated)
    }

    /// Vrai s'il reste des `obs` notées à enlever.
    pub(crate) fn has_withdrawn(&self) -> bool {
        !self.withdrawn.is_empty()
    }

    /// Enlève du journal les `obs` notées par les recalculs. À appeler hors de tout parcours du
    /// journal par auteur en cours. Rend vrai si une au moins l'a été. Une erreur garde les noms non
    /// enlevés pour l'appel suivant.
    pub(crate) fn remove_withdrawn<S: Store>(
        &mut self,
        store: &mut S,
        registry: &Registry,
    ) -> Result<bool, StoreError> {
        let mut removed = false;
        while let Some(entity) = self.withdrawn.first() {
            removed |= withdraw(store, registry, entity)?;
            self.withdrawn.pop_first();
        }
        Ok(removed)
    }

    fn recompute_entity<S: Store, A: AccessPolicy>(
        &mut self,
        store: &S,
        registry: &Registry,
        access: Option<&A>,
        entity: EntityName,
    ) -> Result<Option<Action>, EngineError> {
        let (action, recalc) = self.preview_recompute(store, registry, access, &entity)?;
        self.commit_recompute(recalc);
        Ok(action)
    }

    /// Intègre `ops`, déjà insérées au journal dans cet ordre, et rend la mise à jour à publier
    /// si la valeur de l'entité a changé.
    pub(crate) fn fold<S: Store>(
        &mut self,
        store: &S,
        entity: &EntityName,
        ops: &[VerifiedOp],
    ) -> Result<Option<EntityUpdate>, EngineError> {
        let Some(Cached { state, .. }) = self.states.get_mut(entity) else {
            return Ok(None);
        };
        let dag = JournalCausality(store);
        let before = state.snapshot();
        for op in ops {
            state.apply(&Entry::of(op), &dag)?;
        }
        Ok(changed(entity, before, state.snapshot()))
    }

    /// Comme [`Self::fold`], en relisant du journal l'entité `state` : une écriture qui vient d'y
    /// entrer peut effacer un ajout bloqué déjà fusionné. En erreur, l'état sort de la
    /// mémoire : il ne porte pas ce qui vient d'entrer.
    pub(crate) fn reread<S: Store, A: AccessPolicy>(
        &mut self,
        store: &S,
        registry: &Registry,
        access: Option<&A>,
        entity: &EntityName,
    ) -> Result<Option<EntityUpdate>, EngineError> {
        let rebuilt = rebuild_state(store, registry, access, entity);
        let Some(Cached { state, .. }) = self.states.get_mut(entity) else {
            return Ok(None);
        };
        match rebuilt {
            Ok(rebuilt) => {
                let before = state.snapshot();
                *state = rebuilt;
                Ok(changed(entity, before, state.snapshot()))
            }
            Err(error) => {
                self.states.remove(entity);
                Err(error)
            }
        }
    }
}

/// La mise à jour à publier quand la valeur de `entity` passe de `before` à `after`.
fn changed(
    entity: &EntityName,
    before: Option<Snapshot>,
    after: Option<Snapshot>,
) -> Option<EntityUpdate> {
    match after {
        Some(snapshot) if Some(&snapshot) != before.as_ref() => Some(EntityUpdate {
            entity: entity.clone(),
            hlc: snapshot.hlc,
            value: snapshot.value,
        }),
        _ => None,
    }
}

/// Ce que vise une mutation d'ensemble ou de dictionnaire : `(élément ou clé, None)`, ou
/// `(clé, Some(élément))` pour un élément d'une clé.
pub(crate) type Target = (Vec<u8>, Option<Vec<u8>>);

/// Ce qu'une mutation fait aux ajouts.
pub(crate) enum Effect {
    /// L'ajout tombe avec sa première cible, ou avec la seconde quand il en a une.
    Adds(Target, Option<Target>),
    Removes(Target),
    Neither,
}

impl Effect {
    pub(crate) fn of(mutation: Mutation) -> Self {
        match mutation {
            Mutation::Add(element) => Self::Adds((element, None), None),
            Mutation::Put { key, .. } => Self::Adds((key, None), None),
            Mutation::AddTo { key, element } => {
                Self::Adds((key.clone(), Some(element)), Some((key, None)))
            }
            Mutation::Remove(element) => Self::Removes((element, None)),
            Mutation::RemoveKey { key } => Self::Removes((key, None)),
            Mutation::DropFrom { key, element } => Self::Removes((key, Some(element))),
            _ => Self::Neither,
        }
    }

    /// Vrai pour un ajout que supprimer `removed` efface.
    pub(crate) fn adds(&self, removed: &Target) -> bool {
        match self {
            Self::Adds(first, second) => first == removed || second.as_ref() == Some(removed),
            Self::Removes(_) | Self::Neither => false,
        }
    }
}

/// Une suppression non bloquée efface aussi, pour le même élément, les ajouts bloqués
/// dont la date est strictement antérieure à la sienne. Ils sont écartés avant la fusion : ce
/// qu'ils descendent reste jugé par les seules règles d'ancêtre.
fn without_erased_adds(
    mut held: LinkedList<VerifiedOp>,
    blocked: &BTreeSet<OpId>,
) -> Result<LinkedList<VerifiedOp>, EngineError> {
    let effect = |op: &VerifiedOp| {
        Mutation::decode(op.op().payload())
            .map(Effect::of)
            .map_err(EngineError::Mutation)
    };
    // La date de la suppression non bloquée la plus récente de chaque cible.
    let mut removed: BTreeMap<Target, Hlc> = BTreeMap::new();
    for op in held.iter().filter(|op| !blocked.contains(&op.id())) {
        if let Effect::Removes(target) = effect(op)? {
            let newest = removed.entry(target).or_insert(op.op().hlc());
            *newest = (*newest).max(op.op().hlc());
        }
    }
    let mut kept = LinkedList::new();
    while let Some(op) = held.pop_front() {
        let added = effect(&op)?;
        let later = |target| removed.get(target).is_some_and(|hlc| *hlc > op.op().hlc());
        let erased = blocked.contains(&op.id())
            && matches!(&added, Effect::Adds(first, second)
                if later(first) || second.as_ref().is_some_and(later));
        if !erased {
            kept.push_back(op);
        }
    }
    Ok(kept)
}

/// Un [`Action::Publish`] par entité fusionnée du journal qui a une valeur, dans l'ordre des noms,
/// sans toucher au cache d'états. Lit tout le journal et garde toutes les valeurs à la fois.
///
/// Une entité dont un contenu est illisible est passée, sans erreur ni action.
pub(crate) fn journal_publications<S: Store, A: AccessPolicy>(
    store: &S,
    registry: &Registry,
    access: Option<&A>,
) -> Result<Vec<Action>, EngineError> {
    let mut entities = BTreeSet::new();
    let mut after = None;
    loop {
        let page = store.sync_keys(after.as_ref(), RECALC_PAGE)?;
        let Some(last) = page.last().copied() else {
            break;
        };
        for key in page {
            if let Some(held) = store.get(&key.id)? {
                if is_merged(held.op().id()) {
                    entities.insert(held.op().id().clone());
                }
            }
        }
        after = Some(last);
    }
    let mut actions = Vec::new();
    for entity in entities {
        match rebuild_state(store, registry, access, &entity) {
            Ok(state) => {
                if let Some(snapshot) = state.snapshot() {
                    actions.push(snapshot_to_action(&entity, Some(snapshot)));
                }
            }
            // La propager ferait échouer tous les événements, sans fin.
            Err(EngineError::Mutation(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(actions)
}

/// Vrai si une révocation écarte l'`obs` que le journal retient pour `entity`. Une règle d'accès,
/// qui peut être annulée, ne compte pas.
fn holds_withdrawn_obs<S: Store>(
    store: &S,
    registry: &Registry,
    entity: &EntityName,
) -> Result<bool, StoreError> {
    Ok(store
        .latest_obs(entity)?
        .is_some_and(|held| registry.is_cut_by_revocation(&held.op().author(), held.op().hlc())))
}

/// Enlève du journal l'`obs` de `entity` qu'une révocation écarte ; vrai si elle l'a été.
pub(crate) fn withdraw<S: Store>(
    store: &mut S,
    registry: &Registry,
    entity: &EntityName,
) -> Result<bool, StoreError> {
    let withdrawn = holds_withdrawn_obs(store, registry, entity)?;
    if withdrawn {
        store.remove_obs(entity)?;
    }
    Ok(withdrawn)
}

/// Enlève du journal les `obs` de `author` qu'une révocation écarte ; vrai si une au moins l'a
/// été.
pub(crate) fn withdraw_authored<S: Store>(
    store: &mut S,
    registry: &Registry,
    author: &PublicKey,
) -> Result<bool, StoreError> {
    let mut removed = false;
    // Le curseur est un nom : enlever pendant le parcours ne fait sauter aucune page.
    let mut after: Option<EntityName> = None;
    loop {
        let page = store.entities_by_author_page(author, after.as_ref(), RECALC_PAGE)?;
        let Some(last) = page.last().cloned() else {
            return Ok(removed);
        };
        for entity in &page {
            removed |= withdraw(store, registry, entity)?;
        }
        after = Some(last);
    }
}

fn is_op_allowed<A: AccessPolicy>(
    registry: &Registry,
    access: Option<&A>,
    op: &VerifiedOp,
) -> bool {
    let author = op.op().author();
    let hlc = op.op().hlc();
    registry.is_authorized(&author, hlc)
        && match access {
            Some(policy) => policy.can_write(&author, op.op().id(), hlc),
            None => registry.can_write(&author, op.op().id(), hlc),
        }
}

/// État de `entity` reconstruit depuis le journal sans les écritures qu'un horizon de révocation
/// ou un préfixe retiré exclut.
fn rebuild_state<S: Store, A: AccessPolicy>(
    store: &S,
    registry: &Registry,
    access: Option<&A>,
    entity: &EntityName,
) -> Result<EntityState, EngineError> {
    let mut cut = CutCount::new(entity);
    rebuild_state_counting(store, registry, access, entity, &mut cut)
}

/// [`rebuild_state`], et montre à `cut` chaque écriture lue. Un ajout bloqué qu'une suppression
/// efface n'entre pas dans l'état.
fn rebuild_state_counting<S: Store, A: AccessPolicy>(
    store: &S,
    registry: &Registry,
    access: Option<&A>,
    entity: &EntityName,
    cut: &mut CutCount,
) -> Result<EntityState, EngineError> {
    // Une liste chaînée : un tableau demanderait un bloc contigu à la taille de l'historique,
    // à côté de l'ancien pendant qu'il grandit.
    let mut held = LinkedList::new();
    for id in store.entity_ops(entity)? {
        let Some(op) = store.get(&id)? else { continue };
        cut.see(registry, op.op());
        if is_op_allowed(registry, access, &op) {
            held.push_back(op);
        } else {
            cut.refuse(registry, id, op.op());
        }
    }
    let blocked = cut.blocked(registry, held.iter());
    if !blocked.is_empty() {
        held = without_erased_adds(held, &blocked)?;
    }
    Ok(EntityState::rebuild(
        entity,
        held.iter().map(Entry::of),
        &JournalCausality(store),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    use alloc::vec;
    use core::cell::Cell;
    use mx_core::{Attestation, Operation, Priority, Signature};
    use mx_crypto::{seal_verified, Ed25519Signer};
    use mx_ports::{AllowAll, Inserted, Signer, SyncKey};
    use mx_store_mem::MemStore;
    use proptest::prelude::*;

    #[test]
    fn snapshot_digest_uses_fnv1a_64() {
        assert_eq!(snapshot_digest(None), None);
        let snap = Snapshot {
            hlc: Hlc::from_raw(42),
            value: b"foobar".to_vec(),
        };
        assert_eq!(
            snapshot_digest(Some(&snap)),
            Some(SnapshotDigest {
                hlc: Hlc::from_raw(42),
                value_hash: 0x8594_4171_f739_67e8,
            })
        );
    }

    #[test]
    fn reloading_an_evicted_entity_removes_its_evicted_digest() {
        let store = MemStore::new();
        let registry = Registry::new("t1", [PublicKey([1; 32])]).expect("théâtre");
        let e1: EntityName = "/t1/c42/state/track/0001".parse().expect("nom");
        let e2: EntityName = "/t1/c42/state/track/0002".parse().expect("nom");
        let mut merged = Merged::new(NonZeroUsize::new(1));

        merged
            .load_state::<_, AllowAll>(&store, &registry, None, &e1)
            .expect("load e1");
        assert!(!merged.evicted_digests.contains_key(&e1));

        merged
            .load_state::<_, AllowAll>(&store, &registry, None, &e2)
            .expect("load e2");
        assert!(merged.evicted_digests.contains_key(&e1));

        merged
            .load_state::<_, AllowAll>(&store, &registry, None, &e1)
            .expect("reload e1");
        assert!(!merged.evicted_digests.contains_key(&e1));
        assert!(merged.evicted_digests.contains_key(&e2));
    }

    #[test]
    fn evicted_digests_is_bounded_to_four_times_capacity_in_lru_order() {
        let store = MemStore::new();
        let registry = Registry::new("t1", [PublicKey([1; 32])]).expect("théâtre");
        let entities: Vec<EntityName> = (1..=7)
            .map(|i| format!("/t1/c42/state/track/{i:04}").parse().expect("nom"))
            .collect();
        let mut merged = Merged::new(NonZeroUsize::new(1));

        // Charger 7 entités avec capacity = 1 évince 6 entités (entities[0..6]) ;
        // le plafond de evicted_digests est 4 × 1 = 4, donc les 2 plus anciennes sont expulsées.
        for entity in &entities {
            merged
                .load_state::<_, AllowAll>(&store, &registry, None, entity)
                .expect("load");
        }

        assert_eq!(merged.evicted_digests.len(), 4);
        assert!(!merged.evicted_digests.contains_key(&entities[0]));
        assert!(!merged.evicted_digests.contains_key(&entities[1]));
        for entity in &entities[2..6] {
            assert!(merged.evicted_digests.contains_key(entity));
        }
    }

    #[test]
    fn updating_existing_evicted_digest_refreshes_last_used_without_exceeding_bound() {
        let mut merged = Merged::new(NonZeroUsize::new(1));
        let entities: Vec<EntityName> = (1..=5)
            .map(|i| format!("/t1/c42/state/track/{i:04}").parse().expect("nom"))
            .collect();
        let initial = Some(SnapshotDigest {
            hlc: Hlc::from_raw(1),
            value_hash: 10,
        });
        let updated = Some(SnapshotDigest {
            hlc: Hlc::from_raw(2),
            value_hash: 20,
        });

        for entity in &entities[0..4] {
            merged.record_evicted_digest(entity.clone(), initial);
        }
        assert_eq!(merged.evicted_digests.len(), 4);

        // Rafraîchir la plus ancienne (entities[0]) met à jour son empreinte et son horloge
        // sans dépasser le plafond ni évincer une autre entrée.
        merged.record_evicted_digest(entities[0].clone(), updated);
        assert_eq!(merged.evicted_digests.len(), 4);
        assert_eq!(
            merged
                .evicted_digests
                .get(&entities[0])
                .map(|entry| entry.digest),
            Some(updated)
        );

        // L'insertion suivante doit donc évincer entities[1] (devenue la plus ancienne) et garder entities[0].
        merged.record_evicted_digest(entities[4].clone(), initial);
        assert_eq!(merged.evicted_digests.len(), 4);
        assert!(merged.evicted_digests.contains_key(&entities[0]));
        assert!(!merged.evicted_digests.contains_key(&entities[1]));
        assert!(merged.evicted_digests.contains_key(&entities[2]));
        assert!(merged.evicted_digests.contains_key(&entities[3]));
        assert!(merged.evicted_digests.contains_key(&entities[4]));
    }

    #[test]
    fn evicted_digests_is_uncapped_when_capacity_is_unbounded_and_dropped_on_reload() {
        let store = MemStore::new();
        let registry = Registry::new("t1", [PublicKey([1; 32])]).expect("théâtre");
        let entities: Vec<EntityName> = (1..=5)
            .map(|i| format!("/t1/c42/state/track/{i:04}").parse().expect("nom"))
            .collect();
        let mut merged = Merged::new(None);

        for entity in &entities {
            merged.record_evicted_digest(entity.clone(), None);
        }
        assert_eq!(merged.evicted_digests.len(), 5);

        merged
            .load_state::<_, AllowAll>(&store, &registry, None, &entities[0])
            .expect("load");
        assert_eq!(merged.evicted_digests.len(), 4);
        assert!(!merged.evicted_digests.contains_key(&entities[0]));
    }

    const ENTITIES: [&str; 5] = [
        "/t1/c42/state/track/0001",
        "/t1/c42/state/set-tags/0001",
        "/t1/c42/state/map-meta/0001",
        "/t1/c42/state/mapset-groups/0001",
        "/t1/c42/obs/pos/0001",
    ];

    /// Registre qui enrôle les deux auteurs des opérations.
    fn registry_with_authors() -> (Registry, [PublicKey; 2]) {
        let admin = Ed25519Signer::from_seed([1; 32]);
        let authors = [[2; 32], [3; 32]].map(|seed| Ed25519Signer::from_seed(seed).public_key());
        let mut registry = Registry::new("t1", [admin.public_key()]).expect("théâtre");
        for (rank, author) in (1_u64..).zip(&authors) {
            let (entity, payload) = mx_registry::enrolment("t1", author).expect("enrôlement");
            let op = Operation::new(
                entity,
                Vec::new(),
                Hlc::from_raw(rank),
                admin.public_key(),
                Priority::Flash,
                payload,
            )
            .expect("state sans parent");
            let (_, verified) = seal_verified(op, &admin).expect("signature");
            registry.admit(&verified).expect("admission");
        }
        (registry, authors)
    }

    fn mutation(entity: &EntityName, choice: u8) -> Vec<u8> {
        let key = vec![choice & 1];
        let element = vec![(choice >> 1) & 1];
        let kind = entity.as_str().split('/').nth(4).expect("type");
        let mutation = match (kind, choice >> 2) {
            _ if entity.class() == DataClass::Obs => return vec![choice],
            (_, 0) => Mutation::NoOp,
            ("set-tags", 1) => Mutation::Remove(element),
            ("set-tags", _) => Mutation::Add(element),
            ("map-meta", 1) => Mutation::RemoveKey { key },
            ("map-meta", _) => Mutation::Put {
                key,
                value: element,
            },
            ("mapset-groups", 1) => Mutation::RemoveKey { key },
            ("mapset-groups", 2) => Mutation::DropFrom { key, element },
            ("mapset-groups", _) => Mutation::AddTo { key, element },
            _ => Mutation::Set(vec![choice]),
        };
        mutation.encode().expect("encodable")
    }

    /// Ce que tire proptest pour une opération : auteur, mutation, parents parmi les
    /// précédentes, identifiant (qui fixe l'ordre de lecture) et filtrage.
    #[derive(Debug, Clone)]
    struct Draft {
        author: bool,
        choice: u8,
        parents: Vec<proptest::sample::Index>,
        id: [u8; 8],
        excluded: bool,
    }

    fn draft() -> impl Strategy<Value = Draft> {
        (
            any::<bool>(),
            0_u8..16,
            proptest::collection::vec(any::<proptest::sample::Index>(), 0..=3),
            any::<[u8; 8]>(),
            proptest::bool::weighted(0.25),
        )
            .prop_map(|(author, choice, parents, id, excluded)| Draft {
                author,
                choice,
                parents,
                id,
                excluded,
            })
    }

    /// Refuse les écritures aux horodatages listés.
    struct Refuse(BTreeSet<Hlc>);

    impl AccessPolicy for Refuse {
        fn can_write(&self, _: &PublicKey, _: &EntityName, hlc: Hlc) -> bool {
            !self.0.contains(&hlc)
        }
    }

    /// Opérations de `drafts` dans un ordre causal, et les horodatages à refuser.
    fn history(
        entity: &EntityName,
        authors: [PublicKey; 2],
        drafts: &[Draft],
    ) -> (Vec<VerifiedOp>, Refuse) {
        let mut ops: Vec<VerifiedOp> = Vec::new();
        let mut refused = BTreeSet::new();
        for (rank, draft) in (0_u8..).zip(drafts) {
            let parents: BTreeSet<OpId> = draft
                .parents
                .iter()
                .filter(|_| entity.class() == DataClass::State && !ops.is_empty())
                .map(|index| ops[index.index(ops.len())].id())
                .collect();
            let hlc = Hlc::from_raw(100 + u64::from(rank));
            let op = Operation::new(
                entity.clone(),
                parents.into_iter().collect(),
                hlc,
                authors[usize::from(draft.author)],
                Priority::Routine,
                mutation(entity, draft.choice),
            )
            .expect("opération");
            let mut id = [rank; 32];
            id[..8].copy_from_slice(&draft.id);
            ops.push(VerifiedOp::assume_verified(
                OpId(id),
                op,
                Attestation::Unit(Signature([0; 64])),
            ));
            if draft.excluded {
                refused.insert(hlc);
            }
        }
        (ops, Refuse(refused))
    }

    proptest! {
        #[test]
        fn rebuild_state_equals_the_state_built_from_one_slice_of_allowed_ops(
            which in 0..ENTITIES.len(),
            drafts in proptest::collection::vec(draft(), 0..24),
        ) {
            let (registry, authors) = registry_with_authors();
            let entity: EntityName = ENTITIES[which].parse().expect("nom");
            let (ops, refused) = history(&entity, authors, &drafts);
            let mut store = MemStore::new();
            for op in &ops {
                store.insert(op.clone()).expect("insertion");
            }

            // Ancienne construction : toutes les opérations gardées dans un seul tableau. Le
            // journal ne garde qu'une `obs` par entité.
            let kept: BTreeSet<OpId> = store.entity_ops(&entity).expect("identifiants").into_iter().collect();
            let held: Vec<&VerifiedOp> = ops
                .iter()
                .filter(|op| kept.contains(&op.id()) && !refused.0.contains(&op.op().hlc()))
                .collect();
            let expected = EntityState::rebuild(
                &entity,
                held.iter().copied().map(Entry::of),
                &JournalCausality(&store),
            )
            .expect("référence");

            let actual = rebuild_state(&store, &registry, Some(&refused), &entity).expect("état");
            prop_assert_eq!(actual, expected);
        }
    }

    /// Journal qui compte les lectures d'opérations.
    #[derive(Default)]
    struct CountingStore {
        inner: MemStore,
        reads: Cell<usize>,
    }

    impl Store for CountingStore {
        fn commit(&mut self) -> Result<(), StoreError> {
            self.inner.commit()
        }

        fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
            self.inner.remove_obs(entity)
        }

        fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
            self.inner.insert(op)
        }
        fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
            self.reads.set(self.reads.get() + 1);
            self.inner.get(id)
        }
        fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
            self.inner.heads(entity)
        }
        fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
            self.inner.latest_obs(entity)
        }
        fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
            self.inner.missing_parents()
        }
        fn sync_keys(
            &self,
            after: Option<&SyncKey>,
            limit: usize,
        ) -> Result<Vec<SyncKey>, StoreError> {
            self.inner.sync_keys(after, limit)
        }
        fn entity_ops(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
            self.inner.entity_ops(entity)
        }
    }

    #[test]
    fn rebuild_state_reads_the_journal_twice_per_operation_of_a_chain() {
        let (registry, [author, _]) = registry_with_authors();
        let entity: EntityName = ENTITIES[0].parse().expect("nom");
        for ops in [1_u64, 20, 200] {
            let mut store = CountingStore::default();
            let mut parents = Vec::new();
            for rank in 0..ops {
                let op = Operation::new(
                    entity.clone(),
                    parents,
                    Hlc::from_raw(100 + rank),
                    author,
                    Priority::Routine,
                    Mutation::Set(rank.to_be_bytes().to_vec())
                        .encode()
                        .expect("encodable"),
                )
                .expect("opération");
                let mut id = [0; 32];
                id[..8].copy_from_slice(&rank.to_be_bytes());
                parents = vec![OpId(id)];
                store
                    .insert(VerifiedOp::assume_verified(
                        OpId(id),
                        op,
                        Attestation::Unit(Signature([0; 64])),
                    ))
                    .expect("insertion");
            }

            rebuild_state(&store, &registry, Some(&AllowAll), &entity).expect("état");
            // Une lecture pour charger l'opération, une pour ses parents à la fusion.
            let expected = usize::try_from(2 * ops).expect("petit");
            assert_eq!(store.reads.get(), expected, "N={ops}");
        }
    }
}
