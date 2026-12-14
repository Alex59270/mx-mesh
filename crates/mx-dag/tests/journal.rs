use std::collections::{BTreeSet, HashMap};

use mx_core::{
    Attestation, EntityName, Hlc, OpId, Operation, ParentPrefix, Priority, PublicKey, Signature,
    VerifiedOp, MAX_PARENTS,
};
use mx_dag::{entity_ops, fold_heads, insert, insert_detecting, parents_by_prefix, DagError};
use mx_ports::{Inserted, Store};
use mx_store_mem::MemStore;
use proptest::prelude::*;

const ENTITY: &str = "/t1/c1/state/track/a";
const OTHER: &str = "/t1/c1/state/track/b";

fn entity(text: &str) -> EntityName {
    text.parse().expect("nom valide")
}

fn id_of(index: usize) -> OpId {
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(&u64::try_from(index + 1).expect("petit").to_be_bytes());
    OpId(bytes)
}

fn state_op(index: usize, entity_name: &str, parents: Vec<OpId>) -> VerifiedOp {
    authored_op(index, entity_name, parents, 1)
}

fn authored_op(index: usize, entity_name: &str, parents: Vec<OpId>, author: u8) -> VerifiedOp {
    let op = Operation::new(
        entity(entity_name),
        parents,
        Hlc::from_raw(u64::try_from(index).expect("petit")),
        PublicKey([author; 32]),
        Priority::Routine,
        vec![],
    )
    .expect("au plus 3 parents");
    VerifiedOp::assume_verified(id_of(index), op, Attestation::Unit(Signature([0; 64])))
}

fn dag_ops() -> impl Strategy<Value = Vec<VerifiedOp>> {
    proptest::collection::vec(proptest::collection::vec(any::<usize>(), 0..4), 1..12).prop_map(
        |choices| {
            choices
                .into_iter()
                .enumerate()
                .map(|(index, picks)| {
                    let parents: Vec<OpId> = if index == 0 {
                        Vec::new()
                    } else {
                        picks.iter().map(|pick| id_of(pick % index)).collect()
                    };
                    state_op(index, ENTITY, parents)
                })
                .collect()
        },
    )
}

fn shuffled(ops: &[VerifiedOp], seed: u64) -> Vec<VerifiedOp> {
    let mut keyed: Vec<(u64, VerifiedOp)> = ops
        .iter()
        .enumerate()
        .map(|(i, op)| {
            let mixed =
                (seed ^ u64::try_from(i).expect("petit")).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            (mixed.rotate_left(17), op.clone())
        })
        .collect();
    keyed.sort_by_key(|(key, _)| *key);
    keyed.into_iter().map(|(_, op)| op).collect()
}

