use alloc::collections::BTreeMap;
use alloc::vec::Vec;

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
#[derive(Debug, Default)]
pub(crate) struct Merged {
    states: BTreeMap<EntityName, EntityState>,
}

pub(crate) fn is_merged(entity: &EntityName) -> bool {
    match entity.class() {
        DataClass::Obs => true,
        DataClass::State => entity.cell() != RESERVED_CELL,
        DataClass::Order => false,
    }
}

impl Merged {
    /// Charge l'état de `entity` depuis le journal s'il n'est pas en mémoire. À appeler avant
    /// d'insérer une opération de `entity`.
    pub(crate) fn load<S: Store>(
        &mut self,
        store: &S,
        registry: &Registry,
        entity: &EntityName,
    ) -> Result<(), EngineError> {
        if self.states.contains_key(entity) {
            return Ok(());
        }
        let state = if entity.class() == DataClass::State {
            rebuild_state(store, Some(registry), entity)?
        } else {
            // Le port `Store` rend `AlreadyPresent` pour une `obs` plus ancienne que la dernière
            // connue : toute `obs` appliquée est la plus récente, l'état vide suffit.
            EntityState::new(entity).map_err(StateError::from)?
        };
        self.states.insert(entity.clone(), state);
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
            let before = match self.states.get(&entity) {
                Some(state) => state.snapshot(),
                None => rebuild_state(store, None, &entity)?.snapshot(),
            };
            let state = rebuild_state(store, Some(registry), &entity)?;
            let after = state.snapshot();
            self.states.insert(entity.clone(), state);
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
        let Some(state) = self.states.get_mut(entity) else {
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
    let ids = match entity.class() {
        DataClass::Obs => store
            .latest_obs(entity)?
            .map(|op| op.id())
            .into_iter()
            .collect(),
        _ => store.entity_ops(entity)?,
    };
    for id in ids {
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
