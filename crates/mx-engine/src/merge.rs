use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use mx_core::{DataClass, EntityName, OpId, VerifiedOp};
use mx_crdt::{Causality, EntityState, Entry, StateError};
use mx_ports::{EntityUpdate, Store, StoreError};

use crate::engine::EngineError;
use mx_registry::RESERVED_CELL;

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
        entity: &EntityName,
    ) -> Result<(), EngineError> {
        if self.states.contains_key(entity) {
            return Ok(());
        }
        let dag = JournalCausality(store);
        let state = match entity.class() {
            DataClass::State if !store.heads(entity)?.is_empty() => {
                let mut held = Vec::new();
                for id in store.entity_ops(entity)? {
                    held.extend(store.get(&id)?);
                }
                EntityState::rebuild(entity, held.iter().map(Entry::of), &dag)?
            }
            DataClass::Obs => {
                let mut state = EntityState::new(entity).map_err(StateError::from)?;
                if let Some(latest) = store.latest_obs(entity)? {
                    state.apply(&Entry::of(&latest), &dag)?;
                }
                state
            }
            _ => EntityState::new(entity).map_err(StateError::from)?,
        };
        self.states.insert(entity.clone(), state);
        Ok(())
    }

    /// Intègre `ops`, déjà insérées au journal dans cet ordre, et rend la mise à jour à publier
    /// si la valeur de l'entité a changé.
    pub(crate) fn fold<S: Store>(
        &mut self,
        store: &S,
        entity: &EntityName,
        ops: &[VerifiedOp],
    ) -> Result<Option<EntityUpdate>, EngineError> {
        self.load(store, entity)?;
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
