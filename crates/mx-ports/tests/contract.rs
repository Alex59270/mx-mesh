//! Le contrat figé de `mx-ports`, vu par son API publique.

use std::collections::BTreeMap;
use std::error::Error;

use mx_core::{
    Attestation, DataClass, EntityName, EntityPrefix, Hlc, Millis, NodeId, OpId, OpMeta, Operation,
    ParentPrefix, Priority, PublicKey, Signature, UnixMillis, VerifiedOp,
};
use mx_ports::{
    AccessPolicy, AllowAll, CustodyPolicy, Inserted, Outgoing, ReconcileError, Signer,
    StaticAccessPolicy, Store, StoreError, SyncKey, TransportError,
};

/// Implémentation de test : sa compilation prouve que `Signer` demande ces deux méthodes et
/// aucune autre.
struct FixedSigner;

impl Signer for FixedSigner {
    fn public_key(&self) -> PublicKey {
        PublicKey([5; 32])
    }

    fn sign(&self, _msg: &[u8]) -> Signature {
        Signature([6; 64])
    }
}

#[test]
fn signer_exposes_its_public_key() {
    assert_eq!(FixedSigner.public_key(), PublicKey([5; 32]));
}

#[test]
fn every_port_error_is_a_std_error() {
    fn assert_error<E: Error + Send + Sync + 'static>() {}
    assert_error::<StoreError>();
    assert_error::<TransportError>();
    assert_error::<ReconcileError>();
}

#[test]
fn port_errors_have_a_message_and_keep_their_cause() {
    let backend = StoreError::Backend("disque plein".into());
    assert!(backend.to_string().contains("disque plein"));
    assert!(!StoreError::Corrupted.to_string().is_empty());

    let too_large = TransportError::FrameTooLarge { len: 300, max: 200 }.to_string();
    assert!(too_large.contains("300") && too_large.contains("200"));

    let reconcile = ReconcileError::Store(backend.clone());
    let cause = reconcile.source().expect("cause du stockage");
    assert_eq!(cause.to_string(), backend.to_string());
}

/// Implémentation minimale de `Store` : ne fournit que les six méthodes de base, pour prouver
/// que les méthodes indexées ont bien une implémentation par défaut de repli.
#[derive(Default)]
struct MinimalStore {
    ops: BTreeMap<OpId, VerifiedOp>,
    keys: Vec<SyncKey>,
}

impl Store for MinimalStore {
    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        let id = op.id();
        if self.ops.contains_key(&id) {
            return Ok(Inserted::AlreadyPresent);
        }
        let key = SyncKey {
            hlc: op.op().hlc(),
            id,
        };
        self.ops.insert(id, op);
        self.keys.push(key);
        self.keys.sort();
        Ok(Inserted::New)
    }

    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        Ok(self.ops.get(id).cloned())
    }

    fn heads(&self, _entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        Ok(Vec::new())
    }

    fn latest_obs(&self, _entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        Ok(None)
    }

    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        Ok(Vec::new())
    }

    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        Ok(self
            .keys
            .iter()
            .filter(|key| after.is_none_or(|prev| *key > prev))
            .take(limit)
            .copied()
            .collect())
    }
}

fn dummy_verified(id: OpId, entity: &str, author: PublicKey, ms: u64) -> VerifiedOp {
    let hlc = Hlc::default()
        .local_write(UnixMillis(ms))
        .expect("horloge valide");
    let op = Operation::new(
        entity.parse().expect("nom valide"),
        Vec::new(),
        hlc,
        author,
        Priority::Routine,
        Vec::new(),
    )
    .expect("opération valide");
    VerifiedOp::assume_verified(id, op, Attestation::Unit(Signature([0; 64])))
}

#[test]
fn store_remains_object_safe_with_indexed_defaults() {
    fn assert_dyn_store(_: &dyn Store) {}
    let store = MinimalStore::default();
    assert_dyn_store(&store);
}

