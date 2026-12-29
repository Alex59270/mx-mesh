//! Voisin d'un nœud testé, qui écrit ce que le test lui donne, et journal en mémoire dont les
//! insertions échouent sur commande.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;

use matrix::mx_core::{EntityName, Envelope, Hlc, NodeId, OpId, Priority, PublicKey, VerifiedOp};
use matrix::mx_crypto::open;
use matrix::mx_registry::Registry;
use matrix::ports::{
    Adapter, EntityUpdate, Inserted, LocalWrite, Store, StoreError, SyncDigest, SyncKey, SyncRange,
};
use matrix::{Node, NodeBuilder, NodeConfig};
use mx_store_mem::MemStore;

use crate::wire::Wire;

/// Écritures qu'un voisin fera à son prochain pas.
#[derive(Debug, Default, Clone)]
pub(crate) struct Writes(pub(crate) Rc<RefCell<VecDeque<LocalWrite>>>);

impl Adapter for Writes {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        self.0.borrow_mut().pop_front()
    }

    fn publish(&mut self, _update: EntityUpdate) {}
}

/// Le registre que porte le fichier des droits `path`, du théâtre `t1`.
fn registry(path: &Path) -> Registry {
    let rights = mx_node::Rights::from_file(path).expect("droits");
    let text = std::fs::read_to_string(path).expect("droits");
    let file: toml::Table = toml::from_str(&text).expect("TOML");
    let mut registry = Registry::new("t1", rights.anchor().iter().copied()).expect("registre");
    for operation in file["operations"].as_array().expect("liste") {
        let hex = operation.as_str().expect("texte");
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadécimal"))
            .collect();
        let op = open(Envelope::decode(&bytes).expect("enveloppe")).expect("signature");
        registry.admit(&op).expect("admise");
    }
    registry
}

/// Nœud d'identité `identity`, voisin de `neighbor`, aux droits de `rights`, journal `store`.
pub(crate) fn peer(
    identity: &Path,
    rights: &Path,
    neighbor: PublicKey,
    wire: Wire,
    store: MemStore,
) -> (Node<Writes, Wire>, Writes) {
    let writes = Writes::default();
    let text = format!("[node]\nidentity = {identity:?}\n");
    let node = NodeBuilder::new(NodeConfig::from_toml(&text).expect("configuration"))
        .adapter(writes.clone())
        .transport(wire)
        .store(store)
        .registry(registry(rights))
        .neighbor(NodeId(neighbor.0))
        .build()
        .expect("voisin");
    (node, writes)
}

/// [`MemStore`] dont les insertions échouent une fois `left` à zéro, et les validations une fois
/// `unsynced` vrai.
#[derive(Default)]
pub(crate) struct Failing {
    pub(crate) inner: MemStore,
    pub(crate) left: Rc<Cell<Option<usize>>>,
    pub(crate) unsynced: Rc<Cell<bool>>,
}

impl Store for Failing {
    fn commit(&mut self) -> Result<(), StoreError> {
        if self.unsynced.get() {
            return Err(StoreError::Backend("disque plein".to_owned()));
        }
        self.inner.commit()
    }

    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        match self.left.get() {
            Some(0) => return Err(StoreError::Backend("disque plein".to_owned())),
            left => self.left.set(left.map(|left| left - 1)),
        }
        self.inner.insert(op)
    }
    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        self.inner.get(id)
    }
    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.inner.heads(entity)
    }
    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        self.inner.latest_obs(entity)
    }
    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
        self.inner.remove_obs(entity)
    }
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        self.inner.missing_parents()
    }
    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        self.inner.sync_keys(after, limit)
    }
    fn sync_keys_by_priority(
        &self,
        priority: Priority,
        after: Option<&SyncKey>,
        limit: usize,
    ) -> Result<Vec<SyncKey>, StoreError> {
        self.inner.sync_keys_by_priority(priority, after, limit)
    }
    fn sync_digest(&self, range: SyncRange, priority: Priority) -> Result<SyncDigest, StoreError> {
        self.inner.sync_digest(range, priority)
    }
    fn max_local_hlc(&self, author: &PublicKey) -> Result<Option<Hlc>, StoreError> {
        self.inner.max_local_hlc(author)
    }
}