proptest! {
    #[test]
    fn a_head_is_cited_by_no_stored_operation_and_every_inserted_operation_has_its_parents(
        ops in dag_ops(),
        seed in any::<u64>(),
    ) {
        let mut store = MemStore::new();
        for op in shuffled(&ops, seed) {
            let parents = op.op().parents().to_vec();
            match insert(&mut store, op) {
                Ok(_) => {
                    for parent in parents {
                        prop_assert!(store.get(&parent).expect("lecture").is_some());
                    }
                }
                Err(DagError::MissingParents(missing)) => {
                    prop_assert!(!missing.is_empty());
                    for parent in missing {
                        prop_assert!(store.get(&parent).expect("lecture").is_none());
                    }
                }
                Err(other) => prop_assert!(false, "erreur inattendue : {other:?}"),
            }
        }
        let cited: BTreeSet<OpId> = store
            .sync_keys(None, usize::MAX)
            .expect("lecture")
            .iter()
            .filter_map(|key| store.get(&key.id).expect("lecture"))
            .flat_map(|op| op.op().parents().to_vec())
            .collect();
        for head in store.heads(&entity(ENTITY)).expect("têtes") {
            prop_assert!(!cited.contains(&head));
        }
    }

    #[test]
    fn inserting_the_same_operation_twice_changes_nothing_the_second_time(
        ops in dag_ops(),
    ) {
        let mut store = MemStore::new();
        for op in &ops {
            let _ = insert(&mut store, op.clone());
        }
        let keys = store.sync_keys(None, usize::MAX).expect("lecture");
        let heads = store.heads(&entity(ENTITY)).expect("têtes");
        for op in &ops {
            let present = store.get(&op.id()).expect("lecture").is_some();
            if present {
                prop_assert_eq!(insert(&mut store, op.clone()), Ok(Inserted::AlreadyPresent));
            }
        }
        prop_assert_eq!(store.sync_keys(None, usize::MAX).expect("lecture"), keys);
        prop_assert_eq!(store.heads(&entity(ENTITY)).expect("têtes"), heads);
    }

    #[test]
    fn the_causal_order_inserts_everything_and_leaves_the_leaves_as_heads(ops in dag_ops()) {
        let mut store = MemStore::new();
        for op in &ops {
            prop_assert_eq!(insert(&mut store, op.clone()), Ok(Inserted::New));
        }
        let cited: BTreeSet<OpId> = ops
            .iter()
            .flat_map(|op| op.op().parents().to_vec())
            .collect();
        let expected: Vec<OpId> = ops
            .iter()
            .map(VerifiedOp::id)
            .filter(|id| !cited.contains(id))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        prop_assert_eq!(store.heads(&entity(ENTITY)).expect("têtes"), expected);
    }

    #[test]
    fn folding_n_heads_calls_the_merge_ceil_of_n_minus_three_over_two_times_with_at_most_three_inputs(
        n in 0usize..40,
    ) {
        let heads: Vec<OpId> = (0..n).map(id_of).collect();
        let mut next = n;
        let mut groups: Vec<Vec<OpId>> = Vec::new();
        let parents = fold_heads(heads.clone(), |group| {
            groups.push(group.to_vec());
            let merged = id_of(next);
            next += 1;
            Ok::<_, ()>(merged)
        })
        .expect("la fusion réussit");
        prop_assert!(parents.len() <= MAX_PARENTS);
        prop_assert_eq!(groups.len(), n.saturating_sub(MAX_PARENTS).div_ceil(2));
        prop_assert!(groups.iter().all(|group| group.len() == MAX_PARENTS));
        let mut seen: HashMap<OpId, usize> = HashMap::new();
        for id in groups.iter().flatten().chain(parents.iter()) {
            *seen.entry(*id).or_default() += 1;
        }
        for head in &heads {
            prop_assert_eq!(seen.get(head), Some(&1));
        }
        if let Some(last) = groups.len().checked_sub(1) {
            prop_assert!(parents.contains(&id_of(n + last)));
        }
    }
}

#[test]
fn an_operation_citing_a_parent_of_another_entity_is_refused_and_not_stored() {
    let mut store = MemStore::new();
    insert(&mut store, state_op(0, OTHER, Vec::new())).expect("racine");
    let child = state_op(1, ENTITY, vec![id_of(0)]);
    assert_eq!(
        insert(&mut store, child),
        Err(DagError::ForeignParent {
            parent: id_of(0),
            entity: entity(ENTITY),
        })
    );
    assert!(store.get(&id_of(1)).expect("lecture").is_none());
}

#[test]
fn an_operation_with_two_absent_parents_lists_them_in_order() {
    let mut store = MemStore::new();
    let child = state_op(5, ENTITY, vec![id_of(3), id_of(2)]);
    assert_eq!(
        insert(&mut store, child),
        Err(DagError::MissingParents(vec![id_of(2), id_of(3)]))
    );
}

#[test]
fn ops_are_found_by_the_prefix_of_their_id_across_the_whole_journal() {
    let mut store = MemStore::new();
    for index in 0..600 {
        insert(&mut store, state_op(index, ENTITY, Vec::new())).expect("insertion");
    }
    for index in [0, 255, 256, 257, 599] {
        assert_eq!(
            parents_by_prefix(&store, id_of(index).prefix()),
            Ok(vec![id_of(index)]),
            "opération {index}"
        );
    }
}

#[test]
fn an_unknown_prefix_has_no_candidate() {
    let mut store = MemStore::new();
    insert(&mut store, state_op(0, ENTITY, Vec::new())).expect("insertion");
    assert_eq!(
        parents_by_prefix(&store, ParentPrefix([0xee; 16])),
        Ok(Vec::new())
    );
}

