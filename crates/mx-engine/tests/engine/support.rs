//! Fixtures partagées : l'`obs` de référence de FORMAT annexe A, un registre et des clés.

use std::cell::Cell;
use std::rc::Rc;

use mx_core::{
    AuthorFingerprint, EntityName, EntityPrefix, Envelope, Hlc, Millis, NodeId, OpId, Operation,
    ParentPrefix, Priority, PublicKey, Resolver, ShortNameId, UnixMillis, VerifiedOp,
};
use mx_crypto::{author_fingerprint, name_short_id, open, open_compressed, seal, Ed25519Signer};
use mx_engine::{
    decode_frame, Action, Engine, Event, FrameBody, HostTime, LinkId, Output, VerifBudget,
    VerifBurst, VerifsPerSecond,
};
use mx_ports::{
    AccessPolicy, CustodyPolicy, Frame, Inserted, Reconciler, Scheduler, Signer, Store, StoreError,
    SyncKey,
};
use mx_registry::Registry;
use mx_store_mem::MemStore;

pub(crate) const REFERENCE_SEED: [u8; 32] = [0x07; 32];
pub(crate) const REFERENCE_NAME: &str = "/t1/c42/obs/track/7f3a";
pub(crate) const REFERENCE_HLC: u64 = 0x019b_76da_a800_0000;
pub(crate) const ADMIN_SEED: [u8; 32] = [0xa1; 32];

/// Instant de l'hôte dont le temps Unix et le temps monotone valent tous deux `unix`.
pub(crate) fn host(unix: UnixMillis) -> HostTime {
    HostTime::new(unix, Millis(unix.0))
}

/// `output` sans les messages de réconciliation que l'ouverture d'un lien déclenche : les
/// tests de `reconcile.rs` les couvrent, les autres portent sur autre chose.
pub(crate) fn without_sync(mut output: Output) -> Output {
    output.actions.retain(|action| {
        !matches!(
            action,
            Action::Send { frame, .. } if matches!(decode_frame(frame), Ok(FrameBody::Sync(_)))
        )
    });
    output
}

pub(crate) fn signer(seed: [u8; 32]) -> Ed25519Signer {
    Ed25519Signer::from_seed(seed)
}

/// Ouvre `link` et échange une empreinte de registre identique, pour les tests qui ne portent
/// pas sur l'amorçage : le lien est libéré et le reste du trafic part comme avant.
pub(crate) fn open_link<
    S: Store,
    G: Signer,
    A: AccessPolicy,
    Q: Scheduler + Clone,
    C: CustodyPolicy,
    R: Reconciler,
>(
    engine: &mut Engine<S, G, A, Q, C, R>,
    link: LinkId,
) {
    open_link_at(
        engine,
        link,
        NodeId([0; 32]),
        UnixMillis(REFERENCE_HLC >> 16),
    );
}

/// Comme [`open_link`], quand ce `LinkUp` est le premier événement d'un moteur dont le journal
/// porte `republished` valeurs : il les republie avant la trame d'empreinte.
pub(crate) fn open_restarted_link<
    S: Store,
    G: Signer,
    A: AccessPolicy,
    Q: Scheduler + Clone,
    C: CustodyPolicy,
    R: Reconciler,
>(
    engine: &mut Engine<S, G, A, Q, C, R>,
    link: LinkId,
    republished: usize,
) {
    open_link_after(
        engine,
        link,
        NodeId([0; 32]),
        UnixMillis(REFERENCE_HLC >> 16),
        republished,
    );
}

/// Comme [`open_link`], à l'instant `now` et depuis le voisin `peer` ; rend la sortie de la
/// réception de l'empreinte, qui porte les premiers messages de réconciliation.
pub(crate) fn open_link_at<
    S: Store,
    G: Signer,
    A: AccessPolicy,
    Q: Scheduler + Clone,
    C: CustodyPolicy,
    R: Reconciler,
>(
    engine: &mut Engine<S, G, A, Q, C, R>,
    link: LinkId,
    peer: NodeId,
    now: UnixMillis,
) -> Output {
    open_link_after(engine, link, peer, now, 0)
}

fn open_link_after<
    S: Store,
    G: Signer,
    A: AccessPolicy,
    Q: Scheduler + Clone,
    C: CustodyPolicy,
    R: Reconciler,
