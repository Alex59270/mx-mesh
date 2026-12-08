//! Fixtures partagées : l'`obs` de référence de FORMAT annexe A, un registre et des clés.

use std::cell::Cell;
use std::rc::Rc;

use mx_core::{
    EntityName, Envelope, Hlc, Map, OpId, Operation, Priority, PublicKey, Value, VerifiedOp,
};
use mx_crypto::{key_fingerprint, open, seal, Ed25519Signer};
use mx_ports::{Inserted, Signer, Store, StoreError, SyncKey};
use mx_registry::Registry;
use mx_store_mem::MemStore;

pub(crate) const REFERENCE_SEED: [u8; 32] = [0x07; 32];
pub(crate) const REFERENCE_NAME: &str = "/t1/c42/obs/track/7f3a";
pub(crate) const REFERENCE_HLC: u64 = 0x019b_76da_a800_0000;
pub(crate) const ADMIN_SEED: [u8; 32] = [0xa1; 32];

pub(crate) fn signer(seed: [u8; 32]) -> Ed25519Signer {
    Ed25519Signer::from_seed(seed)
}

pub(crate) fn name(text: &str) -> EntityName {
    text.parse().expect("nom conforme")
}

pub(crate) fn reference_obs() -> Operation {
    obs_at(
        REFERENCE_SEED,
        REFERENCE_NAME,
        REFERENCE_HLC,
        vec![0x22; 32],
    )
}

pub(crate) fn obs_at(seed: [u8; 32], entity: &str, hlc: u64, payload: Vec<u8>) -> Operation {
    Operation::new(
        name(entity),
        Vec::new(),
        Hlc::from_raw(hlc),
        signer(seed).public_key(),
        Priority::Routine,
        payload,
    )
    .expect("obs sans parent")
}

pub(crate) fn state_at(
    seed: [u8; 32],
    entity: &str,
    hlc: u64,
    parents: Vec<OpId>,
    payload: Vec<u8>,
) -> Operation {
    Operation::new(
        name(entity),
        parents,
        Hlc::from_raw(hlc),
        signer(seed).public_key(),
        Priority::Routine,
        payload,
    )
    .expect("state d'au plus 3 parents")
}

pub(crate) fn stored_ops<S: Store>(store: &S) -> Vec<VerifiedOp> {
    store
        .sync_keys(None, usize::MAX)
        .expect("lecture")
        .iter()
        .map(|key| {
            store
                .get(&key.id)
                .expect("lecture")
                .expect("clé de réconciliation d'une opération stockée")
        })
        .collect()
}

pub(crate) fn sealed(op: &Operation, seed: [u8; 32]) -> Envelope {
    seal(op, &signer(seed)).expect("auteur du signataire")
}

fn enrolment(target: &PublicKey) -> VerifiedOp {
    let mut content = Map::new();
    content.insert(Value::Unsigned(0), Value::Unsigned(0));
    content.insert(Value::Unsigned(2), Value::Bytes(target.0.to_vec()));
    let admin = signer(ADMIN_SEED);
    let op = Operation::new(
        name(&format!("/t1/_mx/state/key/{}", key_fingerprint(target))),
        Vec::new(),
        Hlc::from_raw(1_000),
        admin.public_key(),
        Priority::Flash,
        Value::Map(content).encode().expect("contenu encodable"),
    )
    .expect("state sans parent");
    open(seal(&op, &admin).expect("auteur du signataire")).expect("signature valide")
}

/// Registre du théâtre `t1` d'administrateur `ADMIN_SEED`, qui enrôle `keys`.
pub(crate) fn registry_enrolling(keys: &[PublicKey]) -> Registry {
    let mut registry =
        Registry::new("t1", [signer(ADMIN_SEED).public_key()]).expect("théâtre valide");
    for key in keys {
        registry.admit(&enrolment(key)).expect("enrôlement valide");
    }
    registry
}

pub(crate) fn stored<S: Store>(store: &S) -> usize {
    store.sync_keys(None, usize::MAX).expect("lecture").len()
}

/// `MemStore` dont l'insertion échoue tant que `fail` vaut vrai.
#[derive(Debug)]
pub(crate) struct FlakyStore {
    inner: MemStore,
    pub(crate) fail: Rc<Cell<bool>>,
}

impl FlakyStore {
    pub(crate) fn new(fail: Rc<Cell<bool>>) -> Self {
        Self {
            inner: MemStore::new(),
            fail,
        }
    }
}

impl Store for FlakyStore {
    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        if self.fail.get() {
            return Err(StoreError::Corrupted);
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

    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        self.inner.missing_parents()
    }

    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        self.inner.sync_keys(after, limit)
    }
}
