//! Suite de contrat du port `Store` : générique sur l'implémentation, rejouable telle quelle
//! sur un autre `Store` en fournissant sa fabrique.

use mx_core::{
    Attestation, EntityName, Hlc, OpId, Operation, ParentPrefix, Priority, Signature, UnixMillis,
    VerifiedOp,
};
use mx_crypto::{op_id, open, seal, Ed25519Signer};
use mx_ports::{Inserted, Signer, Store, StoreError, SyncKey};

pub(crate) fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

pub(crate) fn hlc(ms: u64) -> Hlc {
    Hlc::default()
        .local_write(UnixMillis(ms))
        .expect("temps dans les 48 bits")
}

pub(crate) fn name(text: &str) -> EntityName {
    text.parse().expect("nom valide")
}

pub(crate) fn verified(
    signer: &Ed25519Signer,
    entity: &str,
    parents: Vec<OpId>,
    at: Hlc,
    payload: &[u8],
) -> VerifiedOp {
    let op = Operation::new(
        name(entity),
        parents,
        at,
        signer.public_key(),
        Priority::Routine,
        payload.to_vec(),
    )
    .expect("opération valide");
    open(seal(&op, signer).expect("auteur = signataire")).expect("signature valide")
}

const STATE: &str = "/t1/c1/state/track/a";
const OBS: &str = "/t1/c1/obs/pos/a";

pub(crate) fn run_all<S: Store>(make: impl Fn() -> S) {
    insert_twice_is_already_present(make());
    heads_are_ops_no_other_cites(make());
    heads_follow_out_of_order_insertions(make());
    latest_obs_is_greatest_hlc(make());
    latest_obs_breaks_ties_by_author_then_id(make());
    missing_parents_lists_cited_but_absent(make());
    sync_keys_pages_in_order(make());
    obs_keeps_only_the_latest_per_entity(&make);
    superseded_obs_is_not_reinserted(make());
    ops_by_prefix_finds_matching_sorted_and_drops_superseded_obs(make());
    entity_ops_returns_sorted_ops_and_updates_on_obs_replacement(make());
    entities_by_author_tracks_unique_sorted_and_obs_replacement(make());
    entities_by_author_page_walks_sorted_pages_and_drops_superseded_obs(make());
    indexed_methods_match_default_fallback(make());
}

pub(crate) fn insert_twice_is_already_present<S: Store>(mut store: S) {
    let alice = signer(1);
    let op = verified(&alice, STATE, vec![], hlc(10), b"x");
    let id = op.id();
    assert_eq!(store.insert(op.clone()).unwrap(), Inserted::New);
    assert_eq!(store.get(&id).unwrap(), Some(op.clone()));
    let keys = store.sync_keys(None, 10).unwrap();
    assert_eq!(store.insert(op).unwrap(), Inserted::AlreadyPresent);
    assert_eq!(store.sync_keys(None, 10).unwrap(), keys);
    assert_eq!(store.heads(&name(STATE)).unwrap(), vec![id]);
}

pub(crate) fn heads_are_ops_no_other_cites<S: Store>(mut store: S) {
    let alice = signer(1);
    let root = verified(&alice, STATE, vec![], hlc(10), b"root");
    let left = verified(&alice, STATE, vec![root.id()], hlc(20), b"left");
    let right = verified(&alice, STATE, vec![root.id()], hlc(21), b"right");
    let other = verified(&alice, "/t1/c1/state/track/b", vec![], hlc(5), b"other");
    for op in [&root, &left, &right, &other] {
        store.insert(op.clone()).unwrap();
    }
    let mut expected = vec![left.id(), right.id()];
    expected.sort();
    let mut heads = store.heads(&name(STATE)).unwrap();
    heads.sort();
    assert_eq!(heads, expected);
    assert_eq!(
        store.heads(&name("/t1/c1/state/track/b")).unwrap(),
        vec![other.id()]
    );
    assert!(store
        .heads(&name("/t1/c1/state/track/z"))
        .unwrap()
        .is_empty());

    let merge = verified(
        &alice,
        STATE,
        vec![left.id(), right.id()],
        hlc(30),
        b"merge",
    );
    store.insert(merge.clone()).unwrap();
    assert_eq!(store.heads(&name(STATE)).unwrap(), vec![merge.id()]);
}

