mod common;

use std::collections::BTreeSet;

use mx_core::{OpId, Priority, Value};
use mx_ports::{ReconcileStep, Reconciler};
use mx_sync::{message_priority, NaiveHeads, RangeReconciler};

use common::*;

fn flash(seed: u64) -> Spec {
    spec(seed, Priority::Flash)
}

fn routine(seed: u64) -> Spec {
    spec(seed, Priority::Routine)
}

fn immediate(seed: u64) -> Spec {
    spec(seed, Priority::Immediate)
}

fn cases() -> Vec<(Vec<Spec>, Vec<Spec>)> {
    let big: Vec<Spec> = (0..400).map(routine).collect();
    let (last, rest) = big.split_last().expect("non vide");
    vec![
        (big.clone(), big.clone()),
        (big.clone(), rest.to_vec()),
        (vec![*last], big.clone()),
        (
            (0..120).map(routine).collect(),
            (1_000..1_150).map(immediate).collect(),
        ),
        ((0..90).map(flash).collect(), vec![]),
        (vec![], (0..90).map(flash).collect()),
        (vec![], vec![]),
        (
            (0..40)
                .map(flash)
                .chain((100..160).map(routine))
                .chain((200..230).map(immediate))
                .collect(),
            (20..30).map(flash).chain((300..320).map(routine)).collect(),
        ),
    ]
}

fn union(a: &[Spec], b: &[Spec]) -> BTreeSet<OpId> {
    ids_of(a).union(&ids_of(b)).copied().collect()
}

#[test]
fn naive_heads_converge_on_the_cases_of_the_range_reconciler() {
    for budget in [160, 200, 1_200] {
        for (specs_a, specs_b) in cases() {
            let (store_a, store_b) = (store_of(&specs_a), store_of(&specs_b));
            let outcome = run(
                &mut NaiveHeads::default(),
                &store_a,
                &mut NaiveHeads::default(),
                &store_b,
                budget,
            );
            let (a, b) = apply(&outcome, &specs_a, &specs_b);
            let expected = union(&specs_a, &specs_b);
            assert_eq!(a, expected, "A, budget {budget}");
            assert_eq!(b, expected, "B, budget {budget}");
            let range = run(
                &mut RangeReconciler::default(),
                &store_a,
                &mut RangeReconciler::default(),
                &store_b,
                budget,
            );
            assert_eq!(outcome.a_only(), range.a_only(), "budget {budget}");
            assert_eq!(outcome.b_only(), range.b_only(), "budget {budget}");
        }
    }
}

#[test]
fn naive_heads_deliver_flash_before_the_others_and_skip_the_reserved_cell() {
    let reserved = Spec {
        reserved: true,
        ..flash(9_999)
    };
    let a: Vec<Spec> = (0..40)
        .map(flash)
        .chain((100..160).map(routine))
        .chain([reserved])
        .collect();
    let (store_a, store_b) = (store_of(&a), store_of(&[]));
    let outcome = run(
        &mut NaiveHeads::default(),
        &store_a,
        &mut NaiveHeads::default(),
        &store_b,
        200,
    );
    assert!(outcome
        .events
        .iter()
        .all(|(_, _, id)| *id != OpId(reserved.id)));
    let last_flash = outcome
        .events
        .iter()
        .rposition(|(_, _, id)| {
            a.iter()
                .any(|s| s.priority == Priority::Flash && OpId(s.id) == *id)
        })
        .expect("Flash");
    let first_other = outcome
        .events
        .iter()
        .position(|(_, _, id)| {
            a.iter()
                .any(|s| s.priority == Priority::Routine && OpId(s.id) == *id)
        })
        .expect("Routine");
    assert!(last_flash < first_other);
}

#[test]
fn naive_heads_speak_the_same_frame_within_the_same_budget_and_pay_for_it() {
    let a: Vec<Spec> = (0..300).map(routine).collect();
    let (store_a, store_b) = (store_of(&a), store_of(&a));
    let mut naive = NaiveHeads::default();
    let first = naive.initiate(&store_a, &NODE_B, 200).expect("ouverture");
    assert_eq!(message_priority(&first), Ok(Priority::Flash));
    assert!(first.bytes.len() <= 200);
    let naive_run = run(
        &mut NaiveHeads::default(),
        &store_a,
        &mut NaiveHeads::default(),
        &store_b,
        200,
    );
    let range_run = run(
        &mut RangeReconciler::default(),
        &store_a,
        &mut RangeReconciler::default(),
        &store_b,
        200,
    );
    assert!(naive_run.bytes > 10 * range_run.bytes);
    assert!(naive_run.messages > 10 * range_run.messages);
}

