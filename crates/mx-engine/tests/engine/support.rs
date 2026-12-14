//! Fixtures partagées : l'`obs` de référence de FORMAT annexe A, un registre et des clés.

use std::cell::Cell;
use std::rc::Rc;

use mx_core::{
    AuthorFingerprint, EntityName, Envelope, Hlc, Map, OpId, Operation, ParentPrefix, Priority,
    PublicKey, Resolver, ShortNameId, Value, VerifiedOp,
};
use mx_crypto::{
    author_fingerprint, key_fingerprint, name_short_id, open, open_compressed, seal, Ed25519Signer,
};
use mx_engine::{decode_frame, FrameBody};
use mx_ports::{Frame, Inserted, Signer, Store, StoreError, SyncKey};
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

pub(crate) fn registry_op(
    author_seed: [u8; 32],
    target: &PublicKey,
    content: Map,
    hlc: u64,
    parents: Vec<OpId>,
) -> Operation {
    Operation::new(
        name(&format!("/t1/_mx/state/key/{}", key_fingerprint(target))),
        parents,
        Hlc::from_raw(hlc),
        signer(author_seed).public_key(),
        Priority::Flash,
        Value::Map(content).encode().expect("contenu encodable"),
    )
    .expect("state d'au plus 3 parents")
}

pub(crate) fn enrolment_op(target: &PublicKey, hlc: u64) -> Operation {
    enrolment_op_by(ADMIN_SEED, target, hlc)
}

pub(crate) fn enrolment_op_by(author_seed: [u8; 32], target: &PublicKey, hlc: u64) -> Operation {
    let mut content = Map::new();
    content.insert(Value::Unsigned(0), Value::Unsigned(0));
    content.insert(Value::Unsigned(2), Value::Bytes(target.0.to_vec()));
    registry_op(author_seed, target, content, hlc, Vec::new())
}

pub(crate) fn revocation_op(
    target: &PublicKey,
    horizon: u64,
    hlc: u64,
    parents: Vec<OpId>,
) -> Operation {
    let mut content = Map::new();
    content.insert(Value::Unsigned(0), Value::Unsigned(1));
    content.insert(Value::Unsigned(1), Value::Unsigned(horizon));
    content.insert(Value::Unsigned(2), Value::Bytes(target.0.to_vec()));
    registry_op(ADMIN_SEED, target, content, hlc, parents)
}

fn enrolment(target: &PublicKey) -> VerifiedOp {
    let admin = signer(ADMIN_SEED);
    open(seal(&enrolment_op(target, 1_000), &admin).expect("auteur du signataire"))
        .expect("signature valide")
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
    pub(crate) fail_scan: Rc<Cell<bool>>,
}

impl FlakyStore {
    pub(crate) fn new(fail: Rc<Cell<bool>>) -> Self {
        Self {
            inner: MemStore::new(),
            fail,
            fail_scan: Rc::new(Cell::new(false)),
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
        if self.fail_scan.get() {
            return Err(StoreError::Corrupted);
        }
        self.inner.sync_keys(after, limit)
    }
}

/// Résolveur d'un observateur qui connaît `keys`, `names` et tout le journal de `store`.
pub(crate) struct Observer<'a> {
    pub(crate) keys: Vec<PublicKey>,
    pub(crate) names: Vec<EntityName>,
    pub(crate) store: &'a MemStore,
}

impl Resolver for Observer<'_> {
    fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey> {
        let matching = |key: &&PublicKey| author_fingerprint(key) == fingerprint;
        self.keys.iter().filter(matching).copied().collect()
    }

    fn name_candidates(&self, short: ShortNameId) -> Vec<EntityName> {
        let matching = |name: &&EntityName| name_short_id(name) == short;
        self.names.iter().filter(matching).cloned().collect()
    }

    fn parent_candidates(&self, prefix: ParentPrefix) -> Vec<OpId> {
        stored_ops(self.store)
            .iter()
            .map(VerifiedOp::id)
            .filter(|id| id.prefix() == prefix)
            .collect()
    }
}

/// Ce qu'une trame émise porte : la forme, et l'opération une fois ouverte.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Sent {
    Canonical(Operation),
    CompressedFull(Operation),
    CompressedShort(Operation),
}

impl Sent {
    pub(crate) fn op(&self) -> &Operation {
        match self {
            Self::Canonical(op) | Self::CompressedFull(op) | Self::CompressedShort(op) => op,
        }
    }
}

pub(crate) fn read_sent(frame: &Frame, observer: &Observer<'_>) -> Sent {
    match decode_frame(frame).expect("trame valide") {
        FrameBody::Envelope(envelope) => {
            Sent::Canonical(open(envelope).expect("signature valide").op().clone())
        }
        FrameBody::CompressedUnit(unit) => {
            let op = open_compressed(&unit, observer)
                .expect("résolvable")
                .op()
                .clone();
            match unit.name() {
                mx_core::NameRef::Full(_) => Sent::CompressedFull(op),
                mx_core::NameRef::Short(_) => Sent::CompressedShort(op),
            }
        }
        other => panic!("une enveloppe unitaire attendue, obtenu {other:?}"),
    }
}