#[test]
fn store_default_indexed_methods_scan_and_sort_results() {
    let mut store = MinimalStore::default();
    let alice = PublicKey([1; 32]);
    let bob = PublicKey([2; 32]);
    let ent_a: EntityName = "/t1/c1/state/track/a".parse().expect("nom");
    let ent_b: EntityName = "/t1/c1/state/track/b".parse().expect("nom");

    // Plus de 256 entrées pour couvrir la pagination interne.
    let mut expected_a = Vec::new();
    for i in 1u16..=300 {
        let mut bytes = [0u8; 32];
        bytes[0..2].copy_from_slice(&i.to_be_bytes());
        let id = OpId(bytes);
        let (entity, author) = if i % 2 == 0 {
            expected_a.push(id);
            ("/t1/c1/state/track/a", alice)
        } else {
            ("/t1/c1/state/track/b", bob)
        };
        store
            .insert(dummy_verified(id, entity, author, u64::from(i)))
            .expect("insertion");
    }
    // Deux opérations partageant le même préfixe de 16 octets, insérées en ordre inverse d'OpId.
    let mut shared_lo = [0xaa; 32];
    shared_lo[31] = 1;
    let mut shared_hi = [0xaa; 32];
    shared_hi[31] = 2;
    store
        .insert(dummy_verified(
            OpId(shared_hi),
            "/t1/c1/state/track/b",
            alice,
            400,
        ))
        .expect("insertion");
    store
        .insert(dummy_verified(
            OpId(shared_lo),
            "/t1/c1/state/track/a",
            alice,
            401,
        ))
        .expect("insertion");
    // OpId minimal inséré à un HLC tardif pour prouver le tri par OpId de entity_ops.
    let smallest = OpId([0u8; 32]);
    store
        .insert(dummy_verified(smallest, "/t1/c1/state/track/a", alice, 402))
        .expect("insertion");
    expected_a.push(OpId(shared_lo));
    expected_a.push(smallest);
    expected_a.sort();

    assert_eq!(
        store.ops_by_prefix(ParentPrefix([0xaa; 16])),
        Ok(vec![OpId(shared_lo), OpId(shared_hi)])
    );
    assert_eq!(
        store.ops_by_prefix(ParentPrefix([0xee; 16])),
        Ok(Vec::new())
    );
    assert_eq!(store.entity_ops(&ent_a), Ok(expected_a));
    assert_eq!(
        store.entity_ops(&"/t1/c1/state/track/z".parse().expect("nom")),
        Ok(Vec::new())
    );
    assert_eq!(
        store.entities_by_author(&alice),
        Ok(vec![ent_a, ent_b.clone()])
    );
    assert_eq!(store.entities_by_author(&bob), Ok(vec![ent_b]));
    assert_eq!(
        store.entities_by_author(&PublicKey([9; 32])),
        Ok(Vec::new())
    );
}

#[test]
fn store_default_entities_by_author_page_folds_over_entities_by_author() {
    let mut store = MinimalStore::default();
    let alice = PublicKey([1; 32]);
    let bob = PublicKey([2; 32]);
    let mut salt = 0u16;
    let mut insert = |store: &mut MinimalStore, entity: &str, author: PublicKey, ms: u64| {
        salt += 1;
        let mut bytes = [0u8; 32];
        bytes[0..2].copy_from_slice(&salt.to_be_bytes());
        store
            .insert(dummy_verified(OpId(bytes), entity, author, ms))
            .expect("insertion");
    };
    for i in 0..12u16 {
        let entity = format!("/t1/c1/state/track/{i:02x}");
        insert(&mut store, &entity, alice, u64::from(i) + 1);
        insert(&mut store, &entity, alice, u64::from(i) + 101);
    }
    for entity in ["/t1/c1/obs/pos/a", "/t1/c1/obs/pos/b"] {
        insert(&mut store, entity, alice, 200);
    }
    for i in 0..3u16 {
        let entity = format!("/t1/c1/state/track/bob{i:02x}");
        insert(&mut store, &entity, bob, u64::from(i) + 1);
    }

    let expected = store.entities_by_author(&alice).expect("liste");
    assert_eq!(expected.len(), 14);
    let mut seen = Vec::new();
    let mut after: Option<EntityName> = None;
    loop {
        let page = store
            .entities_by_author_page(&alice, after.as_ref(), 4)
            .expect("page");
        assert!(page.len() <= 4);
        if page.is_empty() {
            break;
        }
        if let Some(cursor) = &after {
            assert!(page.iter().all(|name| name > cursor));
        }
        after = page.last().cloned();
        seen.extend(page);
    }
    assert_eq!(seen, expected);
    assert_eq!(
        store
            .entities_by_author_page(&alice, Some(&expected[5]), 4)
            .expect("page"),
        expected[6..10]
    );
    assert_eq!(
        store
            .entities_by_author_page(&alice, None, 0)
            .expect("page"),
        Vec::new()
    );
    assert_eq!(
        store
            .entities_by_author_page(&alice, None, 100)
            .expect("page"),
        expected
    );
    assert_eq!(
        store
            .entities_by_author_page(&alice, expected.last(), 4)
            .expect("page"),
        Vec::new()
    );
    assert_eq!(
        store
            .entities_by_author_page(&bob, None, 100)
            .expect("page")
            .len(),
        3
    );
    assert_eq!(
        store
            .entities_by_author_page(&PublicKey([9; 32]), None, 4)
            .expect("page"),
        Vec::new()
    );
}