>(
    engine: &mut Engine<S, G, A, Q, C, R>,
    link: LinkId,
    peer: NodeId,
    now: UnixMillis,
    republished: usize,
) -> Output {
    let output = engine
        .handle(Event::LinkUp {
            link,
            now: host(now),
        })
        .expect("LinkUp");
    let Some((Action::Send { to, frame }, before)) = output.actions.split_last() else {
        panic!(
            "une trame d'empreinte attendue en dernier au LinkUp, obtenu {:?}",
            output.actions
        );
    };
    assert!(
        before.len() == republished
            && before
                .iter()
                .all(|action| matches!(action, Action::Publish(_))),
        "{republished} Publish attendus avant l'empreinte, obtenu {:?}",
        output.actions
    );
    assert_eq!(*to, link);
    assert!(matches!(
        decode_frame(frame),
        Ok(FrameBody::RegistryFingerprint(_))
    ));
    engine
        .handle(Event::FrameReceived {
            from: link,
            peer,
            frame: frame.clone(),
            now: host(now),
        })
        .expect("empreinte identique du voisin")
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

/// Mutation « poser » du registre LWW.
pub(crate) fn set(value: &[u8]) -> Vec<u8> {
    mx_crdt::Mutation::Set(value.to_vec())
        .encode()
        .expect("encodable")
}

/// Valeur posée par une opération `state` de `set`.
pub(crate) fn set_value(op: &Operation) -> Vec<u8> {
    match mx_crdt::Mutation::decode(op.payload()) {
        Ok(mx_crdt::Mutation::Set(value)) => value,
        other => panic!("une mutation « poser » attendue, obtenu {other:?}"),
    }
}

/// Opération `state` qui pose `value` dans le registre de `entity`.
pub(crate) fn state_at(
    seed: [u8; 32],
    entity: &str,
    hlc: u64,
    parents: Vec<OpId>,
    value: Vec<u8>,
) -> Operation {
    Operation::new(
        name(entity),
        parents,
        Hlc::from_raw(hlc),
        signer(seed).public_key(),
        Priority::Routine,
        set(&value),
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

pub(crate) fn verified(op: &Operation, seed: [u8; 32]) -> VerifiedOp {
    open(sealed(op, seed)).expect("signature valide")
}

pub(crate) fn acl_prefix(text: &str) -> EntityPrefix {
    text.parse().expect("préfixe valide")
}

pub(crate) fn acl_grant_op_by(
    author_seed: [u8; 32],
    target: &PublicKey,
    prefix: &str,
    hlc: u64,
) -> Operation {
    let (entity, payload) =
        mx_registry::acl_grant("t1", target, &acl_prefix(prefix)).expect("octroi ACL");
    Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(hlc),
        signer(author_seed).public_key(),
        Priority::Flash,
        payload,
    )
    .expect("state sans parent")
}

pub(crate) fn acl_grant_op(target: &PublicKey, prefix: &str, hlc: u64) -> Operation {
    acl_grant_op_by(ADMIN_SEED, target, prefix, hlc)
}

pub(crate) fn acl_retraction_op_by(
    author_seed: [u8; 32],
    target: &PublicKey,
    prefix: &str,
    horizon: u64,
    hlc: u64,
) -> Operation {
    let (entity, payload) =
        mx_registry::acl_retraction("t1", target, &acl_prefix(prefix), Hlc::from_raw(horizon))
            .expect("retrait ACL");
    Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(hlc),
        signer(author_seed).public_key(),
        Priority::Flash,
        payload,
    )
    .expect("state sans parent")
}

pub(crate) fn acl_retraction_op(
    target: &PublicKey,
    prefix: &str,
    horizon: u64,
    hlc: u64,
) -> Operation {
    acl_retraction_op_by(ADMIN_SEED, target, prefix, horizon, hlc)
}

/// Registre du théâtre `t1` qui enrôle `keys` puis porte les octrois ACL de `grants`.
pub(crate) fn registry_with_grants(keys: &[PublicKey], grants: &[(PublicKey, &str)]) -> Registry {
    let mut registry = registry_enrolling(keys);
    for (target, prefix) in grants {
        let op = acl_grant_op(target, prefix, 1_000);
        registry
            .admit(&verified(&op, ADMIN_SEED))
            .expect("octroi ACL valide");
    }
    registry
}

pub(crate) fn enrolment_op(target: &PublicKey, hlc: u64) -> Operation {
    enrolment_op_by(ADMIN_SEED, target, hlc)
}

pub(crate) fn enrolment_op_by(author_seed: [u8; 32], target: &PublicKey, hlc: u64) -> Operation {
    let (entity, payload) = mx_registry::enrolment("t1", target).expect("enrôlement");
    Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(hlc),
        signer(author_seed).public_key(),
        Priority::Flash,
        payload,
    )
    .expect("state sans parent")
}

