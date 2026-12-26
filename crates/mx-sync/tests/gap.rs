mod common;

use std::collections::BTreeSet;

use mx_core::{OpId, Priority};
use mx_ports::{ReconcileStep, Reconciler};
use mx_sync::{RangeConfig, RangeReconciler, WorkLimits};
use proptest::prelude::*;

use common::*;

/// Plus de messages que cela, et la réconciliation est tenue pour sans fin. Les bornes de ce
/// fichier (messages, `to_send`) valent pour le domaine testé : écarts de moins de 1 500 opérations
/// par côté, budgets de 160 à 1 200 o, plafonds de travail de 256 à 1 100, blocs contigus ou journaux
/// épars de moins de 600 opérations (sans borne de messages pour ces derniers).
const MESSAGE_LIMIT: usize = 6_000;

struct Outcome {
    messages: usize,
    largest_send: usize,
    sent_by_a: BTreeSet<OpId>,
    sent_by_b: BTreeSet<OpId>,
    requested_by_a: BTreeSet<OpId>,
    requested_by_b: BTreeSet<OpId>,
}

impl Outcome {
    fn a_only(&self) -> BTreeSet<OpId> {
        &self.sent_by_a | &self.requested_by_b
    }

    fn b_only(&self) -> BTreeSet<OpId> {
        &self.sent_by_b | &self.requested_by_a
    }
}

fn at(seed: u64, hlc: u64) -> Spec {
    Spec {
        hlc,
        id: id_of(seed),
        priority: Priority::Routine,
        reserved: false,
    }
}

/// Joue la réconciliation jusqu'à la fin de A, au plus `MESSAGE_LIMIT` messages ; `None` si elle
/// ne se termine pas.
fn drive(a: &[Spec], b: &[Spec], budget: usize, work: usize) -> Option<Outcome> {
    let (store_a, store_b) = (store_of(a), store_of(b));
    let config = RangeConfig::new().with_work(WorkLimits::new(work));
    let (mut left, mut right) = (RangeReconciler::new(config), RangeReconciler::new(config));
    let mut outcome = Outcome {
        messages: 0,
        largest_send: 0,
        sent_by_a: BTreeSet::new(),
        sent_by_b: BTreeSet::new(),
        requested_by_a: BTreeSet::new(),
        requested_by_b: BTreeSet::new(),
    };
    let mut message = left.initiate(&store_a, &NODE_B, budget).expect("ouverture");
    while outcome.messages < MESSAGE_LIMIT {
        outcome.messages += 2;
        assert!(message.bytes.len() <= budget.max(mx_sync::MIN_BUDGET_BYTES));
        let step = right
            .handle(&store_b, &NODE_A, &message, budget)
            .expect("le répondeur lit");
        outcome.largest_send = outcome.largest_send.max(step.to_send.len());
        outcome.sent_by_b.extend(step.to_send.iter().copied());
        outcome
            .requested_by_b
            .extend(step.to_request.iter().copied());
        let reply = step.reply.expect("le répondeur répond toujours");
        assert!(reply.bytes.len() <= budget.max(mx_sync::MIN_BUDGET_BYTES));
        let step: ReconcileStep = left
            .handle(&store_a, &NODE_B, &reply, budget)
            .expect("l'initiateur lit");
        outcome.largest_send = outcome.largest_send.max(step.to_send.len());
        outcome.sent_by_a.extend(step.to_send.iter().copied());
        outcome
            .requested_by_a
            .extend(step.to_request.iter().copied());
        match step.reply {
            Some(next) => message = next,
            None => return Some(outcome),
        }
    }
    None
}

fn op_set(specs: &[Spec]) -> BTreeSet<OpId> {
    ids_of(specs)
}

/// A détient `shared + only_a` opérations, B `shared + only_b` ; les opérations propres à chacun
/// sont contiguës dans le temps, après les communes.
fn blocks(shared: u64, only_a: u64, only_b: u64) -> (Vec<Spec>, Vec<Spec>) {
    let common: Vec<Spec> = (0..shared).map(|i| at(i, 1_000_000 + i * 100)).collect();
    let start = 1_000_000 + shared * 100;
    let mut a = common.clone();
    a.extend((0..only_a).map(|i| at(1_000_000 + i, start + i * 100)));
    let mut b = common;
    b.extend((0..only_b).map(|i| at(2_000_000 + i, start + (only_a + i) * 100)));
    (a, b)
}

