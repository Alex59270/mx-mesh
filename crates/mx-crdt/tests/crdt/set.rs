use mx_core::{Hlc, OpId};
use mx_crdt::{EntityState, Mutation, Snapshot, StateError};

use crate::support::{author, entry, id, name, MemDag, SET};

fn add(element: &[u8]) -> Vec<u8> {
    Mutation::Add(element.to_vec()).encode().expect("encodable")
}

fn remove(element: &[u8]) -> Vec<u8> {
    Mutation::Remove(element.to_vec())
        .encode()
        .expect("encodable")
}

fn set() -> EntityState {
    EntityState::new(&name(SET)).expect("state")
}

fn apply(
    state: &mut EntityState,
    dag: &mut MemDag,
    op: u8,
    parents: &[u8],
    hlc: u64,
    payload: &[u8],
) {
    let parents: Vec<OpId> = parents.iter().map(|&p| id(p)).collect();
    dag.record(id(op), &parents);
    state
        .apply(&entry(id(op), &parents, hlc, author(1), payload), dag)
        .expect("mutation valide");
}

/// Valeur publiée : tableau CBOR canonique des éléments vivants, triés, écrit à la main.
fn members(state: &EntityState) -> Option<Vec<u8>> {
    state.snapshot().map(|snapshot| snapshot.value)
}

const EMPTY: [u8; 1] = [0x80];
const X: [u8; 3] = [0x81, 0x41, b'x'];
const XY: [u8; 5] = [0x82, 0x41, b'x', 0x41, b'y'];

#[test]
fn a_set_nobody_wrote_has_no_value() {
    assert_eq!(set().snapshot(), None);
}

#[test]
fn an_add_gives_the_element_and_the_greatest_hlc() {
    let (mut state, mut dag) = (set(), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 10, &add(b"x"));
    assert_eq!(
        state.snapshot(),
        Some(Snapshot {
            hlc: Hlc::from_raw(10),
            value: X.to_vec()
        })
    );
}

#[test]
fn the_elements_are_distinct_and_sorted_whatever_the_order_of_the_adds() {
    let (mut state, mut dag) = (set(), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &add(b"y"));
    apply(&mut state, &mut dag, 2, &[], 2, &add(b"x"));
    apply(&mut state, &mut dag, 3, &[], 3, &add(b"x"));
    assert_eq!(members(&state), Some(XY.to_vec()));
}

#[test]
fn a_remove_erases_the_adds_it_descends_from() {
    let (mut state, mut dag) = (set(), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &add(b"x"));
    apply(&mut state, &mut dag, 2, &[1], 2, &remove(b"x"));
    assert_eq!(members(&state), Some(EMPTY.to_vec()));
}

#[test]
fn a_remove_erases_every_add_of_the_element_it_has_seen_even_through_a_chain() {
    let (mut state, mut dag) = (set(), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &add(b"x"));
    apply(&mut state, &mut dag, 2, &[1], 2, &add(b"y"));
    apply(&mut state, &mut dag, 3, &[], 3, &add(b"x"));
    apply(&mut state, &mut dag, 4, &[2, 3], 4, &remove(b"x"));
    assert_eq!(members(&state), Some(vec![0x81, 0x41, b'y']));
}

#[test]
fn a_remove_leaves_the_other_elements() {
    let (mut state, mut dag) = (set(), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &add(b"x"));
    apply(&mut state, &mut dag, 2, &[], 2, &add(b"y"));
    apply(&mut state, &mut dag, 3, &[1, 2], 3, &remove(b"y"));
    assert_eq!(members(&state), Some(X.to_vec()));
}

