use std::cell::RefCell;

use mx_core::{
    AuthorFingerprint, EntityName, OpId, ParentPrefix, PublicKey, Resolver, ShortNameId,
};
use mx_crypto::NameDictionary;
use mx_dag::{parents_by_prefix, DagError};
use mx_ports::Store;
use mx_registry::Registry;

/// Résolveur de l'ouverture d'une trame : les noms du dictionnaire, les auteurs du registre,
/// les parents du journal. Une panne du stockage rend une liste vide et se lit ensuite par
/// [`Self::failure`] ; l'appelant ne doit pas interpréter le résultat avant de l'avoir lue.
#[derive(Debug)]
pub(crate) struct EngineResolver<'a, S> {
    names: &'a NameDictionary,
    registry: &'a Registry,
    store: &'a S,
    failure: RefCell<Option<DagError>>,
}

impl<'a, S: Store> EngineResolver<'a, S> {
    pub(crate) fn new(names: &'a NameDictionary, registry: &'a Registry, store: &'a S) -> Self {
        Self {
            names,
            registry,
            store,
            failure: RefCell::new(None),
        }
    }

    pub(crate) fn failure(&self) -> Option<DagError> {
        self.failure.take()
    }
}

impl<S: Store> Resolver for EngineResolver<'_, S> {
    fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey> {
        self.registry.author_candidates(fingerprint)
    }

    fn name_candidates(&self, short: ShortNameId) -> Vec<EntityName> {
        self.names.name_candidates(short)
    }

    fn parent_candidates(&self, prefix: ParentPrefix) -> Vec<OpId> {
        parents_by_prefix(self.store, prefix).unwrap_or_else(|error| {
            *self.failure.borrow_mut() = Some(error);
            Vec::new()
        })
    }
}