pub(crate) fn enrolment_op_with_expiry(target: &PublicKey, hlc: u64, expires_at: u64) -> Operation {
    let (entity, payload) =
        mx_registry::enrolment_with_expiry("t1", target, Hlc::from_raw(expires_at))
            .expect("enrôlement expirant");
    Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(hlc),
        signer(ADMIN_SEED).public_key(),
        Priority::Flash,
        payload,
    )
    .expect("state sans parent")
}

pub(crate) fn revocation_op(
    target: &PublicKey,
    horizon: u64,
    hlc: u64,
    parents: Vec<OpId>,
) -> Operation {
    revocation_op_by(ADMIN_SEED, target, horizon, hlc, parents)
}

pub(crate) fn revocation_op_by(
    author_seed: [u8; 32],
    target: &PublicKey,
    horizon: u64,
    hlc: u64,
    parents: Vec<OpId>,
) -> Operation {
    let (entity, payload) =
        mx_registry::revocation("t1", target, Hlc::from_raw(horizon)).expect("révocation");
    Operation::new(
        entity,
        parents,
        Hlc::from_raw(hlc),
        signer(author_seed).public_key(),
        Priority::Flash,
        payload,
    )
    .expect("state d'au plus 3 parents")
}

fn enrolment(target: &PublicKey) -> VerifiedOp {
    let admin = signer(ADMIN_SEED);
    open(seal(&enrolment_op(target, 1_000), &admin).expect("auteur du signataire"))
        .expect("signature valide")
}

fn enrolment_with_expiry(target: &PublicKey, expires_at: u64) -> VerifiedOp {
    let admin = signer(ADMIN_SEED);
    let op = enrolment_op_with_expiry(target, 1_000, expires_at);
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

/// Registre du théâtre `t1` d'administrateur `ADMIN_SEED`, qui enrôle `keys` jusqu'à
/// `expires_at`.
pub(crate) fn registry_enrolling_with_expiry(keys: &[PublicKey], expires_at: u64) -> Registry {
    let mut registry =
        Registry::new("t1", [signer(ADMIN_SEED).public_key()]).expect("théâtre valide");
    for key in keys {
        registry
            .admit(&enrolment_with_expiry(key, expires_at))
            .expect("enrôlement valide");
    }
    registry
}

pub(crate) fn stored<S: Store>(store: &S) -> usize {
    store.sync_keys(None, usize::MAX).expect("lecture").len()
}

/// `MemStore` dont l'insertion échoue tant que `fail` vaut vrai, la lecture d'une opération tant que
/// `fail_get` vaut vrai.
#[derive(Debug)]
pub(crate) struct FlakyStore {
    inner: MemStore,
    pub(crate) fail: Rc<Cell<bool>>,
    pub(crate) fail_scan: Rc<Cell<bool>>,
    pub(crate) fail_get: Rc<Cell<bool>>,
    /// Seule la lecture de cette opération échoue.
    pub(crate) broken_get: Rc<Cell<Option<OpId>>>,
    /// Seul le retrait d'une `obs` échoue tant que ce drapeau vaut vrai.
    pub(crate) fail_remove: Rc<Cell<bool>>,
    /// Insertions encore acceptées ; les suivantes échouent.
    pub(crate) inserts_left: Rc<Cell<usize>>,
    /// Lectures d'opérations encore servies ; les suivantes échouent.
    pub(crate) gets_left: Rc<Cell<usize>>,
}

impl FlakyStore {
    pub(crate) fn new(fail: Rc<Cell<bool>>) -> Self {
        Self {
            inner: MemStore::new(),
            fail,
            fail_scan: Rc::new(Cell::new(false)),
            fail_get: Rc::new(Cell::new(false)),
            broken_get: Rc::new(Cell::new(None)),
            fail_remove: Rc::new(Cell::new(false)),
            inserts_left: Rc::new(Cell::new(usize::MAX)),
            gets_left: Rc::new(Cell::new(usize::MAX)),
        }
    }

    /// Le journal, lisible même quand la lecture est en échec.
    pub(crate) fn inner(&self) -> &MemStore {
        &self.inner
    }
}

impl Store for FlakyStore {
    fn commit(&mut self) -> Result<(), StoreError> {
        if self.fail.get() {
            return Err(StoreError::Corrupted);
        }
        self.inner.commit()
    }

    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
        if self.fail.get() || self.fail_remove.get() {
            return Err(StoreError::Corrupted);
        }
        self.inner.remove_obs(entity)
    }

    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        let left = self.inserts_left.get();
        if self.fail.get() || left == 0 {
            return Err(StoreError::Corrupted);
        }
        self.inserts_left.set(left - 1);
        self.inner.insert(op)
    }

    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        if self.broken_get.get() == Some(*id) {
            return Err(StoreError::Corrupted);
        }
        let left = self.gets_left.get();
        if self.fail_get.get() || left == 0 {
            return Err(StoreError::Corrupted);
        }
        self.gets_left.set(left - 1);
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

