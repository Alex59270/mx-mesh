use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use mx_core::{DataClass, EntityName, OpId, PublicKey, VerifiedOp};
use mx_crdt::{Causality, EntityState, Entry, StateError};
use mx_ports::{EntityUpdate, Store, StoreError};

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
        }
    }

    fn evict_oldest(&mut self) -> bool {
        let Some(oldest) = self
            .states
            .iter()
            .min_by_key(|(_, cached)| cached.last_used)
            .map(|(name, _)| name.clone())
        else {
            return false;
        };
        self.states.remove(&oldest).is_some()
    }

    /// Retient `op`, une `obs` appliquée sans être stockée, si elle est plus récente que celle
    /// déjà retenue pour son entité.
    pub(crate) fn keep_unstored(&mut self, op: VerifiedOp) {
        let entity = op.op().id().clone();
        let newer = self
            .unstored
            .get(&entity)
            .is_none_or(|kept| op.op().hlc() > kept.op().hlc());
        if newer {
            self.unstored.insert(entity, op);
        }
    }

    /// Oublie l'`obs` retenue de `entity` : une `obs` stockée plus récente la remplace.
    pub(crate) fn forget_unstored(&mut self, entity: &EntityName) {
        self.unstored.remove(entity);
    }

    pub(crate) fn len(&self) -> usize {
        self.states.len()
    }

    /// Charge l'état de `entity` depuis le journal s'il n'est pas en mémoire. À appeler avant
    /// d'insérer une opération de `entity`.
    pub(crate) fn load<S: Store>(
        &mut self,
        store: &S,
        registry: &Registry,
        entity: &EntityName,
    ) -> Result<(), EngineError> {
        self.tick = self.tick.next();
        if let Some(cached) = self.states.get_mut(entity) {
            cached.last_used = self.tick;
            return Ok(());
        }
        let state = if entity.class() == DataClass::State {
            rebuild_state(store, Some(registry), entity)?
        } else {
            // Le port `Store` rend `AlreadyPresent` pour une `obs` plus ancienne que la dernière
            // connue : l'état part de la dernière `obs` appliquée sans être stockée, s'il y en a.
            let mut state = EntityState::new(entity).map_err(StateError::from)?;
            if let Some(op) = self.unstored.get(entity) {
                if !registry.is_revoked_at(&op.op().author(), op.op().hlc()) {
                    state.apply(&Entry::of(op), &JournalCausality(store))?;
                }
            }
            state
        };
        if let Some(capacity) = self.capacity {
            while self.states.len() >= capacity.get() && self.evict_oldest() {}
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

    /// Recalcule les entités de `author` sans ses écritures au-delà de son horizon de révocation,
    /// et rend ce qui change pour l'hôte.
    pub(crate) fn recompute<S: Store>(
        &mut self,
        store: &S,
        registry: &Registry,
        author: &PublicKey,
    ) -> Result<Vec<Action>, EngineError> {
        let mut actions = Vec::new();
        for entity in store.entities_by_author(author)? {
            if !is_merged(&entity) {
                continue;
            }
            let cached = self.states.get_mut(&entity);
            let before = match &cached {
                Some(cached) => cached.state.snapshot(),
                None => rebuild_state(store, None, &entity)?.snapshot(),
            };
            let state = rebuild_state(store, Some(registry), &entity)?;
            let after = state.snapshot();
            if let Some(cached) = cached {
                cached.state = state;
            }
            if after == before {
                continue;
            }
            actions.push(match after {
                Some(snapshot) => Action::Publish(EntityUpdate {
                    entity,
                    hlc: snapshot.hlc,
                    value: snapshot.value,
                }),
                None => Action::Retract(entity),
            });
        }
        Ok(actions)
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

/// État de `entity` reconstruit depuis le journal ; avec `registry`, sans les écritures qu'un
/// horizon de révocation exclut.
fn rebuild_state<S: Store>(
    store: &S,
    registry: Option<&Registry>,
    entity: &EntityName,
) -> Result<EntityState, EngineError> {
    let mut held = Vec::new();
    for id in store.entity_ops(entity)? {
        let Some(op) = store.get(&id)? else { continue };
        let revoked = registry
            .is_some_and(|registry| registry.is_revoked_at(&op.op().author(), op.op().hlc()));
        if !revoked {
            held.push(op);
        }
    }
    Ok(EntityState::rebuild(
        entity,
        held.iter().map(Entry::of),
        &JournalCausality(store),
    )?)
}
