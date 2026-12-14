//! Suite de contrat du port `Store` : générique sur l'implémentation, rejouable telle quelle
//! sur un autre `Store` en fournissant sa fabrique.

use mx_core::{EntityName, Hlc, OpId, Operation, Priority, UnixMillis, VerifiedOp};
use mx_crypto::{op_id, open, seal, Ed25519Signer};
use mx_ports::{Inserted, Signer, Store};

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
    latest_obs_is_greatest_hlc(make());
    latest_obs_breaks_ties_by_author_then_id(make());
    missing_parents_lists_cited_but_absent(make());
    sync_keys_pages_in_order(make());
    obs_keeps_only_the_latest_per_entity(&make);
    superseded_obs_is_not_reinserted(make());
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
        expected.push(mx_ports::SyncKey {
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
            mx_ports::SyncKey {
                hlc: other.op().hlc(),
                id: other.id(),
            },
            mx_ports::SyncKey {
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
