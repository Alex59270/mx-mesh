use mx_core::OpId;
use mx_crdt::{EntityState, Mutation};

use crate::support::{author, entry, id, name, MemDag, MAP, MAPSET, OBS, SET, STATE};

fn apply(state: &mut EntityState, dag: &mut MemDag, op: u8, parents: &[u8], mutation: &Mutation) {
    let parents: Vec<OpId> = parents.iter().map(|&p| id(p)).collect();
    dag.record(id(op), &parents);
    let payload = mutation.encode().expect("encodable");
    state
        .apply(
            &entry(id(op), &parents, u64::from(op), author(1), &payload),
            dag,
        )
        .expect("mutation valide");
}

fn fresh(text: &str) -> (EntityState, MemDag) {
    (EntityState::new(&name(text)).expect("state"), MemDag::new())
}

fn set(value: &[u8]) -> Mutation {
    Mutation::Set(value.to_vec())
}

#[test]
fn an_empty_state_retains_nothing() {
    for text in [OBS, STATE, SET, MAP, MAPSET] {
        assert_eq!(fresh(text).0.retained_bytes(), 0, "{text}");
    }
}

#[test]
fn an_obs_retains_its_latest_observation_only() {
    let (mut state, dag) = fresh(OBS);
    state
        .apply(&entry(id(1), &[], 1, author(1), b"abcde"), &dag)
        .expect("obs");
    assert_eq!(state.retained_bytes(), 8 + 32 + 32 + 5);
    state
        .apply(&entry(id(2), &[], 2, author(1), b"abc"), &dag)
        .expect("obs");
    assert_eq!(state.retained_bytes(), 8 + 32 + 32 + 3);
}

#[test]
fn a_register_retains_the_heads_not_their_ancestors() {
    let (mut state, mut dag) = fresh(STATE);
    apply(&mut state, &mut dag, 1, &[], &set(b"abcd"));
    assert_eq!(state.retained_bytes(), 32 + 8 + 32 + 4);
    apply(&mut state, &mut dag, 2, &[1], &set(b"ab"));
    assert_eq!(state.retained_bytes(), 32 + 8 + 32 + 2);
    apply(&mut state, &mut dag, 3, &[1], &set(b"c"));
    assert_eq!(
        state.retained_bytes(),
        (32 + 8 + 32 + 2) + (32 + 8 + 32 + 1)
    );
}

#[test]
fn a_set_retains_elements_adds_and_removes_traces() {
    let (mut state, mut dag) = fresh(SET);
    apply(&mut state, &mut dag, 1, &[], &Mutation::Add(b"xy".to_vec()));
    assert_eq!(state.retained_bytes(), 2 + 32 + 8);
    apply(&mut state, &mut dag, 2, &[], &Mutation::Add(b"z".to_vec()));
    assert_eq!(state.retained_bytes(), (2 + 32 + 8) + (1 + 32 + 8));
    apply(
        &mut state,
        &mut dag,
        3,
        &[1],
        &Mutation::Remove(b"xy".to_vec()),
    );
    assert_eq!(state.retained_bytes(), (2 + 32 + 8) + (1 + 32 + 8));
    apply(
        &mut state,
        &mut dag,
        4,
        &[3],
        &Mutation::Remove(b"xy".to_vec()),
    );
    assert_eq!(state.retained_bytes(), (2 + 32 + 8) + (1 + 32 + 8));
}

#[test]
fn a_map_retains_keys_and_written_values() {
    let (mut state, mut dag) = fresh(MAP);
    let put = |key: &[u8], value: &[u8]| Mutation::Put {
        key: key.to_vec(),
        value: value.to_vec(),
    };
    apply(&mut state, &mut dag, 1, &[], &put(b"key", b"v1"));
    assert_eq!(state.retained_bytes(), 3 + 32 + 8 + 32 + 2);
    apply(&mut state, &mut dag, 2, &[1], &put(b"key", b"v"));
    assert_eq!(state.retained_bytes(), 3 + 32 + 8 + 32 + 1);
    apply(
        &mut state,
        &mut dag,
        3,
        &[2],
        &Mutation::RemoveKey {
            key: b"key".to_vec(),
        },
    );
    assert_eq!(state.retained_bytes(), 3 + 32 + 8);
}

#[test]
fn a_mapset_retains_keys_elements_and_ids() {
    let (mut state, mut dag) = fresh(MAPSET);
    let add_to = |key: &[u8], element: &[u8]| Mutation::AddTo {
        key: key.to_vec(),
        element: element.to_vec(),
    };
    apply(&mut state, &mut dag, 1, &[], &add_to(b"k", b"e"));
    assert_eq!(state.retained_bytes(), 1 + 1 + 32 + 8 + 32);
    apply(&mut state, &mut dag, 2, &[1], &add_to(b"k", b"fg"));
    assert_eq!(
        state.retained_bytes(),
        (1 + 1 + 32 + 8 + 32) + (1 + 2 + 32 + 8 + 32)
    );
}
