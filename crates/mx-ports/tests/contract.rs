//! Le contrat figé de `mx-ports`, vu par son API publique.

use std::collections::BTreeMap;
use std::error::Error;

use mx_core::{
    Attestation, DataClass, EntityName, EntityPrefix, Hlc, Millis, NodeId, OpId, OpMeta, Operation,
    ParentPrefix, Priority, PublicKey, Signature, UnixMillis, VerifiedOp,
};
use mx_ports::{
    AccessPolicy, AllowAll, CustodyPolicy, Destination, Frame, Inserted, LinkChange, Outgoing,
    ReconcileError, ReconcileStep, Reconciler, SessionTransport, Signer, StaticAccessPolicy, Store,
    StoreError, SyncDigest, SyncKey, SyncMessage, SyncRange, Transport, TransportError,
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
    fn commit(&mut self) -> Result<(), StoreError> {
        Ok(())
    }

    fn remove_obs(&mut self, _entity: &EntityName) -> Result<(), StoreError> {
        // Comme `latest_obs` : ce journal ne retient aucune `obs`.
        Ok(())
    }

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

fn dummy_verified_with_priority(
    id: OpId,
    entity: &str,
    author: PublicKey,
    ms: u64,
    priority: Priority,
) -> VerifiedOp {
    let hlc = Hlc::default()
        .local_write(UnixMillis(ms))
        .expect("horloge valide");
    let op = Operation::new(
        entity.parse().expect("nom valide"),
        Vec::new(),
        hlc,
        author,
        priority,
        Vec::new(),
    )
    .expect("opération valide");
    VerifiedOp::assume_verified(id, op, Attestation::Unit(Signature([0; 64])))
}

fn dummy_verified(id: OpId, entity: &str, author: PublicKey, ms: u64) -> VerifiedOp {
    dummy_verified_with_priority(id, entity, author, ms, Priority::Routine)
}

#[test]
fn sync_key_contract_remains_hlc_then_id() {
    let early = Hlc::default()
        .local_write(UnixMillis(10))
        .expect("horloge valide");
    let late = Hlc::default()
        .local_write(UnixMillis(20))
        .expect("horloge valide");
    let lo_id = OpId([1; 32]);
    let hi_id = OpId([2; 32]);

    let a = SyncKey {
        hlc: early,
        id: lo_id,
    };
    let b = SyncKey {
        hlc: early,
        id: hi_id,
    };
    let c = SyncKey {
        hlc: late,
        id: lo_id,
    };
    assert!(a < b);
    assert!(b < c);
    assert_eq!(a.hlc, early);
    assert_eq!(a.id, lo_id);
}

#[test]
fn store_remains_object_safe_with_indexed_defaults() {
    fn assert_dyn_store(store: &dyn Store) {
        let _ = store.sync_keys_by_priority(Priority::Flash, None, 1);
        let _ = store.sync_digest(SyncRange::ALL, Priority::Flash);
        let _ = store.max_local_hlc(&PublicKey([0; 32]));
    }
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

#[test]
fn sync_digest_arithmetic_handles_carries_borrows_and_identities() {
    assert_eq!(SyncDigest::EMPTY, SyncDigest::default());

    let mut all_ff = [0xff_u8; 32];
    let mut one = [0_u8; 32];
    one[0] = 1;
    let d_ff = SyncDigest::singleton(&OpId(all_ff));
    let d_one = SyncDigest::singleton(&OpId(one));

    // Retenue propagée sur les 4 mots de 64 bits puis modulo 2^256.
    let wrapped = d_ff.combine(d_one);
    assert_eq!(wrapped.count, 2);
    assert_eq!(wrapped.sum, [0_u8; 32]);
    assert_eq!(wrapped.difference(d_one), Some(d_ff));
    assert_eq!(wrapped.difference(d_ff), Some(d_one));
    assert_eq!(d_one.difference(wrapped), None);

    // Retenue secondaire (c1 == false, c2 == true) et emprunt secondaire (b1 == false, b2 == true).
    let mut carry_chain_a = [0_u8; 32];
    let mut carry_chain_b = [0_u8; 32];
    carry_chain_a[0..8].copy_from_slice(&u64::MAX.to_le_bytes());
    carry_chain_a[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
    carry_chain_a[16..24].copy_from_slice(&u64::MAX.to_le_bytes());
    carry_chain_b[0] = 1;
    let da = SyncDigest::singleton(&OpId(carry_chain_a));
    let db = SyncDigest::singleton(&OpId(carry_chain_b));
    let sum = da.combine(db);
    let mut expected = [0_u8; 32];
    expected[24] = 1;
    assert_eq!(sum.sum, expected);
    assert_eq!(sum.difference(db), Some(da));
    assert_eq!(sum.difference(da), Some(db));

    // Commutativité et add_id.
    all_ff[7] = 0x12;
    all_ff[15] = 0x34;
    all_ff[23] = 0x56;
    let mut acc = SyncDigest::EMPTY;
    acc.add_id(&OpId(all_ff));
    acc.add_id(&OpId(carry_chain_a));
    assert_eq!(
        acc,
        SyncDigest::singleton(&OpId(carry_chain_a)).combine(SyncDigest::singleton(&OpId(all_ff)))
    );
}

#[test]
fn store_default_sync_keys_by_priority_and_digest_exclude_mx() {
    let mut store = MinimalStore::default();
    let alice = PublicKey([1; 32]);
    let mut flash_keys = Vec::new();
    let mut imm_keys = Vec::new();
    let mut rout_keys = Vec::new();

    // Plus de 256 entrées pour couvrir la pagination interne du repli par défaut.
    for i in 1u16..=300 {
        let mut bytes = [0u8; 32];
        bytes[0..2].copy_from_slice(&i.to_be_bytes());
        bytes[31] = u8::try_from(i % 251).expect("modulo");
        let id = OpId(bytes);
        let (entity, priority) = match i % 4 {
            0 => ("/t1/_mx/state/key/0123456789abcdef", Priority::Flash),
            1 => ("/t1/c1/state/track/f", Priority::Flash),
            2 => ("/t1/c1/state/track/i", Priority::Immediate),
            _ => ("/t1/c1/obs/pos/r", Priority::Routine),
        };
        let op = dummy_verified_with_priority(id, entity, alice, u64::from(i), priority);
        let key = SyncKey {
            hlc: op.op().hlc(),
            id,
        };
        store.insert(op).expect("insertion");
        if entity != "/t1/_mx/state/key/0123456789abcdef" {
            match priority {
                Priority::Flash => flash_keys.push(key),
                Priority::Immediate => imm_keys.push(key),
                Priority::Routine => rout_keys.push(key),
            }
        }
    }
    flash_keys.sort();
    imm_keys.sort();
    rout_keys.sort();

    for (priority, expected) in [
        (Priority::Flash, &flash_keys),
        (Priority::Immediate, &imm_keys),
        (Priority::Routine, &rout_keys),
    ] {
        assert_eq!(
            store.sync_keys_by_priority(priority, None, 0).expect("0"),
            Vec::new()
        );
        let mut seen = Vec::new();
        let mut cursor = None;
        loop {
            let page = store
                .sync_keys_by_priority(priority, cursor.as_ref(), 13)
                .expect("page");
            assert!(page.len() <= 13);
            let Some(last) = page.last().copied() else {
                break;
            };
            seen.extend(page);
            cursor = Some(last);
        }
        assert_eq!(&seen, expected);

        let full = store
            .sync_digest(SyncRange::ALL, priority)
            .expect("digest complet");
        let mut expected_digest = SyncDigest::EMPTY;
        for key in expected {
            expected_digest.add_id(&key.id);
        }
        assert_eq!(full, expected_digest);

        let mid = expected[expected.len() / 2];
        let left = store
            .sync_digest(SyncRange::new(None, Some(mid)), priority)
            .expect("gauche");
        let right = store
            .sync_digest(SyncRange::new(Some(mid), None), priority)
            .expect("droite");
        assert_eq!(left.combine(right), full);

        let sub = store
            .sync_digest(
                SyncRange::new(Some(expected[5]), Some(expected[20])),
                priority,
            )
            .expect("sous-plage");
        let mut expected_sub = SyncDigest::EMPTY;
        for key in &expected[5..20] {
            expected_sub.add_id(&key.id);
        }
        assert_eq!(sub, expected_sub);

        assert!(SyncRange::new(Some(mid), Some(mid)).is_empty());
        assert!(SyncRange::new(Some(expected[20]), Some(expected[5])).is_empty());
        assert_eq!(
            store
                .sync_digest(SyncRange::new(Some(mid), Some(mid)), priority)
                .expect("vide"),
            SyncDigest::EMPTY
        );
        assert_eq!(
            store
                .sync_digest(
                    SyncRange::new(Some(expected[20]), Some(expected[5])),
                    priority
                )
                .expect("inversé"),
            SyncDigest::EMPTY
        );
        assert!(SyncRange::new(Some(expected[5]), Some(expected[20])).contains(&expected[5]));
        assert!(!SyncRange::new(Some(expected[5]), Some(expected[20])).contains(&expected[20]));
    }
}

#[test]
fn store_default_max_local_hlc_ignores_foreign_authors() {
    let mut store = MinimalStore::default();
    let local = PublicKey([1; 32]);
    let hostile = PublicKey([9; 32]);
    let unknown = PublicKey([7; 32]);

    assert_eq!(store.max_local_hlc(&local), Ok(None));

    let local_early = dummy_verified(OpId([1; 32]), "/t1/c1/state/track/a", local, 1_000);
    let local_late = dummy_verified(OpId([2; 32]), "/t1/c1/obs/pos/a", local, 5_000);
    let one_year_ms: u64 = 365 * 24 * 3_600 * 1_000;
    let hostile_future = dummy_verified(
        OpId([3; 32]),
        "/t1/c1/state/track/a",
        hostile,
        5_000 + one_year_ms,
    );

    let expected_local = local_late.op().hlc();
    let expected_hostile = hostile_future.op().hlc();
    store.insert(local_early).expect("insertion");
    store.insert(local_late).expect("insertion");
    store.insert(hostile_future).expect("insertion");

    assert_eq!(store.max_local_hlc(&local), Ok(Some(expected_local)));
    assert_eq!(store.max_local_hlc(&hostile), Ok(Some(expected_hostile)));
    assert_eq!(store.max_local_hlc(&unknown), Ok(None));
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
        (
            Outgoing::Sync {
                priority: Priority::Flash,
                bytes: vec![0; 5],
            },
            Priority::Flash,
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
    assert!(!policy.is_retransmit_stopped(&op));
    policy.on_link_up(&NodeId([3; 32]), Millis(0));
}

/// Double minimal qui n'implémente que les deux méthodes obligatoires du port.
struct OneShotReconciler {
    initiated: usize,
}

impl Reconciler for OneShotReconciler {
    fn initiate(
        &mut self,
        _store: &dyn Store,
        _peer: &NodeId,
        _budget_bytes: usize,
    ) -> Result<SyncMessage, StoreError> {
        self.initiated += 1;
        Ok(SyncMessage { bytes: vec![6] })
    }

    fn handle(
        &mut self,
        _store: &dyn Store,
        _peer: &NodeId,
        _msg: &SyncMessage,
        _budget_bytes: usize,
    ) -> Result<ReconcileStep, ReconcileError> {
        Ok(ReconcileStep::default())
    }
}

#[test]
fn closing_the_sessions_of_a_peer_has_no_effect_unless_the_reconciler_defines_it() {
    let mut double = OneShotReconciler { initiated: 0 };
    let reconciler: &mut dyn Reconciler = &mut double;
    reconciler.close_sessions(&NodeId([3; 32]));
    assert_eq!(double.initiated, 0);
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

/// Implémentation de test : sa compilation prouve que `SessionTransport` demande ces six
/// méthodes et un type d'erreur, en plus de `Transport`.
struct OpenedOnce {
    peer: NodeId,
    pending: bool,
    closed: bool,
}

impl Transport for OpenedOnce {
    fn send(&mut self, _to: &Destination, _frame: Frame) -> Result<(), TransportError> {
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        None
    }
}

impl SessionTransport for OpenedOnce {
    type Error = TransportError;

    fn is_up(&self, peer: &NodeId) -> bool {
        *peer == self.peer && !self.pending && !self.closed
    }

    fn poll(&mut self, _now: Millis) -> Result<(), TransportError> {
        Err(TransportError::Closed)
    }

    fn poll_event(&mut self) -> Option<(NodeId, LinkChange)> {
        core::mem::take(&mut self.pending).then_some((self.peer, LinkChange::Opened))
    }

    fn more_to_read(&self) -> bool {
        false
    }

    fn close(&mut self, peer: &NodeId) {
        self.closed |= *peer == self.peer;
    }

    fn reopen(&mut self, peer: &NodeId) {
        self.closed &= *peer != self.peer;
    }
}

#[test]
fn a_session_transport_is_driven_through_a_trait_object() {
    let peer = NodeId([7; 32]);
    let mut link = OpenedOnce {
        peer,
        pending: true,
        closed: false,
    };
    let port: &mut dyn SessionTransport<Error = TransportError> = &mut link;
    assert_eq!(port.poll(Millis(0)), Err(TransportError::Closed));
    assert!(!port.is_up(&peer));
    assert_eq!(port.poll_event(), Some((peer, LinkChange::Opened)));
    assert!(port.is_up(&peer));
    assert_eq!(port.poll_event(), None);
    assert!(!port.more_to_read());
    assert_eq!(port.poll_recv(), None);
    port.close(&peer);
    assert!(!port.is_up(&peer));
    port.reopen(&peer);
    assert!(port.is_up(&peer));
}

#[test]
fn a_transport_announces_nothing_unless_it_says_otherwise() {
    let peer = NodeId([1; 32]);
    let mut transport = OpenedOnce {
        peer,
        pending: false,
        closed: false,
    };
    assert_eq!(transport.poll_released(Millis(0)), None);
}