#[test]
fn a_concurrent_add_survives_the_remove_whatever_the_hlc_and_the_arrival_order() {
    for (add_hlc, remove_hlc, add_last) in
        [(1, 9, true), (9, 1, true), (1, 9, false), (9, 1, false)]
    {
        let (mut state, mut dag) = (set(), MemDag::new());
        apply(&mut state, &mut dag, 1, &[], 1, &add(b"x"));
        if !add_last {
            apply(&mut state, &mut dag, 3, &[], add_hlc, &add(b"x"));
        }
        apply(&mut state, &mut dag, 2, &[1], remove_hlc, &remove(b"x"));
        if add_last {
            apply(&mut state, &mut dag, 3, &[], add_hlc, &add(b"x"));
        }
        assert_eq!(members(&state), Some(X.to_vec()));
    }
}

#[test]
fn an_add_after_a_remove_brings_the_element_back() {
    let (mut state, mut dag) = (set(), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &add(b"x"));
    apply(&mut state, &mut dag, 2, &[1], 2, &remove(b"x"));
    apply(&mut state, &mut dag, 3, &[2], 3, &add(b"x"));
    assert_eq!(members(&state), Some(X.to_vec()));
}

#[test]
fn a_remove_seen_late_by_an_older_replica_still_erases_the_adds_it_descends_from() {
    let (mut full, mut dag) = (set(), MemDag::new());
    apply(&mut full, &mut dag, 1, &[], 1, &add(b"x"));
    apply(&mut full, &mut dag, 2, &[1], 2, &remove(b"x"));
    let mut past = set();
    past.apply(&entry(id(1), &[], 1, author(1), &add(b"x")), &dag)
        .expect("mutation valide");
    past.merge(&full, &dag).expect("même type");
    full.merge(&set_of(&dag, &[(1, &[], 1, add(b"x"))]), &dag)
        .expect("même type");
    assert_eq!(members(&past), Some(EMPTY.to_vec()));
    assert_eq!(past, full);
}

fn set_of(dag: &MemDag, ops: &[(u8, &[u8], u64, Vec<u8>)]) -> EntityState {
    let mut state = set();
    for (op, parents, hlc, payload) in ops {
        let parents: Vec<OpId> = parents.iter().map(|&p| id(p)).collect();
        state
            .apply(&entry(id(*op), &parents, *hlc, author(1), payload), dag)
            .expect("mutation valide");
    }
    state
}

#[test]
fn the_same_operation_applied_twice_changes_nothing() {
    let (mut state, mut dag) = (set(), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &add(b"x"));
    let once = state.clone();
    apply(&mut state, &mut dag, 1, &[], 1, &add(b"x"));
    assert_eq!(state, once);
}

#[test]
fn a_merge_of_heads_without_content_changes_nothing() {
    let (mut state, mut dag) = (set(), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &add(b"x"));
    let before = state.clone();
    apply(&mut state, &mut dag, 2, &[1], 2, &[]);
    assert_eq!(state, before);
}

#[test]
fn a_register_mutation_is_ignored_by_a_set_and_the_reverse() {
    let (mut state, mut dag) = (set(), MemDag::new());
    let register = Mutation::Set(b"x".to_vec()).encode().expect("encodable");
    apply(&mut state, &mut dag, 1, &[], 1, &register);
    assert_eq!(state.snapshot(), None);
    let mut lww = EntityState::new(&name(crate::support::STATE)).expect("state");
    lww.apply(&entry(id(2), &[], 1, author(1), &add(b"x")), &dag)
        .expect("ignorée");
    assert_eq!(lww.snapshot(), None);
}

#[test]
fn a_malformed_mutation_is_refused_and_leaves_the_state_untouched() {
    let (mut state, mut dag) = (set(), MemDag::new());
    apply(&mut state, &mut dag, 1, &[], 1, &add(b"x"));
    let before = state.clone();
    let refused = state.apply(&entry(id(2), &[], 2, author(1), &[0xff]), &dag);
    assert!(matches!(refused, Err(StateError::Mutation(_))));
    assert_eq!(state, before);
}

#[test]
fn a_set_and_a_register_do_not_merge() {
    let dag = MemDag::new();
    let mut state = set();
    let register = EntityState::new(&name(crate::support::STATE)).expect("state");
    assert!(matches!(
        state.merge(&register, &dag),
        Err(StateError::KindMismatch)
    ));
}