#[test]
fn naive_heads_open_sessions_are_bounded_and_unknown_replies_ignored() {
    let store = store_of(&(0..10).map(routine).collect::<Vec<_>>());
    let mut initiator = NaiveHeads::new(2);
    let mut responder = NaiveHeads::default();
    let first = initiator.initiate(&store, &NODE_B, 200).expect("1");
    initiator.initiate(&store, &NODE_B, 200).expect("2");
    initiator.initiate(&store, &NODE_B, 200).expect("3");
    assert_eq!(initiator.open_sessions(), 2);
    let reply = responder
        .handle(&store, &NODE_A, &first, 200)
        .expect("réponse")
        .reply
        .expect("réponse");
    assert_eq!(
        initiator.handle(&store, &NODE_B, &reply, 200),
        Ok(ReconcileStep::default())
    );
}

#[test]
fn naive_heads_drop_the_sessions_of_a_closed_peer_only() {
    let store = store_of(&(0..10).map(routine).collect::<Vec<_>>());
    let mut initiator = NaiveHeads::default();
    let mut responder = NaiveHeads::default();
    let to_b = initiator.initiate(&store, &NODE_B, 200).expect("B");
    initiator.initiate(&store, &NODE_A, 200).expect("A");
    initiator.close_sessions(&NODE_B);
    assert_eq!(initiator.open_sessions(), 1);
    let reply = responder
        .handle(&store, &NODE_A, &to_b, 200)
        .expect("réponse")
        .reply
        .expect("réponse");
    assert_eq!(
        initiator.handle(&store, &NODE_B, &reply, 200),
        Ok(ReconcileStep::default())
    );
}

fn listed(message: &mx_ports::SyncMessage) -> usize {
    let Ok(Value::Array(parts)) = Value::decode(&message.bytes[1..]) else {
        panic!("message illisible");
    };
    let Some(Value::Array(entries)) = parts.get(2) else {
        panic!("plages absentes");
    };
    let Some(Value::Array(last)) = entries.last() else {
        panic!("entrée absente");
    };
    let Some(Value::Array(ids)) = last.get(1) else {
        panic!("liste absente");
    };
    ids.len()
}

#[test]
fn a_chunk_holds_as_many_identifiers_as_the_budget_allows() {
    let specs: Vec<Spec> = (0..300).map(flash).collect();
    let store = store_of(&specs);
    for (budget, held) in [(160, 1), (200, 2), (1_200, 32)] {
        let first = NaiveHeads::default()
            .initiate(&store, &NODE_B, budget)
            .expect("ouverture");
        assert_eq!(listed(&first), held, "budget {budget}");
        assert!(first.bytes.len() <= budget);
    }
    let [first, second] = [160, 200].map(|budget| {
        NaiveHeads::default()
            .initiate(&store, &NODE_B, budget)
            .expect("ouverture")
            .bytes
            .len()
    });
    assert!(first < second);
}

#[test]
fn naive_heads_open_the_second_pass_after_the_first_and_close_the_session() {
    let specs: Vec<Spec> = (0..3).map(flash).chain((10..13).map(routine)).collect();
    let store = store_of(&specs);
    let mut initiator = NaiveHeads::default();
    initiator
        .initiate(&store, &NODE_B, 1_200)
        .expect("ouverture");
    let ack = |flags: u8| mx_ports::SyncMessage {
        bytes: vec![0x06, 0x83, 0x00, flags, 0x80],
    };
    let next = initiator
        .handle(&store, &NODE_B, &ack(0x02), 1_200)
        .expect("lecture");
    let opening = next.reply.expect("passe suivante");
    assert_eq!(message_priority(&opening), Ok(Priority::Immediate));
    assert_eq!(initiator.open_sessions(), 1);
    let wrong_pass = initiator
        .handle(&store, &NODE_B, &ack(0x02), 1_200)
        .expect("lecture");
    assert_eq!(wrong_pass, ReconcileStep::default());
    let done = initiator
        .handle(&store, &NODE_B, &ack(0x03), 1_200)
        .expect("lecture");
    assert_eq!(done, ReconcileStep::default());
    assert_eq!(initiator.open_sessions(), 0);
}