pub(crate) fn heads_follow_out_of_order_insertions<S: Store>(mut store: S) {
    let alice = signer(1);
    let root = verified(&alice, STATE, vec![], hlc(10), b"root");
    let left = verified(&alice, STATE, vec![root.id()], hlc(20), b"left");
    let right = verified(&alice, STATE, vec![root.id()], hlc(21), b"right");
    let merge = verified(
        &alice,
        STATE,
        vec![left.id(), right.id()],
        hlc(30),
        b"merge",
    );
    let tail = verified(&alice, STATE, vec![merge.id()], hlc(40), b"tail");

    store.insert(tail.clone()).unwrap();
    assert_eq!(store.heads(&name(STATE)).unwrap(), vec![tail.id()]);
    store.insert(left.clone()).unwrap();
    let mut expected = vec![left.id(), tail.id()];
    expected.sort();
    assert_eq!(store.heads(&name(STATE)).unwrap(), expected);
    store.insert(merge.clone()).unwrap();
    assert_eq!(store.heads(&name(STATE)).unwrap(), vec![tail.id()]);
    store.insert(root.clone()).unwrap();
    assert_eq!(store.heads(&name(STATE)).unwrap(), vec![tail.id()]);
    store.insert(right.clone()).unwrap();
    assert_eq!(store.heads(&name(STATE)).unwrap(), vec![tail.id()]);
    assert_eq!(store.insert(left).unwrap(), Inserted::AlreadyPresent);
    assert_eq!(store.heads(&name(STATE)).unwrap(), vec![tail.id()]);
}

pub(crate) fn latest_obs_is_greatest_hlc<S: Store>(mut store: S) {
    let alice = signer(1);
    assert_eq!(store.latest_obs(&name(OBS)).unwrap(), None);
    for (entity, order) in [(OBS, [30, 10]), ("/t1/c1/obs/pos/b", [10, 30])] {
        let ops = order.map(|ms| {
            verified(
                &alice,
                entity,
                vec![],
                hlc(ms),
                &[u8::try_from(ms).unwrap()],
            )
        });
        for op in &ops {
            store.insert(op.clone()).unwrap();
        }
        let greatest = ops.iter().find(|op| op.op().hlc() == hlc(30)).cloned();
        assert_eq!(store.latest_obs(&name(entity)).unwrap(), greatest);
    }
    assert_eq!(store.latest_obs(&name("/t1/c1/obs/pos/z")).unwrap(), None);
}

pub(crate) fn latest_obs_breaks_ties_by_author_then_id<S: Store>(mut store: S) {
    let (alice, bob) = (signer(1), signer(2));
    for (entity, high_first) in [("/t1/c1/obs/pos/a", true), ("/t1/c1/obs/pos/b", false)] {
        let by_alice = verified(&alice, entity, vec![], hlc(10), b"a");
        let by_bob = verified(&bob, entity, vec![], hlc(10), b"b");
        let (low, high) = if alice.public_key() < bob.public_key() {
            (by_alice, by_bob)
        } else {
            (by_bob, by_alice)
        };
        let order = if high_first {
            [&high, &low]
        } else {
            [&low, &high]
        };
        for op in order {
            store.insert(op.clone()).unwrap();
        }
        assert_eq!(store.latest_obs(&name(entity)).unwrap(), Some(high));
    }

    for (entity, high_first) in [("/t1/c1/obs/pos/c", true), ("/t1/c1/obs/pos/d", false)] {
        let first = verified(&alice, entity, vec![], hlc(10), b"1");
        let second = verified(&alice, entity, vec![], hlc(10), b"2");
        let (low, high) = if first.id() < second.id() {
            (first, second)
        } else {
            (second, first)
        };
        let order = if high_first {
            [&high, &low]
        } else {
            [&low, &high]
        };
        for op in order {
            store.insert(op.clone()).unwrap();
        }
        assert_eq!(store.latest_obs(&name(entity)).unwrap(), Some(high));
    }
}

