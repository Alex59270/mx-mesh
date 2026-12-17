use mx_core::{Hlc, OpId};
use mx_crdt::{EntityState, Mutation, MutationError, Snapshot, StateError};

use crate::support::{author, entry, id, name, MemDag, STATE};

/// `(hlc, auteur, identifiant d'opération)`.
type Stamp = (u64, u8, u8);
type Judge = fn(&MutationError) -> bool;

fn set(value: &[u8]) -> Vec<u8> {
    Mutation::Set(value.to_vec()).encode().expect("encodable")
}

fn register() -> EntityState {
    EntityState::new(&name(STATE)).expect("state")
}

fn write(
    state: &mut EntityState,
    dag: &mut MemDag,
    op: u8,
    parents: &[u8],
    hlc: u64,
    by: u8,
    payload: &[u8],
) {
    let parents: Vec<OpId> = parents.iter().map(|&p| id(p)).collect();
    dag.record(id(op), &parents);
    state
        .apply(&entry(id(op), &parents, hlc, author(by), payload), dag)
        .expect("mutation valide");
}

fn value_of(state: &EntityState) -> Option<Vec<u8>> {
    state.snapshot().map(|snapshot| snapshot.value)
}

#[test]
fn a_register_without_write_has_no_value() {
    assert_eq!(register().snapshot(), None);
}

#[test]
fn a_set_gives_the_value_and_its_hlc() {
    let (mut state, mut dag) = (register(), MemDag::new());
    write(&mut state, &mut dag, 1, &[], 10, 1, &set(b"a"));
    assert_eq!(
        state.snapshot(),
        Some(Snapshot {
            hlc: Hlc::from_raw(10),
            value: b"a".to_vec()
        })
    );
}

#[test]
fn a_descendant_overwrites_its_ancestor_even_with_a_smaller_hlc() {
    let (mut state, mut dag) = (register(), MemDag::new());
    write(&mut state, &mut dag, 1, &[], 100, 1, &set(b"ancestor"));
    write(&mut state, &mut dag, 2, &[1], 5, 1, &set(b"descendant"));
    assert_eq!(value_of(&state), Some(b"descendant".to_vec()));
}

#[test]
fn concurrent_writes_are_ordered_by_hlc_then_author_then_op_id() {
    let cases: [(Stamp, Stamp, &[u8]); 3] = [
        ((10, 1, 1), (20, 1, 2), b"second"),
        ((10, 1, 1), (10, 2, 2), b"second"),
        ((10, 2, 2), (10, 2, 1), b"first"),
    ];
    for (first, second, expected) in cases {
        for swap in [false, true] {
            let (mut state, mut dag) = (register(), MemDag::new());
            let writes = [(first, b"first".as_slice()), (second, b"second".as_slice())];
            let order = if swap { [1, 0] } else { [0, 1] };
            for index in order {
                let ((hlc, by, op), value) = writes[index];
                write(&mut state, &mut dag, op, &[], hlc, by, &set(value));
            }
            assert_eq!(value_of(&state).as_deref(), Some(expected));
        }
    }
}

#[test]
fn a_merge_of_heads_without_content_leaves_the_state_unchanged() {
    let (mut state, mut dag) = (register(), MemDag::new());
    write(&mut state, &mut dag, 1, &[], 10, 1, &set(b"low"));
    write(&mut state, &mut dag, 2, &[], 20, 2, &set(b"high"));
    let before = state.clone();
    write(&mut state, &mut dag, 3, &[1, 2], 30, 3, &[]);
    assert_eq!(state, before);
    assert_eq!(value_of(&state), Some(b"high".to_vec()));
}

#[test]
fn a_write_overwrites_the_heads_it_reaches_through_a_content_free_merge() {
    let (mut state, mut dag) = (register(), MemDag::new());
    write(&mut state, &mut dag, 1, &[], 90, 1, &set(b"loud"));
    write(&mut state, &mut dag, 2, &[], 20, 2, &set(b"other"));
    write(&mut state, &mut dag, 3, &[1, 2], 30, 3, &[]);
    write(&mut state, &mut dag, 4, &[3], 5, 4, &set(b"after"));
    assert_eq!(value_of(&state), Some(b"after".to_vec()));
}

#[test]
fn the_same_operation_applied_twice_changes_nothing() {
    let (mut state, mut dag) = (register(), MemDag::new());
    write(&mut state, &mut dag, 1, &[], 10, 1, &set(b"a"));
    let once = state.clone();
    write(&mut state, &mut dag, 1, &[], 10, 1, &set(b"a"));
    assert_eq!(state, once);
}

#[test]
fn a_set_is_a_canonical_cbor_pair_and_a_merge_of_heads_has_no_content() {
    assert_eq!(set(b"ab"), [0x82, 0x00, 0x42, b'a', b'b']);
    assert_eq!(Mutation::NoOp.encode(), Ok(Vec::new()));
    assert_eq!(Mutation::decode(&[]), Ok(Mutation::NoOp));
    assert_eq!(
        Mutation::decode(&set(b"ab")),
        Ok(Mutation::Set(b"ab".to_vec()))
    );
}

#[test]
fn a_malformed_mutation_is_refused_with_a_reason_and_leaves_the_state_untouched() {
    let cases: [(&[u8], Judge); 5] = [
        (&[0x82, 0x00, 0x05], |e| matches!(e, MutationError::Shape)),
        (&[0xff], |e| matches!(e, MutationError::Codec(_))),
        (&[0x05], |e| matches!(e, MutationError::Shape)),
        (&[0x82, 0x07, 0x40], |e| {
            matches!(e, MutationError::UnknownTag(7))
        }),
        (&[0x83, 0x00, 0x40, 0x40], |e| {
            matches!(e, MutationError::Shape)
        }),
    ];
    for (payload, expected) in cases {
        let mut state = register();
        let dag = MemDag::new();
        let before = state.clone();
        let result = state.apply(&entry(id(1), &[], 1, author(1), payload), &dag);
        match result {
            Err(StateError::Mutation(error)) => assert!(expected(&error), "{payload:?}: {error}"),
            other => panic!("refus attendu pour {payload:?}, obtenu {other:?}"),
        }
        assert_eq!(state, before);
    }
}

#[test]
fn a_non_canonical_mutation_is_refused() {
    assert!(matches!(
        Mutation::decode(&[0x98, 0x02, 0x00, 0x40]),
        Err(MutationError::Codec(_))
    ));
}