fn assert_exact(a: &[Spec], b: &[Spec], outcome: &Outcome) {
    let (set_a, set_b) = (op_set(a), op_set(b));
    assert_eq!(
        outcome.a_only(),
        set_a.difference(&set_b).copied().collect::<BTreeSet<_>>()
    );
    assert_eq!(
        outcome.b_only(),
        set_b.difference(&set_a).copied().collect::<BTreeSet<_>>()
    );
}

#[test]
fn a_gap_on_one_side_ends_whatever_its_size_and_the_budget() {
    for budget in [200, 1_200] {
        for size in [1_000, 1_024, 1_025, 2_000, 5_000] {
            for (only_a, only_b) in [(size, 0), (0, size)] {
                let (a, b) = blocks(0, only_a, only_b);
                let outcome = drive(&a, &b, budget, 1_024)
                    .unwrap_or_else(|| panic!("sans fin : {size} opérations, budget {budget}"));
                assert_exact(&a, &b, &outcome);
            }
        }
    }
}

#[test]
fn a_gap_on_one_side_ends_behind_a_large_common_journal() {
    for budget in [200, 1_200] {
        let (a, b) = blocks(5_000, 1_500, 0);
        let outcome = drive(&a, &b, budget, 1_024).expect("sans fin");
        assert_exact(&a, &b, &outcome);
    }
}

#[test]
fn a_non_empty_list_over_a_range_too_large_for_the_work_still_ends() {
    let (a, b) = blocks(0, 3_000, 3);
    let outcome = drive(&a, &b, 1_200, 256).expect("sans fin");
    assert_exact(&a, &b, &outcome);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn a_reconciliation_ends_in_few_messages_and_finds_the_exact_difference(
        budget in 160_usize..1_201,
        work in 256_usize..1_100,
        shared in 0_u64..300,
        only_a in 0_u64..1_500,
        only_b in 0_u64..1_500,
        one_side in 0_u8..3,
    ) {
        let (only_a, only_b) = match one_side {
            0 => (only_a, 0),
            1 => (0, only_b),
            _ => (only_a, only_b),
        };
        let (a, b) = blocks(shared, only_a, only_b);
        let outcome = drive(&a, &b, budget, work);
        prop_assert!(outcome.is_some(), "sans fin");
        let outcome = outcome.expect("vérifié");
        let (set_a, set_b) = (op_set(&a), op_set(&b));
        prop_assert_eq!(outcome.a_only(), set_a.difference(&set_b).copied().collect::<BTreeSet<_>>());
        prop_assert_eq!(outcome.b_only(), set_b.difference(&set_a).copied().collect::<BTreeSet<_>>());
        let differing = usize::try_from(only_a + only_b).expect("petit");
        let window = 2 * ((budget - 80) / 34).max(1);
        prop_assert!(outcome.largest_send <= work.min(2 * window));
        prop_assert!(
            outcome.messages <= 100 + 3 * differing / window.min(work),
            "{} messages pour {differing} opérations, travail {work}",
            outcome.messages
        );
    }

    #[test]
    fn scattered_journals_end_within_two_windows_per_message_although_nothing_is_delivered(
        budget in 160_usize..1_201,
        work in 256_usize..1_100,
        holders in proptest::collection::vec(0_u8..3, 0..600),
    ) {
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for (i, holder) in (0_u64..).zip(&holders) {
            let spec = at(i, 1_000_000 + i * 100);
            if *holder != 1 {
                a.push(spec);
            }
            if *holder != 0 {
                b.push(spec);
            }
        }
        let outcome = drive(&a, &b, budget, work);
        prop_assert!(outcome.is_some(), "sans fin");
        let outcome = outcome.expect("vérifié");
        let window = 2 * ((budget - 80) / 34).max(1);
        prop_assert!(outcome.largest_send <= 2 * window);
        let (set_a, set_b) = (op_set(&a), op_set(&b));
        prop_assert_eq!(outcome.a_only(), set_a.difference(&set_b).copied().collect::<BTreeSet<_>>());
        prop_assert_eq!(outcome.b_only(), set_b.difference(&set_a).copied().collect::<BTreeSet<_>>());
    }
}
