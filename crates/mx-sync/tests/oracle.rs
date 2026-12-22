mod common;

use std::collections::BTreeSet;

use mx_core::{OpId, Priority};
use negentropy::{Id, Negentropy, NegentropyStorageVector};
use proptest::prelude::*;

use common::*;
use mx_sync::RangeReconciler;

const PRIORITIES: [Priority; 3] = [Priority::Flash, Priority::Immediate, Priority::Routine];

#[derive(Debug, Clone, Copy)]
enum Shape {
    Equal,
    Different { per_mille: usize },
    Disjoint,
    EmptyA,
    EmptyB,
    BothEmpty,
}

fn shape() -> impl Strategy<Value = Shape> {
    prop_oneof![
        Just(Shape::Equal),
        Just(Shape::Different { per_mille: 1 }),
        Just(Shape::Different { per_mille: 10 }),
        Just(Shape::Different { per_mille: 100 }),
        Just(Shape::Disjoint),
        Just(Shape::EmptyA),
        Just(Shape::EmptyB),
        Just(Shape::BothEmpty),
    ]
}

fn specs(seeds: impl Iterator<Item = u64>) -> Vec<Spec> {
    seeds
        .map(|seed| {
            let priority = PRIORITIES
                .get(usize::try_from(seed % 3).expect("petit"))
                .copied()
                .expect("trois priorités");
            spec(seed, priority)
        })
        .collect()
}

/// Deux ensembles de `size` opérations environ, qui diffèrent comme `shape` le dit.
fn sets(size: usize, shape: Shape, split: usize) -> (Vec<Spec>, Vec<Spec>) {
    let size_u64 = u64::try_from(size).expect("petit");
    let common = |count: u64| specs(0..count);
    match shape {
        Shape::Equal => (common(size_u64), common(size_u64)),
        Shape::Different { per_mille } => {
            let differing = (size * per_mille).div_ceil(1_000).max(1);
            let only_a = split % (differing + 1);
            let only_b = differing - only_a;
            let (only_a, only_b) = (
                u64::try_from(only_a).expect("petit"),
                u64::try_from(only_b).expect("petit"),
            );
            let mut a = common(size_u64);
            a.extend(specs(1_000_000..1_000_000 + only_a));
            let mut b = common(size_u64);
            b.extend(specs(2_000_000..2_000_000 + only_b));
            (a, b)
        }
        Shape::Disjoint => (specs(0..size_u64), specs(3_000_000..3_000_000 + size_u64)),
        Shape::EmptyA => (vec![], specs(0..size_u64)),
        Shape::EmptyB => (specs(0..size_u64), vec![]),
        Shape::BothEmpty => (vec![], vec![]),
    }
}

fn storage(specs: &[Spec]) -> NegentropyStorageVector {
    let mut storage = NegentropyStorageVector::new();
    for spec in specs {
        storage
            .insert(spec.hlc, Id::from_byte_array(spec.id))
            .expect("insertion");
    }
    storage.seal().expect("tri");
    storage
}

/// Ce que `negentropy` trouve : (ce que A a et B n'a pas, ce que B a et A n'a pas).
fn oracle(a: &[Spec], b: &[Spec]) -> (BTreeSet<OpId>, BTreeSet<OpId>) {
    let (storage_a, storage_b) = (storage(a), storage(b));
    let mut initiator = Negentropy::borrowed(&storage_a, 0).expect("initiateur");
    let mut responder = Negentropy::borrowed(&storage_b, 0).expect("répondeur");
    let (mut have, mut need) = (Vec::new(), Vec::new());
    let mut message = initiator.initiate().expect("ouverture");
    loop {
        let reply = responder.reconcile(&message).expect("réponse");
        match initiator
            .reconcile_with_ids(&reply, &mut have, &mut need)
            .expect("lecture")
        {
            Some(next) => message = next,
            None => break,
        }
    }
    let ids = |ids: Vec<Id>| ids.into_iter().map(|id| OpId(*id)).collect();
    (ids(have), ids(need))
}

fn application(specs: &[Spec]) -> Vec<Spec> {
    specs
        .iter()
        .filter(|spec| !spec.reserved)
        .copied()
        .collect()
}

fn sized_shape() -> impl Strategy<Value = (usize, Shape)> {
    shape().prop_flat_map(|shape| {
        let largest = if matches!(shape, Shape::Disjoint) {
            300
        } else {
            1_500
        };
        (0_usize..largest, Just(shape))
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn the_differences_found_are_exactly_those_of_the_negentropy_oracle(
        (size, shape) in sized_shape(),
        split in any::<usize>(),
        small_budget in any::<bool>(),
    ) {
        let (a, b) = sets(size, shape, split);
        let (oracle_a_only, oracle_b_only) = oracle(&application(&a), &application(&b));
        let budget = if small_budget { 200 } else { 1_200 };
        let (store_a, store_b) = (store_of(&a), store_of(&b));
        let outcome = run(
            &mut RangeReconciler::default(),
            &store_a,
            &mut RangeReconciler::default(),
            &store_b,
            budget,
        );
        prop_assert_eq!(outcome.a_only(), oracle_a_only);
        prop_assert_eq!(outcome.b_only(), oracle_b_only);
        prop_assert!(outcome.largest <= budget);
    }
}

#[test]
fn the_oracle_itself_finds_the_planted_differences() {
    let (a, b) = sets(200, Shape::Different { per_mille: 100 }, 7);
    let (a_only, b_only) = oracle(&a, &b);
    assert_eq!(a_only.len(), 7);
    assert_eq!(b_only.len(), 13);
}

#[test]
fn the_parity_holds_on_the_four_difference_rates_of_the_grid_at_both_budgets() {
    for per_mille in [0_usize, 1, 10, 100] {
        let shape = if per_mille == 0 {
            Shape::Equal
        } else {
            Shape::Different { per_mille }
        };
        let (a, b) = sets(1_500, shape, 3);
        let (oracle_a_only, oracle_b_only) = oracle(&a, &b);
        for budget in [200, 1_200] {
            let (store_a, store_b) = (store_of(&a), store_of(&b));
            let outcome = run(
                &mut RangeReconciler::default(),
                &store_a,
                &mut RangeReconciler::default(),
                &store_b,
                budget,
            );
            assert_eq!(outcome.a_only(), oracle_a_only, "{per_mille} ‰, {budget} o");
            assert_eq!(outcome.b_only(), oracle_b_only, "{per_mille} ‰, {budget} o");
        }
    }
}