pub(crate) fn missing_parents_lists_cited_but_absent<S: Store>(mut store: S) {
    let alice = signer(1);
    let root = verified(&alice, STATE, vec![], hlc(10), b"root");
    let mid = verified(&alice, STATE, vec![root.id()], hlc(20), b"mid");
    let tip = verified(&alice, STATE, vec![mid.id()], hlc(30), b"tip");
    store.insert(tip).unwrap();
    assert_eq!(store.missing_parents().unwrap(), vec![mid.id()]);
    store.insert(mid.clone()).unwrap();
    assert_eq!(store.missing_parents().unwrap(), vec![root.id()]);
    store.insert(root).unwrap();
    assert!(store.missing_parents().unwrap().is_empty());
}

pub(crate) fn sync_keys_pages_in_order<S: Store>(mut store: S) {
    let alice = signer(1);
    let bob = signer(2);
    let mut expected = Vec::new();
    for (i, who) in [&alice, &bob, &alice, &bob, &alice].into_iter().enumerate() {
        let at = hlc(100 - u64::try_from(i).unwrap() * 10);
        let entity = format!("/t1/c1/obs/pos/{i}");
        let op = verified(who, &entity, vec![], at, &[u8::try_from(i).unwrap()]);
        expected.push(SyncKey {
            hlc: at,
            id: op_id(op.op()),
        });
        store.insert(op).unwrap();
    }
    expected.sort();
    let mut seen = Vec::new();
    let mut after = None;
    loop {
        let page = store.sync_keys(after.as_ref(), 2).unwrap();
        assert!(page.len() <= 2);
        let Some(last) = page.last().copied() else {
            break;
        };
        seen.extend(page);
        after = Some(last);
    }
    assert_eq!(seen, expected);
    assert!(store.sync_keys(None, 0).unwrap().is_empty());
    assert_eq!(store.sync_keys(None, 100).unwrap(), expected);
}

const PERMUTATIONS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

pub(crate) fn obs_keeps_only_the_latest_per_entity<S: Store>(make: &impl Fn() -> S) {
    let (alice, bob) = (signer(1), signer(2));
    let other = verified(&alice, "/t1/c1/obs/pos/b", vec![], hlc(5), b"other");
    let by_alice = verified(&alice, OBS, vec![], hlc(20), b"a");
    let by_bob = verified(&bob, OBS, vec![], hlc(20), b"b");
    let (low, high) = if alice.public_key() < bob.public_key() {
        (by_alice, by_bob)
    } else {
        (by_bob, by_alice)
    };
    let ops = [verified(&alice, OBS, vec![], hlc(10), b"old"), low, high];
    for order in PERMUTATIONS {
        let mut store = make();
        store.insert(other.clone()).unwrap();
        for index in order {
            store.insert(ops[index].clone()).unwrap();
        }
        let newest = &ops[2];
        assert_eq!(store.latest_obs(&name(OBS)).unwrap().as_ref(), Some(newest));
        for dropped in &ops[..2] {
            assert_eq!(store.get(&dropped.id()).unwrap(), None);
        }
        assert_eq!(store.get(&newest.id()).unwrap().as_ref(), Some(newest));
        let mut expected = vec![
            SyncKey {
                hlc: other.op().hlc(),
                id: other.id(),
            },
            SyncKey {
                hlc: newest.op().hlc(),
                id: newest.id(),
            },
        ];
        expected.sort();
        assert_eq!(store.sync_keys(None, 10).unwrap(), expected);
        assert_eq!(
            store.latest_obs(&name("/t1/c1/obs/pos/b")).unwrap(),
            Some(other.clone())
        );
    }
}

pub(crate) fn superseded_obs_is_not_reinserted<S: Store>(mut store: S) {
    let alice = signer(1);
    let old = verified(&alice, OBS, vec![], hlc(10), b"old");
    let new = verified(&alice, OBS, vec![], hlc(20), b"new");
    assert_eq!(store.insert(old.clone()).unwrap(), Inserted::New);
    assert_eq!(store.insert(new.clone()).unwrap(), Inserted::New);
    assert_eq!(store.insert(old.clone()).unwrap(), Inserted::AlreadyPresent);
    assert_eq!(store.get(&old.id()).unwrap(), None);
    assert_eq!(store.latest_obs(&name(OBS)).unwrap(), Some(new.clone()));
    assert_eq!(store.sync_keys(None, 10).unwrap().len(), 1);

    let never_seen = verified(&alice, OBS, vec![], hlc(1), b"never seen");
    assert_eq!(
        store.insert(never_seen.clone()).unwrap(),
        Inserted::AlreadyPresent
    );
    assert_eq!(store.get(&never_seen.id()).unwrap(), None);
    assert_eq!(store.sync_keys(None, 10).unwrap().len(), 1);
}

