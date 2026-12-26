use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use mx_core::{DataClass, EntityName, OpId, PublicKey, VerifiedOp};
use mx_crdt::{Causality, EntityState, Entry, StateError};
use mx_ports::{AccessPolicy, EntityUpdate, Store, StoreError};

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
    capacity: Option<NonZeroUsize>,
    tick: Tick,
    unstored: BTreeMap<EntityName, VerifiedOp>,
    awaiting: BTreeMap<PublicKey, RecalcCursor>,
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
}

/// Recalcul calculé mais pas encore appliqué : une erreur du journal laisse l'état, le cache et
/// les curseurs tels qu'avant l'appel.
struct PendingRecalc {
    entity: EntityName,
    state: Option<EntityState>,
    drop_unstored: bool,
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
            capacity,
            tick: Tick(0),
            unstored: BTreeMap::new(),
            awaiting: BTreeMap::new(),
        }
    }

    fn evict_oldest(&mut self) {
        let oldest = self
            .states
            .iter()
            .min_by_key(|(_, cached)| cached.last_used)
            .map(|(name, _)| name.clone());
        if let Some(oldest) = oldest {
            self.states.remove(&oldest);
        }
    }

    /// Retient `op`, une `obs` appliquée sans être stockée et qui a changé l'état de son entité.
    pub(crate) fn keep_unstored(&mut self, op: VerifiedOp) {
        self.unstored.insert(op.op().id().clone(), op);
    }

    /// Oublie l'`obs` non stockée retenue pour `entity` quand une `obs` plus récente est stockée.
    pub(crate) fn clear_unstored(&mut self, entity: &EntityName) {
        self.unstored.remove(entity);
    }

    pub(crate) fn len(&self) -> usize {
        self.states.len()
    }

    pub(crate) fn awaiting_len(&self) -> usize {
        self.awaiting.values().fold(0usize, |total, cursor| {
            total.saturating_add(cursor.remaining)
        })
    }

    /// Charge l'état de `entity` depuis le journal s'il n'est pas en mémoire. À appeler avant
    /// d'insérer une opération de `entity`. Une entité en attente de recalcul est d'abord
    /// recalculée, hors budget : l'action à publier, s'il y en a une, est rendue.
    pub(crate) fn load<S: Store, A: AccessPolicy>(
        &mut self,
        store: &S,
        registry: &Registry,
        access: Option<&A>,
        entity: &EntityName,
    ) -> Result<Option<Action>, EngineError> {
        let recalculated = if let Some(author) = self.awaits_recalc(store, entity)? {
            let action = self.recompute_entity(store, registry, access, entity.clone())?;
            self.mark_recalculated(&author, entity);
            action
        } else {
            None
        };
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

    fn mark_recalculated(&mut self, author: &PublicKey, entity: &EntityName) {
        if let Some(cursor) = self.awaiting.get_mut(author) {
            if cursor.unstored.remove(entity) {
                cursor.remaining = cursor.remaining.saturating_sub(1);
                return;
            }
            if cursor.done.len() < cursor.bound {
                cursor.done.insert(entity.clone());
                cursor.remaining = cursor.remaining.saturating_sub(1);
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
        self.tick = self.tick.next();
        if let Some(cached) = self.states.get_mut(entity) {
            cached.last_used = self.tick;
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
    /// du journal.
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
        if let Some(cursor) = self.awaiting.get_mut(author) {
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
                    let (action, state, drop_unstored) =
                        self.preview_recompute(store, registry, access, &entity)?;
                    actions.extend(action);
                    pending.push(PendingRecalc {
                        entity: entity.clone(),
                        state,
                        drop_unstored,
                    });
                    cursor.remaining = cursor.remaining.saturating_sub(1);
                    remaining_budget = remaining_budget.saturating_sub(1);
                }
                cursor.after = Some(entity);
            }
            while remaining_budget > 0 {
                let Some(entity) = cursor.unstored.pop_first() else {
                    break;
                };
                let (action, state, drop_unstored) =
                    self.preview_recompute(store, registry, access, &entity)?;
                actions.extend(action);
                pending.push(PendingRecalc {
                    entity,
                    state,
                    drop_unstored,
                });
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
            self.commit_recompute(&recalc.entity, recalc.state, recalc.drop_unstored);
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
    ) -> Result<(Option<Action>, Option<EntityState>, bool), EngineError> {
        let cached = self.states.get(entity);
        let mut state = rebuild_state(store, registry, access, entity)?;
        let mut drop_unstored = false;
        if entity.class() == DataClass::Obs {
            if let Some(op) = self.unstored.get(entity) {
                if is_op_allowed(registry, access, op) {
                    state.apply(&Entry::of(op), &JournalCausality(store))?;
                } else {
                    drop_unstored = true;
                }
            }
        }
        let after = state.snapshot();
        let action = match cached {
            Some(cached) if after == cached.state.snapshot() => None,
            _ => Some(match after {
                Some(snapshot) => Action::Publish(EntityUpdate {
                    entity: entity.clone(),
                    hlc: snapshot.hlc,
                    value: snapshot.value,
                }),
                None => Action::Retract(entity.clone()),
            }),
        };
        Ok((action, cached.is_some().then_some(state), drop_unstored))
    }

    fn commit_recompute(
        &mut self,
        entity: &EntityName,
        state: Option<EntityState>,
        drop_unstored: bool,
    ) {
        if drop_unstored {
            self.unstored.remove(entity);
        }
        if let (Some(cached), Some(state)) = (self.states.get_mut(entity), state) {
            cached.state = state;
        }
    }

    fn recompute_entity<S: Store, A: AccessPolicy>(
        &mut self,
        store: &S,
        registry: &Registry,
        access: Option<&A>,
        entity: EntityName,
    ) -> Result<Option<Action>, EngineError> {
        let (action, state, drop_unstored) =
            self.preview_recompute(store, registry, access, &entity)?;
        self.commit_recompute(&entity, state, drop_unstored);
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
        let after = state.snapshot();
        Ok(match after {
            Some(snapshot) if Some(&snapshot) != before.as_ref() => Some(EntityUpdate {
                entity: entity.clone(),
                hlc: snapshot.hlc,
                value: snapshot.value,
            }),
            _ => None,
        })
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
    let mut held = Vec::new();
    for id in store.entity_ops(entity)? {
        let Some(op) = store.get(&id)? else { continue };
        if is_op_allowed(registry, access, &op) {
            held.push(op);
        }
    }
    Ok(EntityState::rebuild(
        entity,
        held.iter().map(Entry::of),
        &JournalCausality(store),
    )?)
}