#[test]
fn every_op_sharing_a_prefix_is_a_candidate_and_the_others_are_not() {
    let mut store = MemStore::new();
    let sibling = |tail: u8| {
        let mut bytes = id_of(7).0;
        bytes[31] = tail;
        OpId(bytes)
    };
    for (index, id) in [sibling(1), sibling(2), id_of(8)].into_iter().enumerate() {
        let op = state_op(index, ENTITY, Vec::new());
        let relabeled =
            VerifiedOp::assume_verified(id, op.op().clone(), Attestation::Unit(Signature([0; 64])));
        insert(&mut store, relabeled).expect("insertion");
    }
    assert_eq!(
        parents_by_prefix(&store, id_of(7).prefix()),
        Ok(vec![sibling(1), sibling(2)])
    );
}

#[test]
fn the_ops_of_an_entity_are_found_across_scan_pages_and_the_others_are_left_out() {
    let mut store = MemStore::new();
    for index in 0..300 {
        let name = if index % 3 == 0 { OTHER } else { ENTITY };
        insert(&mut store, state_op(index, name, Vec::new())).expect("insertion");
    }
    let found = entity_ops(&store, &entity(OTHER)).expect("lecture");
    let expected: Vec<OpId> = (0..300).filter(|i| i % 3 == 0).map(id_of).collect();
    assert_eq!(found, expected);
    assert_eq!(
        entity_ops(&store, &entity("/t1/c1/state/track/zz")),
        Ok(Vec::new())
    );
}

fn equivocation_of(store: &mut MemStore, op: VerifiedOp) -> bool {
    insert_detecting(store, op).expect("insertion").equivocation
}

#[test]
fn a_second_concurrent_head_of_the_same_author_is_an_equivocation() {
    let mut store = MemStore::new();
    assert!(!equivocation_of(
        &mut store,
        authored_op(0, ENTITY, vec![], 1)
    ));
    assert!(equivocation_of(
        &mut store,
        authored_op(1, ENTITY, vec![], 1)
    ));
}

#[test]
fn a_concurrent_head_of_another_author_is_not_an_equivocation() {
    let mut store = MemStore::new();
    equivocation_of(&mut store, authored_op(0, ENTITY, vec![], 1));
    assert!(!equivocation_of(
        &mut store,
        authored_op(1, ENTITY, vec![], 2)
    ));
}

#[test]
fn citing_the_previous_head_is_not_an_equivocation() {
    let mut store = MemStore::new();
    equivocation_of(&mut store, authored_op(0, ENTITY, vec![], 1));
    assert!(!equivocation_of(
        &mut store,
        authored_op(1, ENTITY, vec![id_of(0)], 1)
    ));
}

#[test]
fn merging_every_own_head_is_not_an_equivocation() {
    let mut store = MemStore::new();
    equivocation_of(&mut store, authored_op(0, ENTITY, vec![], 1));
    equivocation_of(&mut store, authored_op(1, ENTITY, vec![], 1));
    assert!(!equivocation_of(
        &mut store,
        authored_op(2, ENTITY, vec![id_of(0), id_of(1)], 1)
    ));
}

#[test]
fn heads_of_another_entity_are_not_an_equivocation() {
    let mut store = MemStore::new();
    equivocation_of(&mut store, authored_op(0, ENTITY, vec![], 1));
    assert!(!equivocation_of(
        &mut store,
        authored_op(1, OTHER, vec![], 1)
    ));
}

#[test]
fn an_op_already_present_is_not_reported_again() {
    let mut store = MemStore::new();
    equivocation_of(&mut store, authored_op(0, ENTITY, vec![], 1));
    equivocation_of(&mut store, authored_op(1, ENTITY, vec![], 1));
    let again = insert_detecting(&mut store, authored_op(0, ENTITY, vec![], 1)).expect("insertion");
    assert_eq!(again.inserted, Inserted::AlreadyPresent);
    assert!(!again.equivocation);
}

#[test]
fn a_missing_parent_inserts_nothing_and_reports_no_equivocation() {
    let mut store = MemStore::new();
    let error = insert_detecting(&mut store, authored_op(1, ENTITY, vec![id_of(0)], 1))
        .expect_err("parent absent");
    assert_eq!(error, DagError::MissingParents(vec![id_of(0)]));
}
