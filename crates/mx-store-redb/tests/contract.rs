//! La suite de contrat commune des `Store`, sur le journal sur disque.

mod common;
#[path = "../../mx-store-mem/tests/contract/mod.rs"]
mod contract;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use common::{open, Scratch};
use mx_core::{EntityName, Hlc, OpId, ParentPrefix, Priority, PublicKey, VerifiedOp};
use mx_ports::{Inserted, Store, StoreError, SyncDigest, SyncKey, SyncRange};
use mx_store_redb::RedbStore;

#[test]
fn the_contract_holds_on_an_open_journal() {
    let scratch = Scratch::new();
    contract::run_all(|| open(&scratch.path()));
}

#[test]
fn the_contract_holds_on_a_reopened_journal() {
    let scratch = Scratch::new();
    let reopenings = Cell::new(0_usize);
    contract::run_all(|| Reopened::new(scratch.path(), &reopenings));
    assert!(reopenings.get() > 17, "{} réouvertures", reopenings.get());
}

/// Journal fermé puis rouvert avant la première lecture qui suit une insertion. Une opération
/// forgée, que la suite de contrat n'emploie que pour ranger deux identifiants sous un même
/// préfixe, ne passe pas la vérification : le journal qui en porte une reste ouvert.
struct Reopened<'a> {
    path: PathBuf,
    store: RefCell<Option<RedbStore>>,
    stale: Cell<bool>,
    forged: Cell<bool>,
    reopenings: &'a Cell<usize>,
}

impl<'a> Reopened<'a> {
    fn new(path: PathBuf, reopenings: &'a Cell<usize>) -> Self {
        Self {
            store: RefCell::new(Some(open(&path))),
            path,
            stale: Cell::new(false),
            forged: Cell::new(false),
            reopenings,
        }
    }

    fn read<T>(&self, query: impl FnOnce(&RedbStore) -> T) -> T {
        if self.stale.replace(false) && !self.forged.get() {
            let mut store = self.store.borrow_mut();
            // Le verrou du fichier tombe avec l'ancien `Store`.
            drop(store.take());
            *store = Some(open(&self.path));
            self.reopenings.set(self.reopenings.get() + 1);
        }
        query(self.store.borrow().as_ref().expect("ouvert"))
    }
}

impl Store for Reopened<'_> {
    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        if mx_crypto::open(op.to_envelope()).as_ref() != Ok(&op) {
            self.forged.set(true);
        }
        self.stale.set(true);
        self.store.get_mut().as_mut().expect("ouvert").insert(op)
    }

    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        self.read(|store| store.get(id))
    }

    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.read(|store| store.heads(entity))
    }

    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        self.read(|store| store.latest_obs(entity))
    }

    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        self.read(RedbStore::missing_parents)
    }

    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        self.read(|store| store.sync_keys(after, limit))
    }

    fn ops_by_prefix(&self, prefix: ParentPrefix) -> Result<Vec<OpId>, StoreError> {
        self.read(|store| store.ops_by_prefix(prefix))
    }

    fn entity_ops(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.read(|store| store.entity_ops(entity))
    }

    fn entities_by_author(&self, author: &PublicKey) -> Result<Vec<EntityName>, StoreError> {
        self.read(|store| store.entities_by_author(author))
    }

    fn entities_by_author_page(
        &self,
        author: &PublicKey,
        after: Option<&EntityName>,
        limit: usize,
    ) -> Result<Vec<EntityName>, StoreError> {
        self.read(|store| store.entities_by_author_page(author, after, limit))
    }

    fn sync_keys_by_priority(
        &self,
        priority: Priority,
        after: Option<&SyncKey>,
        limit: usize,
    ) -> Result<Vec<SyncKey>, StoreError> {
        self.read(|store| store.sync_keys_by_priority(priority, after, limit))
    }

    fn sync_digest(&self, range: SyncRange, priority: Priority) -> Result<SyncDigest, StoreError> {
        self.read(|store| store.sync_digest(range, priority))
    }

    fn max_local_hlc(&self, author: &PublicKey) -> Result<Option<Hlc>, StoreError> {
        self.read(|store| store.max_local_hlc(author))
    }
}
