use mx_core::{Hlc, OpId};
use mx_crdt::{EntityState, Mutation, Snapshot, StateError};

use crate::support::{author, entry, id, name, MemDag, MAP, MAPSET, SET};

fn put(key: &[u8], value: &[u8]) -> Vec<u8> {
    Mutation::Put {
        key: key.to_vec(),
        value: value.to_vec(),
    }
    .encode()
    .expect("encodable")
}

fn add_to(key: &[u8], element: &[u8]) -> Vec<u8> {
    Mutation::AddTo {
        key: key.to_vec(),
        element: element.to_vec(),
    }
    .encode()
    .expect("encodable")
}

fn drop_from(key: &[u8], element: &[u8]) -> Vec<u8> {
    Mutation::DropFrom {
        key: key.to_vec(),
        element: element.to_vec(),
    }
    .encode()
    .expect("encodable")
}

fn remove_key(key: &[u8]) -> Vec<u8> {
    Mutation::RemoveKey { key: key.to_vec() }
        .encode()
        .expect("encodable")
}

fn fresh(entity: &str) -> EntityState {
    EntityState::new(&name(entity)).expect("state")
}

fn apply_by(
    state: &mut EntityState,
    dag: &mut MemDag,
    (op, by): (u8, u8),
    parents: &[u8],
    hlc: u64,
    payload: &[u8],
) {
    let parents: Vec<OpId> = parents.iter().map(|&p| id(p)).collect();
    dag.record(id(op), &parents);
    state
        .apply(&entry(id(op), &parents, hlc, author(by), payload), dag)
        .expect("mutation valide");
}

fn apply(
    state: &mut EntityState,
    dag: &mut MemDag,
    op: u8,
    parents: &[u8],
    hlc: u64,
    payload: &[u8],
) {
    apply_by(state, dag, (op, 1), parents, hlc, payload);
}

fn value(state: &EntityState) -> Option<Vec<u8>> {
    state.snapshot().map(|snapshot| snapshot.value)
}

const EMPTY: [u8; 1] = [0x80];
const K_V: [u8; 6] = [0x81, 0x82, 0x41, b'k', 0x41, b'v'];
const K_W: [u8; 6] = [0x81, 0x82, 0x41, b'k', 0x41, b'w'];
const J_V: [u8; 6] = [0x81, 0x82, 0x41, b'j', 0x41, b'v'];
const J_V_K_W: [u8; 11] = [
    0x82, 0x82, 0x41, b'j', 0x41, b'v', 0x82, 0x41, b'k', 0x41, b'w',
];
const K_E: [u8; 7] = [0x81, 0x82, 0x41, b'k', 0x81, 0x41, b'e'];
const K_EF: [u8; 9] = [0x81, 0x82, 0x41, b'k', 0x82, 0x41, b'e', 0x41, b'f'];

#[test]
fn a_map_nobody_wrote_has_no_value_and_one_that_got_only_empty_contents_neither() {
    assert_eq!(fresh(MAP).snapshot(), None);
    assert_eq!(fresh(MAPSET).snapshot(), None);
    let (mut state, mut dag) = (fresh(MAP), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &[]);
    assert_eq!(state.snapshot(), None);
}

#[test]
fn a_put_gives_the_key_its_value_and_the_greatest_hlc() {
    let (mut state, mut dag) = (fresh(MAP), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 10, &put(b"k", b"v"));
    assert_eq!(
        state.snapshot(),
        Some(Snapshot {
            hlc: Hlc::from_raw(10),
            value: K_V.to_vec()
        })
    );
}

#[test]
fn the_keys_are_distinct_and_sorted_whatever_the_order_of_the_puts() {
    let (mut state, mut dag) = (fresh(MAP), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &put(b"k", b"w"));
    apply(&mut state, &mut dag, 2, &[], 2, &put(b"j", b"v"));
    assert_eq!(value(&state), Some(J_V_K_W.to_vec()));
}