/// Vue d'un `Store` qui ne délègue que les six méthodes de base, afin d'exercer les
/// implémentations par défaut de `ops_by_prefix`, `entity_ops`, `entities_by_author` et
/// `entities_by_author_page`.
pub(crate) struct DefaultView<'a, S>(&'a S);

impl<'a, S: Store> DefaultView<'a, S> {
    pub(crate) fn new(inner: &'a S) -> Self {
        Self(inner)
    }
}

impl<S: Store> Store for DefaultView<'_, S> {
    fn insert(&mut self, _op: VerifiedOp) -> Result<Inserted, StoreError> {
        Err(StoreError::Backend("lecture seule".into()))
    }

    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        self.0.get(id)
    }

    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.0.heads(entity)
    }

    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        self.0.latest_obs(entity)
    }

    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        self.0.missing_parents()
    }

    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        self.0.sync_keys(after, limit)
    }
}

pub(crate) fn ops_by_prefix_finds_matching_sorted_and_drops_superseded_obs<S: Store>(mut store: S) {
    let alice = signer(1);
    let mut ids = Vec::new();
    for i in 0u16..300 {
        let op = verified(
            &alice,
            STATE,
            vec![],
            hlc(u64::from(i) + 1),
            &i.to_be_bytes(),
        );
        ids.push(op.id());
        store.insert(op).unwrap();
    }
    for index in [0usize, 255, 256, 299] {
        let id = ids[index];
        assert_eq!(store.ops_by_prefix(id.prefix()).unwrap(), vec![id]);
    }
    assert_eq!(
        store.ops_by_prefix(ParentPrefix([0xee; 16])).unwrap(),
        Vec::new()
    );

    // Deux opérations partageant le même préfixe de 16 octets.
    let mut lo = [0x42u8; 32];
    lo[31] = 1;
    let mut hi = [0x42u8; 32];
    hi[31] = 2;
    let base = verified(&alice, STATE, vec![], hlc(400), b"shared");
    for id in [OpId(hi), OpId(lo)] {
        let relabeled = VerifiedOp::assume_verified(
            id,
            base.op().clone(),
            Attestation::Unit(Signature([0; 64])),
        );
        store.insert(relabeled).unwrap();
    }
    assert_eq!(
        store.ops_by_prefix(ParentPrefix([0x42; 16])).unwrap(),
        vec![OpId(lo), OpId(hi)]
    );

    // Une obs supplantée ne doit plus être trouvée par son préfixe.
    let old_obs = verified(&alice, OBS, vec![], hlc(10), b"old");
    let new_obs = verified(&alice, OBS, vec![], hlc(20), b"new");
    store.insert(old_obs.clone()).unwrap();
    assert_eq!(
        store.ops_by_prefix(old_obs.id().prefix()).unwrap(),
        vec![old_obs.id()]
    );
    store.insert(new_obs.clone()).unwrap();
    assert!(store
        .ops_by_prefix(old_obs.id().prefix())
        .unwrap()
        .is_empty());
    assert_eq!(
        store.ops_by_prefix(new_obs.id().prefix()).unwrap(),
        vec![new_obs.id()]
    );
}

pub(crate) fn entity_ops_returns_sorted_ops_and_updates_on_obs_replacement<S: Store>(mut store: S) {
    let alice = signer(1);
    let other_state = "/t1/c1/state/track/b";
    let mut expected_a = Vec::new();
    for i in 0u16..300 {
        let entity = if i % 3 == 0 { other_state } else { STATE };
        let op = verified(
            &alice,
            entity,
            vec![],
            hlc(u64::from(i) + 1),
            &i.to_be_bytes(),
        );
        if entity == STATE {
            expected_a.push(op.id());
        }
        store.insert(op).unwrap();
    }
    expected_a.sort();
    assert_eq!(store.entity_ops(&name(STATE)).unwrap(), expected_a);
    assert!(store
        .entity_ops(&name("/t1/c1/state/track/z"))
        .unwrap()
        .is_empty());

    let old_obs = verified(&alice, OBS, vec![], hlc(10), b"old");
    let new_obs = verified(&alice, OBS, vec![], hlc(20), b"new");
    store.insert(old_obs.clone()).unwrap();
    assert_eq!(store.entity_ops(&name(OBS)).unwrap(), vec![old_obs.id()]);
    store.insert(new_obs.clone()).unwrap();
    assert_eq!(store.entity_ops(&name(OBS)).unwrap(), vec![new_obs.id()]);
}