/// Lectures servies par un [`CountingStore`].
#[derive(Debug, Default)]
pub(crate) struct Reads {
    pub(crate) get: Cell<usize>,
    pub(crate) heads: Cell<usize>,
    pub(crate) entity_ops: Cell<usize>,
    /// Listes d'entité encore servies ; les suivantes échouent. `None` : sans limite.
    pub(crate) lists_left: Cell<Option<usize>>,
}

impl Reads {
    pub(crate) fn reset(&self) {
        self.get.set(0);
        self.heads.set(0);
        self.entity_ops.set(0);
    }

    /// `(get, heads, entity_ops)` depuis la dernière remise à zéro.
    pub(crate) fn totals(&self) -> (usize, usize, usize) {
        (self.get.get(), self.heads.get(), self.entity_ops.get())
    }
}

fn count(counter: &Cell<usize>) {
    counter.set(counter.get().saturating_add(1));
}

/// `MemStore` qui compte ses lectures d'opérations.
#[derive(Debug, Default)]
pub(crate) struct CountingStore {
    inner: MemStore,
    pub(crate) reads: Rc<Reads>,
}

impl Store for CountingStore {
    fn commit(&mut self) -> Result<(), StoreError> {
        self.inner.commit()
    }

    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
        self.inner.remove_obs(entity)
    }

    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        self.inner.insert(op)
    }

    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        count(&self.reads.get);
        self.inner.get(id)
    }

    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        count(&self.reads.heads);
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

    fn ops_by_prefix(&self, prefix: ParentPrefix) -> Result<Vec<OpId>, StoreError> {
        self.inner.ops_by_prefix(prefix)
    }

    fn entity_ops(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        count(&self.reads.entity_ops);
        match self.reads.lists_left.get() {
            Some(0) => return Err(StoreError::Corrupted),
            left => self.reads.lists_left.set(left.map(|left| left - 1)),
        }
        self.inner.entity_ops(entity)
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

/// Ce qu'une trame émise porte : la forme, et l'opération une fois ouverte. Les messages de
/// réconciliation ne sont pas des opérations : `read_sent_all` les ignore.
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
    let mut all = read_sent_all(frame, observer);
    assert_eq!(all.len(), 1, "un seul élément attendu dans la trame");
    all.remove(0)
}

pub(crate) fn read_sent_all(frame: &Frame, observer: &Observer<'_>) -> Vec<Sent> {
    match decode_frame(frame).expect("trame valide") {
        FrameBody::Composite(items) => items
            .into_iter()
            .filter(|item| !matches!(item, FrameBody::Sync(_)))
            .map(|item| read_sent_body(item, observer))
            .collect(),
        FrameBody::Sync(_) => Vec::new(),
        body => vec![read_sent_body(body, observer)],
    }
}

fn read_sent_body(body: FrameBody, observer: &Observer<'_>) -> Sent {
    match body {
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

/// Seau de `burst` vérifications rendant `per_second` vérifications par seconde.
pub(crate) fn verif_budget(burst: u32, per_second: u32) -> Option<VerifBudget> {
    Some(VerifBudget::new(
        VerifBurst::new(burst)?,
        VerifsPerSecond::new(per_second)?,
    ))
}

/// Seau de `burst` vérifications, de nouveau plein une milliseconde plus tard.
pub(crate) fn refilled_each_ms(burst: u32) -> Option<VerifBudget> {
    verif_budget(burst, burst.saturating_mul(1_000))
}