fn meta_with(priority: Priority, encoded_len: usize) -> OpMeta {
    OpMeta {
        id: OpId([1; 32]),
        entity: "/t1/c1/state/track/a".parse().expect("nom"),
        class: DataClass::State,
        priority,
        hlc: Hlc::default(),
        author: PublicKey([2; 32]),
        encoded_len,
    }
}

#[test]
fn outgoing_operation_keeps_its_own_priority_and_size() {
    let item = Outgoing::Operation {
        meta: meta_with(Priority::Immediate, 3),
        bytes: vec![0; 3],
    };
    assert_eq!(item.priority(), Priority::Immediate);
    assert_eq!(item.encoded_len(), 3);
}

#[test]
fn outgoing_frames_other_than_operations_carry_their_priority() {
    let items = [
        (
            Outgoing::CustodyAck {
                priority: Priority::Flash,
                bytes: vec![0; 5],
            },
            Priority::Flash,
        ),
        (
            Outgoing::ParentRequest {
                priority: Priority::Immediate,
                bytes: vec![0; 5],
            },
            Priority::Immediate,
        ),
        (
            Outgoing::NameHint {
                priority: Priority::Routine,
                bytes: vec![0; 5],
            },
            Priority::Routine,
        ),
    ];
    for (item, expected) in items {
        assert_eq!(item.priority(), expected);
        assert_eq!(item.encoded_len(), 5);
    }
}

/// Double minimal : sa compilation prouve la forme des trois méthodes ajoutées, et
/// son usage derrière `dyn` que le trait reste utilisable comme objet.
#[derive(Default)]
struct CountingCustody {
    acks: Vec<(OpId, NodeId, Hlc)>,
    revoked: Vec<(NodeId, Hlc)>,
}

impl CustodyPolicy for CountingCustody {
    fn take_custody(&mut self, _op: &OpMeta, _from: &NodeId, _now: Millis) -> bool {
        true
    }

    fn on_ack(&mut self, _op: &OpId, _by: &NodeId) {}

    fn is_secured(&self, op: &OpId) -> bool {
        self.acks.iter().any(|(id, _, _)| id == op)
    }

    fn on_custody_ack(&mut self, op: &OpId, guardian: &NodeId, hlc: Hlc) {
        self.acks.push((*op, *guardian, hlc));
    }

    fn on_guardian_revoked(&mut self, guardian: &NodeId, horizon: Hlc) -> Vec<OpId> {
        self.revoked.push((*guardian, horizon));
        Vec::new()
    }

    fn due_for_retransmit(&mut self, _now: Millis) -> Vec<OpId> {
        Vec::new()
    }

    fn pending_guardians(&self, _op: &OpId) -> Vec<NodeId> {
        Vec::new()
    }

    fn on_link_up(&mut self, _peer: &NodeId, _now: Millis) {}
}

#[test]
fn custody_policy_exposes_secured_ack_and_revocation_as_an_object() {
    let mut double = CountingCustody::default();
    let policy: &mut dyn CustodyPolicy = &mut double;
    let op = OpId([7; 32]);
    assert!(!policy.is_secured(&op));
    policy.on_custody_ack(&op, &NodeId([3; 32]), Hlc::default());
    assert!(policy.is_secured(&op));
    assert_eq!(
        policy.on_guardian_revoked(&NodeId([3; 32]), Hlc::default()),
        Vec::<OpId>::new()
    );
    assert_eq!(policy.pending_guardians(&op), Vec::<NodeId>::new());
    assert_eq!(policy.next_retransmit_deadline(), None);
    assert!(!policy.is_k_unreachable());
    policy.on_link_up(&NodeId([3; 32]), Millis(0));
}

struct AlwaysDeny;

impl AccessPolicy for AlwaysDeny {
    fn can_write(&self, _author: &PublicKey, _entity: &EntityName, _hlc: Hlc) -> bool {
        false
    }
}

#[test]
fn access_policy_can_write_is_callable_through_a_trait_object() {
    let policy: &dyn AccessPolicy = &AlwaysDeny;
    let alice = PublicKey([1; 32]);
    let entity: EntityName = "/t1/c42/state/track/a".parse().expect("nom");
    assert!(!policy.can_write(&alice, &entity, Hlc::default()));
}