#[test]
fn a_descendant_put_replaces_its_ancestor_whatever_the_hlc() {
    let (mut state, mut dag) = (fresh(MAP), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 9, &put(b"k", b"v"));
    apply(&mut state, &mut dag, 2, &[1], 1, &put(b"k", b"w"));
    assert_eq!(value(&state), Some(K_W.to_vec()));
}

#[test]
fn concurrent_puts_on_a_key_are_ordered_by_hlc_then_author_then_op_id_in_any_arrival_order() {
    for last_first in [false, true] {
        for (hlcs, authors, expected) in [
            ((1, 2), (9, 1), K_W),
            ((2, 1), (1, 9), K_V),
            ((1, 1), (1, 2), K_W),
        ] {
            let (mut state, mut dag) = (fresh(MAP), MemDag::new());
            let ops = [
                ((1, authors.0), hlcs.0, put(b"k", b"v")),
                ((2, authors.1), hlcs.1, put(b"k", b"w")),
            ];
            for (who, hlc, payload) in if last_first {
                vec![ops[1].clone(), ops[0].clone()]
            } else {
                ops.to_vec()
            } {
                apply_by(&mut state, &mut dag, who, &[], hlc, &payload);
            }
            assert_eq!(value(&state), Some(expected.to_vec()));
        }
    }
    let (mut state, mut dag) = (fresh(MAP), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &put(b"k", b"v"));
    apply(&mut state, &mut dag, 2, &[], 1, &put(b"k", b"w"));
    assert_eq!(value(&state), Some(K_W.to_vec()));
}

#[test]
fn nodes_that_touch_different_keys_during_a_cut_end_with_the_same_map() {
    let mut dag = MemDag::new();
    let (mut a, mut b) = (fresh(MAP), fresh(MAP));
    apply(&mut a, &mut dag, 1, &[], 1, &put(b"j", b"v"));
    apply(&mut b, &mut dag, 2, &[], 2, &put(b"k", b"w"));
    let a_before = a.clone();
    a.merge(&b, &dag).expect("même type");
    b.merge(&a_before, &dag).expect("même type");
    assert_eq!(value(&a), Some(J_V_K_W.to_vec()));
    assert_eq!(a, b);
}

#[test]
fn a_remove_key_erases_the_puts_it_descends_from() {
    let (mut state, mut dag) = (fresh(MAP), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &put(b"k", b"v"));
    apply(&mut state, &mut dag, 2, &[], 2, &put(b"j", b"v"));
    apply(&mut state, &mut dag, 3, &[1, 2], 3, &remove_key(b"k"));
    assert_eq!(value(&state), Some(J_V.to_vec()));
    apply(&mut state, &mut dag, 4, &[3], 4, &remove_key(b"j"));
    assert_eq!(value(&state), Some(EMPTY.to_vec()));
}

#[test]
fn a_put_concurrent_with_a_remove_key_survives_whatever_the_hlc_and_the_arrival_order() {
    for (put_hlc, remove_hlc, put_last) in
        [(1, 9, true), (9, 1, true), (1, 9, false), (9, 1, false)]
    {
        let (mut state, mut dag) = (fresh(MAP), MemDag::new());
        apply(&mut state, &mut dag, 1, &[], 1, &put(b"k", b"v"));
        if !put_last {
            apply(&mut state, &mut dag, 3, &[], put_hlc, &put(b"k", b"w"));
        }
        apply(&mut state, &mut dag, 2, &[1], remove_hlc, &remove_key(b"k"));
        if put_last {
            apply(&mut state, &mut dag, 3, &[], put_hlc, &put(b"k", b"w"));
        }
        assert_eq!(value(&state), Some(K_W.to_vec()));
    }
}

#[test]
fn a_put_after_a_remove_key_brings_the_key_back() {
    let (mut state, mut dag) = (fresh(MAP), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &put(b"k", b"v"));
    apply(&mut state, &mut dag, 2, &[1], 2, &remove_key(b"k"));
    apply(&mut state, &mut dag, 3, &[2], 3, &put(b"k", b"w"));
    assert_eq!(value(&state), Some(K_W.to_vec()));
}