pub(crate) fn entities_by_author_tracks_unique_sorted_and_obs_replacement<S: Store>(mut store: S) {
    let alice = signer(1);
    let bob = signer(2);
    let carol = signer(3);
    let state_b = "/t1/c1/state/track/b";

    // Plusieurs opérations d'un même auteur sur la même entité -> une seule occurrence.
    store
        .insert(verified(&alice, state_b, vec![], hlc(10), b"1"))
        .unwrap();
    store
        .insert(verified(&alice, state_b, vec![], hlc(11), b"2"))
        .unwrap();
    store
        .insert(verified(&alice, STATE, vec![], hlc(12), b"3"))
        .unwrap();
    store
        .insert(verified(&alice, OBS, vec![], hlc(15), b"obs-alice"))
        .unwrap();
    assert_eq!(
        store.entities_by_author(&alice.public_key()).unwrap(),
        vec![name(OBS), name(STATE), name(state_b)]
    );

    // Bob supplante l'obs d'Alice : OBS quitte Alice et passe à Bob.
    store
        .insert(verified(&bob, OBS, vec![], hlc(20), b"obs-bob"))
        .unwrap();
    assert_eq!(
        store.entities_by_author(&alice.public_key()).unwrap(),
        vec![name(STATE), name(state_b)]
    );
    assert_eq!(
        store.entities_by_author(&bob.public_key()).unwrap(),
        vec![name(OBS)]
    );

    // Bob supplante sa propre obs : OBS reste chez Bob.
    store
        .insert(verified(&bob, OBS, vec![], hlc(30), b"obs-bob-2"))
        .unwrap();
    assert_eq!(
        store.entities_by_author(&bob.public_key()).unwrap(),
        vec![name(OBS)]
    );

    // Auteur inconnu : liste vide.
    assert!(store
        .entities_by_author(&carol.public_key())
        .unwrap()
        .is_empty());
}