#[test]
fn allow_all_authorizes_everything_but_the_reserved_cell_and_order() {
    let policy = AllowAll;
    let author = PublicKey([1; 32]);
    let hlc = Hlc::from_raw(7);
    for name in ["/t1/c42/obs/track/1", "/t1/c42/state/track/1"] {
        let entity: EntityName = name.parse().expect("nom");
        assert!(policy.can_write(&author, &entity, hlc), "{name}");
    }
    for name in [
        "/t1/_mx/state/key/0123456789abcdef",
        "/t1/c42/order/track/1",
    ] {
        let entity: EntityName = name.parse().expect("nom");
        assert!(!policy.can_write(&author, &entity, hlc), "{name}");
    }
    let other: EntityName = "/t2/c7/obs/pos/a".parse().expect("nom");
    assert!(AllowAll.can_write(&author, &other, Hlc::default()));
}

#[test]
fn static_access_policy_is_fail_closed_by_default() {
    let alice = PublicKey([1; 32]);
    let entity: EntityName = "/t1/c42/state/track/a".parse().expect("nom");
    let default = StaticAccessPolicy::default();
    let empty = StaticAccessPolicy::new();
    assert!(!default.can_write(&alice, &entity, Hlc::default()));
    assert!(!empty.can_write(&alice, &entity, Hlc::default()));
}

#[test]
fn static_access_policy_authorizes_only_granted_authors_and_prefixes() {
    let alice = PublicKey([1; 32]);
    let bob = PublicKey([2; 32]);
    let mut policy = StaticAccessPolicy::new();
    policy.allow(alice, "c42/state".parse::<EntityPrefix>().expect("préfixe"));
    policy.allow(alice, "c7".parse::<EntityPrefix>().expect("préfixe"));
    policy.allow(alice, "c42/state".parse::<EntityPrefix>().expect("préfixe"));
    let hlc = Hlc::from_raw(42);

    for name in ["/t1/c42/state/track/a", "/t1/c7/obs/track/b"] {
        let entity: EntityName = name.parse().expect("nom");
        assert!(policy.can_write(&alice, &entity, hlc), "{name}");
        assert!(!policy.can_write(&bob, &entity, hlc), "{name}");
    }
    for name in [
        "/t1/c42/obs/track/a",
        "/t1/c420/state/track/a",
        "/t1/c4/state/track/a",
    ] {
        let entity: EntityName = name.parse().expect("nom");
        assert!(!policy.can_write(&alice, &entity, hlc), "{name}");
    }

    let deduplicated = StaticAccessPolicy::from_rules([
        (alice, "c42/state".parse::<EntityPrefix>().expect("préfixe")),
        (alice, "c7".parse::<EntityPrefix>().expect("préfixe")),
    ]);
    assert_eq!(policy, deduplicated);
    let reordered = StaticAccessPolicy::from_rules([
        (alice, "c7".parse::<EntityPrefix>().expect("préfixe")),
        (alice, "c42/state".parse::<EntityPrefix>().expect("préfixe")),
    ]);
    assert_eq!(policy, reordered);
}

#[test]
fn static_access_policy_with_the_empty_prefix_excludes_reserved_entities() {
    let alice = PublicKey([1; 32]);
    let policy = StaticAccessPolicy::from_rules([(alice, "".parse().expect("préfixe"))]);
    for name in ["/t1/c42/obs/track/a", "/t2/c9/state/set-tags/x"] {
        let entity: EntityName = name.parse().expect("nom");
        assert!(policy.can_write(&alice, &entity, Hlc::default()), "{name}");
    }
    for name in [
        "/t1/_mx/state/key/0123456789abcdef",
        "/t1/c42/order/track/a",
    ] {
        let entity: EntityName = name.parse().expect("nom");
        assert!(!policy.can_write(&alice, &entity, Hlc::default()), "{name}");
    }
}

#[test]
fn access_policy_implementations_work_behind_a_dyn_reference() {
    let alice = PublicKey([1; 32]);
    let entity: EntityName = "/t1/c42/obs/track/a".parse().expect("nom");
    let allow: &dyn AccessPolicy = &AllowAll;
    assert!(allow.can_write(&alice, &entity, Hlc::default()));
    let static_policy = StaticAccessPolicy::from_rules([(alice, "c42".parse().expect("préfixe"))]);
    let dynamic: &dyn AccessPolicy = &static_policy;
    assert!(dynamic.can_write(&alice, &entity, Hlc::default()));
}