#[test]
fn a_remove_key_seen_late_by_an_older_replica_still_erases_the_puts_it_descends_from() {
    let (mut full, mut dag) = (fresh(MAP), MemDag::new());
    apply(&mut full, &mut dag, 1, &[], 1, &put(b"k", b"v"));
    apply(&mut full, &mut dag, 2, &[1], 2, &remove_key(b"k"));
    let mut past = fresh(MAP);
    past.apply(&entry(id(1), &[], 1, author(1), &put(b"k", b"v")), &dag)
        .expect("mutation valide");
    let mut stale = past.clone();
    past.merge(&full, &dag).expect("même type");
    full.merge(&stale, &dag).expect("même type");
    assert_eq!(value(&past), Some(EMPTY.to_vec()));
    assert_eq!(past, full);
    stale.merge(&past, &dag).expect("même type");
    assert_eq!(stale, past);
}

#[test]
fn the_same_operation_applied_twice_or_an_empty_content_changes_nothing() {
    for (entity, payload) in [(MAP, put(b"k", b"v")), (MAPSET, add_to(b"k", b"e"))] {
        let (mut state, mut dag) = (fresh(entity), MemDag::new());
        apply(&mut state, &mut dag, 1, &[], 1, &payload);
        let once = state.clone();
        apply(&mut state, &mut dag, 1, &[], 1, &payload);
        assert_eq!(state, once);
        apply(&mut state, &mut dag, 2, &[1], 2, &[]);
        assert_eq!(state, once);
    }
}

#[test]
fn mutations_of_other_types_are_ignored_and_a_malformed_one_is_refused() {
    let (mut state, mut dag) = (fresh(MAP), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &add_to(b"k", b"e"));
    apply(&mut state, &mut dag, 2, &[], 2, &drop_from(b"k", b"e"));
    assert_eq!(state.snapshot(), None);
    apply(&mut state, &mut dag, 3, &[], 3, &put(b"k", b"v"));
    let before = state.clone();
    let refused = state.apply(&entry(id(4), &[], 4, author(1), &[0xff]), &dag);
    assert!(matches!(refused, Err(StateError::Mutation(_))));
    assert_eq!(state, before);
    let mut mapset = fresh(MAPSET);
    apply(&mut mapset, &mut dag, 5, &[], 5, &put(b"k", b"v"));
    assert_eq!(mapset.snapshot(), None);
}

#[test]
fn maps_of_different_types_do_not_merge() {
    let dag = MemDag::new();
    for (left, right) in [(MAP, MAPSET), (MAP, SET), (MAPSET, MAP)] {
        let mut state = fresh(left);
        assert!(matches!(
            state.merge(&fresh(right), &dag),
            Err(StateError::KindMismatch)
        ));
    }
}

#[test]
fn a_mapset_key_holds_its_live_elements_sorted_and_distinct() {
    let (mut state, mut dag) = (fresh(MAPSET), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 7, &add_to(b"k", b"f"));
    apply(&mut state, &mut dag, 2, &[], 3, &add_to(b"k", b"e"));
    apply(&mut state, &mut dag, 3, &[], 4, &add_to(b"k", b"e"));
    assert_eq!(
        state.snapshot(),
        Some(Snapshot {
            hlc: Hlc::from_raw(7),
            value: K_EF.to_vec()
        })
    );
}

#[test]
fn a_drop_erases_only_the_adds_it_descends_from_and_the_key_goes_with_its_last_element() {
    let (mut state, mut dag) = (fresh(MAPSET), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &add_to(b"k", b"e"));
    apply(&mut state, &mut dag, 2, &[], 2, &add_to(b"k", b"f"));
    apply(&mut state, &mut dag, 3, &[1, 2], 3, &drop_from(b"k", b"f"));
    assert_eq!(value(&state), Some(K_E.to_vec()));
    apply(&mut state, &mut dag, 4, &[3], 4, &drop_from(b"k", b"e"));
    assert_eq!(value(&state), Some(EMPTY.to_vec()));
}

