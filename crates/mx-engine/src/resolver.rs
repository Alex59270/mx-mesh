use alloc::vec::Vec;

use mx_core::{
    AuthorFingerprint, EntityName, OpId, ParentPrefix, PublicKey, ShortNameId, TryResolver,
};
use mx_ports::{Store, StoreError};
use mx_registry::Registry;

use crate::names::NameTable;

/// Résolveur de l'ouverture d'une trame : les noms du dictionnaire, les auteurs du registre,
/// les parents du journal. Toute panne de stockage est propagée directement comme
/// [`StoreError`].
#[derive(Debug)]
pub(crate) struct EngineResolver<'a, S> {
    names: &'a NameTable,
    registry: &'a Registry,
    store: &'a S,
}

impl<'a, S: Store> EngineResolver<'a, S> {
    pub(crate) fn new(names: &'a NameTable, registry: &'a Registry, store: &'a S) -> Self {
        Self {
            names,
            registry,
            store,
        }
    }
}

impl<S: Store> TryResolver for EngineResolver<'_, S> {
    type Error = StoreError;

    fn author_candidates(
        &self,
        fingerprint: AuthorFingerprint,
    ) -> Result<Vec<PublicKey>, StoreError> {
        Ok(self.registry.author_candidates(fingerprint))
    }

    fn name_candidates(&self, short: ShortNameId) -> Result<Vec<EntityName>, StoreError> {
        Ok(self.names.name_candidates(short))
    }

    fn parent_candidates(&self, prefix: ParentPrefix) -> Result<Vec<OpId>, StoreError> {
        self.store.ops_by_prefix(prefix)
    }
}