pub(crate) fn entities_by_author_page_walks_sorted_pages_and_drops_superseded_obs<S: Store>(
    mut store: S,
) {
    let alice = signer(1);
    let bob = signer(2);
    let carol = signer(3);
    for i in 0..12u16 {
        let entity = format!("/t1/c1/state/track/{i:02x}");
        store
            .insert(verified(
                &alice,
                &entity,
                vec![],
                hlc(u64::from(i) + 1),
                b"1",
            ))
            .unwrap();
        store
            .insert(verified(
                &alice,
                &entity,
                vec![],
                hlc(u64::from(i) + 101),
                b"2",
            ))
            .unwrap();
    }
    let obs_a = "/t1/c1/obs/pos/a";
    let obs_b = "/t1/c1/obs/pos/b";
    store
        .insert(verified(&alice, obs_a, vec![], hlc(200), b"a"))
        .unwrap();
    store
        .insert(verified(&alice, obs_b, vec![], hlc(201), b"b"))
        .unwrap();
    for i in 0..2u16 {
        let entity = format!("/t1/c1/state/track/bob{i:02x}");
        store
            .insert(verified(&bob, &entity, vec![], hlc(u64::from(i) + 1), b"b"))
            .unwrap();
    }

    let expected = store.entities_by_author(&alice.public_key()).unwrap();
    assert_eq!(expected.len(), 14);
    let mut seen = Vec::new();
    let mut after: Option<EntityName> = None;
    loop {
        let page = store
            .entities_by_author_page(&alice.public_key(), after.as_ref(), 4)
            .unwrap();
        assert!(page.len() <= 4);
        if page.is_empty() {
            break;
        }
        if let Some(cursor) = &after {
            assert!(page.iter().all(|entity| entity > cursor));
        }
        after = page.last().cloned();
        seen.extend(page);
    }
    assert_eq!(seen, expected);
    assert_eq!(
        store
            .entities_by_author_page(&alice.public_key(), Some(&expected[5]), 4)
            .unwrap(),
        expected[6..10]
    );

    // Bob supplante l'obs b d'Alice : elle quitte le parcours d'Alice et entre dans celui de Bob.
    store
        .insert(verified(&bob, obs_b, vec![], hlc(300), b"bob"))
        .unwrap();
    let alice_now = store
        .entities_by_author_page(&alice.public_key(), None, 100)
        .unwrap();
    assert_eq!(
        alice_now,
        store.entities_by_author(&alice.public_key()).unwrap()
    );
    assert_eq!(alice_now.len(), 13);
    assert!(alice_now.iter().all(|entity| entity != &name(obs_b)));

    let bob_expected = store.entities_by_author(&bob.public_key()).unwrap();
    assert_eq!(
        store
            .entities_by_author_page(&bob.public_key(), None, 100)
            .unwrap(),
        bob_expected
    );
    assert!(bob_expected.contains(&name(obs_b)));
    assert_eq!(
        store
            .entities_by_author_page(&bob.public_key(), Some(&bob_expected[0]), 2)
            .unwrap(),
        bob_expected[1..3]
    );

    // Limite nulle, curseur au-delà de la dernière, auteur inconnu.
    assert_eq!(
        store
            .entities_by_author_page(&bob.public_key(), None, 0)
            .unwrap(),
        Vec::new()
    );
    assert_eq!(
        store
            .entities_by_author_page(&bob.public_key(), bob_expected.last(), 2)
            .unwrap(),
        Vec::new()
    );
    assert_eq!(
        store
            .entities_by_author_page(&carol.public_key(), None, 4)
            .unwrap(),
        Vec::new()
    );
}

pub(crate) fn indexed_methods_match_default_fallback<S: Store>(mut store: S) {
    let alice = signer(1);
    let bob = signer(2);
    let entities = [
        STATE,
        "/t1/c1/state/track/b",
        OBS,
        "/t1/c1/obs/pos/b",
        "/t1/c1/state/track/absent",
    ];
    let ops = vec![
        verified(&alice, STATE, vec![], hlc(10), b"s1"),
        verified(&bob, STATE, vec![], hlc(11), b"s2"),
        verified(&alice, "/t1/c1/state/track/b", vec![], hlc(12), b"s3"),
        verified(&alice, OBS, vec![], hlc(10), b"o1"),
        verified(&bob, OBS, vec![], hlc(20), b"o2"),
        verified(&alice, OBS, vec![], hlc(5), b"o-old"),
        verified(&bob, "/t1/c1/obs/pos/b", vec![], hlc(15), b"o3"),
    ];
    let mut prefixes: Vec<ParentPrefix> = ops.iter().map(|op| op.id().prefix()).collect();
    prefixes.push(ParentPrefix([0xff; 16]));
    for op in ops {
        store.insert(op).unwrap();
    }

    let fallback = DefaultView::new(&store);
    for prefix in prefixes {
        assert_eq!(
            store.ops_by_prefix(prefix).unwrap(),
            fallback.ops_by_prefix(prefix).unwrap()
        );
    }
    for entity in entities {
        let entity = name(entity);
        assert_eq!(
            store.entity_ops(&entity).unwrap(),
            fallback.entity_ops(&entity).unwrap()
        );
    }
    for who in [&alice, &bob, &signer(3)] {
        let key = who.public_key();
        assert_eq!(
            store.entities_by_author(&key).unwrap(),
            fallback.entities_by_author(&key).unwrap()
        );
        let cursors = [
            None,
            Some(name(entities[0])),
            Some(name(entities[entities.len() - 1])),
        ];
        for cursor in &cursors {
            for limit in [0usize, 1, 2, 10] {
                assert_eq!(
                    store
                        .entities_by_author_page(&key, cursor.as_ref(), limit)
                        .unwrap(),
                    fallback
                        .entities_by_author_page(&key, cursor.as_ref(), limit)
                        .unwrap()
                );
            }
        }
    }
}