#[test]
fn a_remove_key_erases_every_element_it_has_seen_and_a_concurrent_add_survives() {
    for add_last in [true, false] {
        let (mut state, mut dag) = (fresh(MAPSET), MemDag::new());
        apply(&mut state, &mut dag, 1, &[], 1, &add_to(b"k", b"e"));
        apply(&mut state, &mut dag, 2, &[], 2, &add_to(b"k", b"f"));
        apply(&mut state, &mut dag, 5, &[], 2, &add_to(b"j", b"e"));
        if !add_last {
            apply(&mut state, &mut dag, 4, &[], 1, &add_to(b"k", b"e"));
        }
        apply(&mut state, &mut dag, 3, &[1, 2], 9, &remove_key(b"k"));
        if add_last {
            apply(&mut state, &mut dag, 4, &[], 1, &add_to(b"k", b"e"));
        }
        assert_eq!(
            value(&state),
            Some(vec![
                0x82, 0x82, 0x41, b'j', 0x81, 0x41, b'e', 0x82, 0x41, b'k', 0x81, 0x41, b'e'
            ])
        );
    }
}

#[test]
fn a_remove_key_seen_late_by_an_older_mapset_replica_erases_the_adds_it_descends_from() {
    let (mut full, mut dag) = (fresh(MAPSET), MemDag::new());
    apply(&mut full, &mut dag, 1, &[], 1, &add_to(b"k", b"e"));
    apply(&mut full, &mut dag, 2, &[1], 2, &remove_key(b"k"));
    let mut past = fresh(MAPSET);
    past.apply(&entry(id(1), &[], 1, author(1), &add_to(b"k", b"e")), &dag)
        .expect("mutation valide");
    let stale = past.clone();
    past.merge(&full, &dag).expect("même type");
    full.merge(&stale, &dag).expect("même type");
    assert_eq!(value(&past), Some(EMPTY.to_vec()));
    assert_eq!(past, full);
}

#[test]
fn an_add_after_a_remove_key_brings_the_element_back() {
    let (mut state, mut dag) = (fresh(MAPSET), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &add_to(b"k", b"e"));
    apply(&mut state, &mut dag, 2, &[1], 2, &remove_key(b"k"));
    apply(&mut state, &mut dag, 3, &[2], 3, &add_to(b"k", b"e"));
    assert_eq!(value(&state), Some(K_E.to_vec()));
}

#[test]
fn an_element_emptied_by_a_remove_key_leaves_the_state_however_it_is_built() {
    let mut dag = MemDag::new();
    let (add, remove) = (add_to(b"k", b"e"), remove_key(b"k"));
    let mut applied = fresh(MAPSET);
    apply(&mut applied, &mut dag, 1, &[], 1, &add);
    let mut merged = applied.clone();
    apply(&mut applied, &mut dag, 2, &[1], 2, &remove);
    let parents = [id(1)];
    let rebuilt = EntityState::rebuild(
        &name(MAPSET),
        [
            entry(id(1), &[], 1, author(1), &add),
            entry(id(2), &parents, 2, author(1), &remove),
        ],
        &dag,
    )
    .expect("rebuild");
    merged.merge(&applied, &dag).expect("même type");
    // La clé, et un retrait : identifiant et HLC.
    for state in [&applied, &rebuilt, &merged] {
        assert_eq!(state.retained_bytes(), 1 + 32 + 8);
    }
    assert_eq!(applied, rebuilt);
    assert_eq!(applied, merged);
}

#[test]
fn a_remove_key_erases_no_element_of_another_key_even_when_it_descends_from_it() {
    let (mut state, mut dag) = (fresh(MAPSET), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &add_to(b"j", b"e"));
    apply(&mut state, &mut dag, 2, &[1], 2, &add_to(b"a", b"e"));
    apply(&mut state, &mut dag, 3, &[2], 3, &remove_key(b"a"));
    // La fusion repasse par la purge.
    let other = state.clone();
    state.merge(&other, &dag).expect("même type");
    assert_eq!(
        value(&state),
        Some(vec![0x81, 0x82, 0x41, b'j', 0x81, 0x41, b'e'])
    );
}
