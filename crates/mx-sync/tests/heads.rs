mod common;

use std::collections::BTreeSet;

use mx_core::{OpId, Priority, Value};
use mx_ports::{ReconcileError, Reconciler, Store, SyncMessage};
use mx_sync::{message_priority, NaiveHeads, RangeReconciler};
use proptest::prelude::*;

use common::*;

fn heads_run(
    store_a: &dyn Store,
    store_b: &dyn Store,
    budget: usize,
) -> (Run, NaiveHeads, NaiveHeads) {
    let (mut a, mut b) = (NaiveHeads::default(), NaiveHeads::default());
    let outcome = run_no_repeat(&mut a, store_a, &mut b, store_b, budget);
    (outcome, a, b)
}

fn entries_of(bytes: &[u8]) -> Vec<Value> {
    let Ok(Value::Array(parts)) = Value::decode(&bytes[1..]) else {
        panic!("message illisible");
    };
    let Some(Value::Array(entries)) = parts.get(2) else {
        panic!("plages absentes");
    };
    entries.clone()
}

fn body_of(entry: &Value) -> &Value {
    let Value::Array(parts) = entry else {
        panic!("entrée illisible");
    };
    parts.get(1).expect("corps")
}

/// Les identifiants demandés par un message, s'il porte une demande de parents.
fn asked(bytes: &[u8]) -> Option<Vec<OpId>> {
    let entries = entries_of(bytes);
    let Value::Array(body) = body_of(entries.first()?) else {
        return None;
    };
    let [Value::Unsigned(1), Value::Array(ids)] = body.as_slice() else {
        return None;
    };
    Some(
        ids.iter()
            .map(|id| match id {
                Value::Bytes(bytes) => OpId(bytes.as_slice().try_into().expect("32 octets")),
                _ => panic!("identifiant illisible"),
            })
            .collect(),
    )
}

/// Le nombre de réponses d'un message, s'il porte une réponse de parents.
fn answers(bytes: &[u8]) -> Option<usize> {
    let entries = entries_of(bytes);
    let Value::Array(body) = body_of(entries.first()?) else {
        return None;
    };
    let [Value::Unsigned(2), Value::Array(items)] = body.as_slice() else {
        return None;
    };
    Some(items.len())
}

fn heads_listed(bytes: &[u8]) -> usize {
    let entries = entries_of(bytes);
    match body_of(entries.last().expect("entrée")) {
        Value::Array(ids) => ids.len(),
        _ => panic!("liste absente"),
    }
}

fn chain(entity: char, ids: std::ops::RangeInclusive<u8>) -> Vec<Node> {
    let mut nodes = Vec::new();
    let mut previous: Option<u8> = None;
    for id in ids {
        let parents: Vec<u8> = previous.into_iter().collect();
        nodes.push(state(entity, id, &parents));
        previous = Some(id);
    }
    nodes
}

#[test]
fn heads_converge_on_the_cases_of_the_range_reconciler() {
    for budget in [160, 200, 1_200] {
        for (specs_a, specs_b) in cases() {
            let (store_a, store_b) = (store_of(&specs_a), store_of(&specs_b));
            let (outcome, a, b) = heads_run(&store_a, &store_b, budget);
            let (got_a, got_b) = apply(&outcome, &specs_a, &specs_b);
            let expected = union(&specs_a, &specs_b);
            assert_eq!(got_a, expected, "A, budget {budget}");
            assert_eq!(got_b, expected, "B, budget {budget}");
            let range = run(
                &mut RangeReconciler::default(),
                &store_a,
                &mut RangeReconciler::default(),
                &store_b,
                budget,
            );
            assert_eq!(outcome.a_only(), range.a_only(), "budget {budget}");
            assert_eq!(outcome.b_only(), range.b_only(), "budget {budget}");
            assert!(outcome.ids('a', "send").is_empty() && outcome.ids('b', "send").is_empty());
            assert_eq!(a.open_sessions() + b.open_sessions(), 0, "budget {budget}");
        }
    }
}

#[test]
fn the_last_write_without_descendant_and_its_ancestors_are_fetched_exactly_once() {
    let long = chain('a', 1..=6);
    let short = chain('a', 1..=2);
    for budget in [160, 1_200] {
        let (full, partial) = (store_of_nodes(&long), store_of_nodes(&short));
        let (outcome, ..) = heads_run(&full, &partial, budget);
        assert_eq!(outcome.b_only(), BTreeSet::new(), "budget {budget}");
        assert_eq!(outcome.a_only(), set_of(&[3, 4, 5, 6]), "budget {budget}");
        let requests: Vec<OpId> = outcome
            .events
            .iter()
            .filter(|(_, kind, _)| *kind == "request")
            .map(|(_, _, id)| *id)
            .collect();
        assert_eq!(requests.len(), 4, "chaque opération une seule fois");
        let (outcome, ..) = heads_run(&partial, &full, budget);
        assert_eq!(outcome.b_only(), set_of(&[3, 4, 5, 6]), "budget {budget}");
        assert_eq!(outcome.a_only(), BTreeSet::new(), "budget {budget}");
    }
}

#[test]
fn forked_histories_each_fetch_their_own_branch() {
    let a = [chain('a', 1..=3), vec![]].concat();
    let b = [state('a', 1, &[]), state('a', 4, &[1]), state('a', 5, &[4])];
    for budget in [160, 1_200] {
        let (store_a, store_b) = (store_of_nodes(&a), store_of_nodes(&b));
        let (outcome, ..) = heads_run(&store_a, &store_b, budget);
        assert_eq!(outcome.a_only(), set_of(&[2, 3]), "budget {budget}");
        assert_eq!(outcome.b_only(), set_of(&[4, 5]), "budget {budget}");
        let range = run(
            &mut RangeReconciler::default(),
            &store_a,
            &mut RangeReconciler::default(),
            &store_b,
            budget,
        );
        assert_eq!(outcome.a_only(), range.a_only());
        assert_eq!(outcome.b_only(), range.b_only());
    }
}

#[test]
fn a_deep_missing_chain_is_completed_by_parent_requests_that_are_all_answered() {
    let long = chain('a', 1..=60);
    let short = chain('a', 1..=5);
    for budget in [160, 200, 1_200] {
        let (full, partial) = (store_of_nodes(&long), store_of_nodes(&short));
        let (outcome, ..) = heads_run(&full, &partial, budget);
        let missing: BTreeSet<OpId> = (6..=60).map(oid).collect();
        assert_eq!(outcome.a_only(), missing, "budget {budget}");
        let questions: Vec<usize> = outcome
            .log
            .iter()
            .enumerate()
            .filter(|(_, bytes)| asked(bytes).is_some())
            .map(|(at, _)| at)
            .collect();
        assert!(questions.len() >= 55, "budget {budget}");
        for at in questions {
            let reply = outcome.log.get(at + 1).expect("une réponse suit");
            assert!(answers(reply).is_some_and(|n| n >= 1), "budget {budget}");
        }
        assert!(outcome.messages < 700, "budget {budget}");
    }
}

#[test]
fn a_parent_missing_from_the_journal_of_the_driver_is_asked_once() {
    let torn = [state('a', 2, &[1])];
    let whole = [state('a', 1, &[]), state('a', 2, &[1])];
    for budget in [160, 1_200] {
        let (incomplete, complete) = (store_of_nodes(&torn), store_of_nodes(&whole));
        let (outcome, ..) = heads_run(&incomplete, &complete, budget);
        assert_eq!(outcome.b_only(), set_of(&[1]), "budget {budget}");
        assert_eq!(outcome.a_only(), BTreeSet::new(), "budget {budget}");
        let (outcome, ..) = heads_run(&complete, &incomplete, budget);
        assert_eq!(outcome.a_only(), set_of(&[1]), "budget {budget}");
        assert_eq!(outcome.b_only(), BTreeSet::new(), "budget {budget}");
        let requests = outcome
            .events
            .iter()
            .filter(|(_, kind, _)| *kind == "request")
            .count();
        assert_eq!(requests, 1, "budget {budget}");
    }
}

#[test]
fn an_ancestor_reached_by_two_paths_is_asked_once() {
    let nodes = [
        state('a', 1, &[]),
        state('a', 2, &[1]),
        state('a', 3, &[1]),
        state('a', 4, &[2, 3]),
    ];
    let (full, empty) = (store_of_nodes(&nodes), store_of_nodes(&[]));
    for budget in [160, 1_200] {
        let (outcome, ..) = heads_run(&full, &empty, budget);
        assert_eq!(outcome.a_only(), set_of(&[1, 2, 3, 4]));
        let asks_for_one = outcome
            .log
            .iter()
            .filter_map(|bytes| asked(bytes))
            .flatten()
            .filter(|id| *id == oid(1))
            .count();
        assert_eq!(asks_for_one, 1, "budget {budget}");
    }
}

#[test]
fn a_parent_that_neither_peer_holds_is_asked_once_per_turn_then_dropped() {
    let torn = [state('a', 1, &[]), state('a', 3, &[2])];
    let (full, empty) = (store_of_nodes(&torn), store_of_nodes(&[]));
    let (outcome, ..) = heads_run(&full, &empty, 1_200);
    assert_eq!(outcome.a_only(), set_of(&[1, 3]));
    let asks_for_two = outcome
        .log
        .iter()
        .filter_map(|bytes| asked(bytes))
        .flatten()
        .filter(|id| *id == oid(2))
        .count();
    assert_eq!(asks_for_two, 2);
}

#[test]
fn an_answer_cut_by_the_budget_is_completed_by_asking_the_rest_again() {
    let roots = [state('a', 1, &[]), state('a', 2, &[]), state('a', 3, &[])];
    let fat: Vec<Node> = (10..30).map(|id| state('b', id, &[1, 2, 3])).collect();
    let nodes = [roots.to_vec(), fat].concat();
    let (full, empty) = (store_of_nodes(&nodes), store_of_nodes(&[]));
    let (outcome, ..) = heads_run(&full, &empty, 1_200);
    assert_eq!(
        outcome.a_only(),
        (1..=3).chain(10..30).map(oid).collect::<BTreeSet<_>>()
    );
    let questions: Vec<(Vec<OpId>, usize)> = outcome
        .log
        .windows(2)
        .filter_map(|pair| {
            let [question, reply] = pair else { return None };
            Some((asked(question)?, answers(reply)?))
        })
        .collect();
    assert!(questions
        .iter()
        .any(|(ids, given)| ids.len() == 20 && *given < 20));
    let total: usize = questions.iter().map(|(_, given)| given).sum();
    assert!(total >= 20);
}

#[test]
fn a_peer_with_a_smaller_budget_is_asked_within_what_it_can_answer() {
    let wide: Vec<Node> = (1..=12).map(|id| state('a', id, &[])).collect();
    let (full, empty) = (store_of_nodes(&wide), store_of_nodes(&[]));
    let (mut initiator, mut peer) = (NaiveHeads::default(), NaiveHeads::default());
    let outcome = run_with_budgets(&mut initiator, &empty, &mut peer, &full, 1_200, 160);
    assert_eq!(outcome.a_only(), BTreeSet::new());
    assert_eq!(outcome.b_only(), (1..=12).map(oid).collect::<BTreeSet<_>>());
}

#[test]
fn an_obs_older_than_the_one_held_is_never_requested() {
    let newer = [obs('a', 10, 200, 1)];
    let older = [obs('a', 11, 100, 1)];
    let (store_new, store_old) = (store_of_nodes(&newer), store_of_nodes(&older));
    let (outcome, ..) = heads_run(&store_new, &store_old, 1_200);
    assert_eq!(outcome.a_only(), set_of(&[10]));
    assert_eq!(outcome.b_only(), BTreeSet::new());
    let (outcome, ..) = heads_run(&store_old, &store_new, 1_200);
    assert_eq!(outcome.a_only(), BTreeSet::new());
    assert_eq!(outcome.b_only(), set_of(&[10]));
}

#[test]
fn obs_with_the_same_hlc_are_ordered_by_author_then_identifier() {
    let by_author = [obs('a', 10, 100, 2)];
    let other = [obs('a', 11, 100, 1)];
    let (high, low) = (store_of_nodes(&by_author), store_of_nodes(&other));
    let (outcome, ..) = heads_run(&high, &low, 1_200);
    assert_eq!(outcome.a_only(), set_of(&[10]));
    assert_eq!(outcome.b_only(), BTreeSet::new());
    let by_id = [obs('a', 12, 100, 1)];
    let (small, large) = (store_of_nodes(&other), store_of_nodes(&by_id));
    let (outcome, ..) = heads_run(&small, &large, 1_200);
    assert_eq!(outcome.a_only(), BTreeSet::new());
    assert_eq!(outcome.b_only(), set_of(&[12]));
}

#[test]
fn obs_of_other_entities_and_equal_obs_are_handled_per_entity() {
    let a = [
        obs('a', 10, 100, 1),
        obs('b', 11, 100, 1),
        obs('c', 12, 100, 1),
    ];
    let b = [
        obs('b', 11, 100, 1),
        obs('c', 13, 200, 1),
        obs('d', 14, 50, 1),
    ];
    let (store_a, store_b) = (store_of_nodes(&a), store_of_nodes(&b));
    let (outcome, ..) = heads_run(&store_a, &store_b, 1_200);
    assert_eq!(outcome.a_only(), set_of(&[10]));
    assert_eq!(outcome.b_only(), set_of(&[13, 14]));
}

#[test]
fn an_obs_and_a_state_of_the_same_log_are_both_heads() {
    let nodes = [state('a', 1, &[]), obs('a', 2, 100, 1)];
    let (full, empty) = (store_of_nodes(&nodes), store_of_nodes(&[]));
    let (outcome, ..) = heads_run(&full, &empty, 1_200);
    assert_eq!(outcome.a_only(), set_of(&[1, 2]));
}

#[test]
fn heads_deliver_flash_before_the_others_and_skip_the_reserved_cell() {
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
    let (outcome, ..) = heads_run(&store_a, &store_b, 200);
    assert!(outcome
        .events
        .iter()
        .all(|(_, _, id)| *id != OpId(reserved.id)));
    let position = |priority| {
        outcome
            .events
            .iter()
            .enumerate()
            .filter(|(_, (_, _, id))| {
                a.iter()
                    .any(|s| s.priority == priority && OpId(s.id) == *id)
            })
            .map(|(at, _)| at)
            .collect::<Vec<_>>()
    };
    let (flash_at, routine_at) = (position(Priority::Flash), position(Priority::Routine));
    assert_eq!(flash_at.len(), 40);
    assert_eq!(routine_at.len(), 60);
    assert!(flash_at.iter().max() < routine_at.iter().min());
}

#[test]
fn every_message_keeps_the_priority_of_its_pass_and_the_flash_pass_comes_first() {
    let a: Vec<Spec> = (0..30).map(flash).chain((100..130).map(routine)).collect();
    let b: Vec<Spec> = (200..220)
        .map(flash)
        .chain((300..320).map(immediate))
        .collect();
    let (store_a, store_b) = (store_of(&a), store_of(&b));
    let (outcome, ..) = heads_run(&store_a, &store_b, 200);
    let priorities: Vec<Priority> = outcome
        .log
        .iter()
        .map(|bytes| {
            message_priority(&SyncMessage {
                bytes: bytes.clone(),
            })
            .expect("trame lisible")
        })
        .collect();
    assert_eq!(priorities.first(), Some(&Priority::Flash));
    assert_eq!(priorities.last(), Some(&Priority::Immediate));
    let switch = priorities
        .iter()
        .position(|priority| *priority == Priority::Immediate)
        .expect("passe suivante");
    assert!(priorities
        .get(..switch)
        .expect("préfixe")
        .iter()
        .all(|priority| *priority == Priority::Flash));
    assert!(priorities
        .get(switch..)
        .expect("suffixe")
        .iter()
        .all(|priority| *priority == Priority::Immediate));
}

#[test]
fn a_budget_below_the_floor_is_served_at_the_floor_like_the_range_reconciler() {
    let specs: Vec<Spec> = (0..300).map(flash).collect();
    let store = store_of(&specs);
    let mut naive = NaiveHeads::default();
    let first = naive.initiate(&store, &NODE_B, 10).expect("ouverture");
    assert!(first.bytes.len() <= 160);
    let reply = NaiveHeads::default()
        .handle(&store, &NODE_A, &first, 10)
        .expect("réponse")
        .reply
        .expect("réponse");
    assert!(reply.bytes.len() <= 160);
    assert_eq!(heads_listed(&reply.bytes), 1);
    let mut range = RangeReconciler::default();
    let opening = range.initiate(&store, &NODE_B, 10).expect("ouverture");
    assert!(opening.bytes.len() <= 160);
    let (outcome, ..) = heads_run(&store, &store_of(&[]), 160);
    assert!(outcome.largest <= 160);
}

#[test]
fn a_heads_message_holds_as_many_identifiers_as_the_budget_allows() {
    let specs: Vec<Spec> = (0..300).map(flash).collect();
    let store = store_of(&specs);
    for (budget, held) in [(160, 1), (200, 2), (1_200, 32)] {
        let first = NaiveHeads::default()
            .initiate(&store, &NODE_B, budget)
            .expect("ouverture");
        let reply = NaiveHeads::default()
            .handle(&store, &NODE_A, &first, budget)
            .expect("réponse")
            .reply
            .expect("réponse");
        assert_eq!(heads_listed(&reply.bytes), held, "budget {budget}");
        assert!(reply.bytes.len() <= budget);
    }
}

#[test]
fn heads_cost_less_than_every_identifier_on_a_log_of_chains() {
    let mut nodes = Vec::new();
    for (entity, start) in [('a', 1), ('b', 41), ('c', 81)] {
        nodes.extend(chain(entity, start..=start + 39));
    }
    let (store_a, store_b) = (store_of_nodes(&nodes), store_of_nodes(&nodes));
    let (heads, ..) = heads_run(&store_a, &store_b, 200);
    let ids = run(
        &mut mx_sync::NaiveIds::default(),
        &store_a,
        &mut mx_sync::NaiveIds::default(),
        &store_b,
        200,
    );
    assert!(heads.bytes < ids.bytes);
}

fn frame(session: u32, flags: u64, entries: Vec<Value>) -> SyncMessage {
    let mut bytes = vec![0x06];
    bytes.extend(
        Value::Array(vec![
            Value::Unsigned(u64::from(session)),
            Value::Unsigned(flags),
            Value::Array(entries),
        ])
        .encode()
        .expect("profondeur"),
    );
    SyncMessage { bytes }
}

fn entry(bound: Value, body: Value) -> Value {
    Value::Array(vec![bound, body])
}

fn id_value(byte: u8) -> Value {
    Value::Bytes(vec![byte; 32])
}

const RESPONDER_TO_ORIGINATOR: u64 = 0b10;
const RESPONDER_TO_ADOPTER: u64 = 0b1010;
const REQUEST_TO_ADOPTER: u64 = 0b1000;

#[test]
fn a_reply_that_answers_nothing_ends_the_chase_and_hands_over() {
    let store = store_of_nodes(&[]);
    let mut driver = NaiveHeads::default();
    driver.initiate(&store, &NODE_B, 1_200).expect("ouverture");
    let heads = frame(
        0,
        RESPONDER_TO_ORIGINATOR,
        vec![entry(Value::Null, Value::Array(vec![id_value(5)]))],
    );
    let step = driver
        .handle(&store, &NODE_B, &heads, 1_200)
        .expect("lecture");
    let question = step.reply.expect("question");
    assert_eq!(asked(&question.bytes), Some(vec![oid(5)]));
    let empty = frame(
        0,
        RESPONDER_TO_ORIGINATOR,
        vec![entry(
            Value::Null,
            Value::Array(vec![Value::Unsigned(2), Value::Array(vec![])]),
        )],
    );
    let step = driver
        .handle(&store, &NODE_B, &empty, 1_200)
        .expect("lecture");
    assert!(step.to_request.is_empty());
    let relay = step.reply.expect("relais");
    assert!(entries_of(&relay.bytes).is_empty());
    assert_eq!(relay.bytes.get(3), Some(&0b1000));
}

#[test]
fn a_heads_bound_that_does_not_advance_ends_the_reading() {
    let store = store_of_nodes(&[]);
    let mut driver = NaiveHeads::default();
    driver.initiate(&store, &NODE_B, 1_200).expect("ouverture");
    let stuck = frame(
        0,
        RESPONDER_TO_ORIGINATOR,
        vec![entry(
            Value::Array(vec![Value::Unsigned(0), Value::Bytes(vec![])]),
            Value::Array(vec![]),
        )],
    );
    let refused = driver.handle(&store, &NODE_B, &stuck, 1_200);
    assert_eq!(refused, Err(ReconcileError::Malformed));
    let stuck = frame(
        0,
        RESPONDER_TO_ORIGINATOR,
        vec![entry(
            Value::Array(vec![Value::Unsigned(5), Value::Bytes(vec![])]),
            Value::Array(vec![]),
        )],
    );
    let step = driver
        .handle(&store, &NODE_B, &stuck, 1_200)
        .expect("lecture");
    let next = step.reply.expect("question suivante");
    assert!(entries_of(&next.bytes).len() == 2);
    let again = frame(
        0,
        RESPONDER_TO_ORIGINATOR,
        vec![entry(
            Value::Array(vec![Value::Unsigned(5), Value::Bytes(vec![])]),
            Value::Array(vec![]),
        )],
    );
    let step = driver
        .handle(&store, &NODE_B, &again, 1_200)
        .expect("lecture");
    let relay = step.reply.expect("relais");
    assert!(entries_of(&relay.bytes).is_empty());
}

#[test]
fn a_question_that_is_not_one_of_the_three_shapes_is_refused() {
    let store = store_of_nodes(&[]);
    let mut server = NaiveHeads::default();
    let mut handle = |entries: Vec<Value>| {
        server.handle(
            &store,
            &NODE_A,
            &frame(0, REQUEST_TO_ADOPTER, entries),
            1_200,
        )
    };
    let none = || Value::Array(vec![]);
    let bound = Value::Array(vec![Value::Unsigned(5), Value::Bytes(vec![])]);
    assert!(handle(vec![entry(Value::Null, none())]).is_ok());
    assert!(handle(vec![
        entry(bound.clone(), Value::Unsigned(0)),
        entry(Value::Null, none())
    ])
    .is_ok());
    assert!(handle(vec![entry(
        Value::Null,
        Value::Array(vec![Value::Unsigned(1), Value::Array(vec![id_value(1)])])
    )])
    .is_ok());
    for bad in [
        vec![entry(Value::Null, Value::Unsigned(0))],
        vec![entry(Value::Null, Value::Bytes(vec![0; 16]))],
        vec![entry(Value::Null, Value::Array(vec![id_value(1)]))],
        vec![entry(bound.clone(), none())],
        vec![entry(
            bound.clone(),
            Value::Array(vec![Value::Unsigned(1), Value::Array(vec![])]),
        )],
        vec![
            entry(bound.clone(), Value::Unsigned(0)),
            entry(Value::Null, Value::Array(vec![id_value(1)])),
        ],
        vec![entry(bound.clone(), none()), entry(Value::Null, none())],
        vec![entry(
            Value::Null,
            Value::Array(vec![Value::Unsigned(2), Value::Array(vec![])]),
        )],
    ] {
        assert_eq!(handle(bad), Err(ReconcileError::Malformed));
    }
}

#[test]
fn sessions_are_bounded_and_replies_to_unknown_sessions_are_ignored() {
    let store = store_of(&(0..10).map(routine).collect::<Vec<_>>());
    let mut initiator = NaiveHeads::new(2);
    let first = initiator.initiate(&store, &NODE_B, 200).expect("1");
    initiator.initiate(&store, &NODE_B, 200).expect("2");
    initiator.initiate(&store, &NODE_B, 200).expect("3");
    assert_eq!(initiator.open_sessions(), 2);
    let reply = NaiveHeads::default()
        .handle(&store, &NODE_A, &first, 200)
        .expect("réponse")
        .reply
        .expect("réponse");
    assert_eq!(
        initiator.handle(&store, &NODE_B, &reply, 200),
        Ok(mx_ports::ReconcileStep::default())
    );
}

#[test]
fn closing_a_peer_drops_its_sessions_and_keeps_the_others() {
    let store = store_of(&(0..10).map(routine).collect::<Vec<_>>());
    let mut node = NaiveHeads::default();
    let to_b = node.initiate(&store, &NODE_B, 200).expect("B");
    node.initiate(&store, &NODE_A, 200).expect("A");
    let relay = frame(7, REQUEST_TO_ADOPTER, vec![]);
    node.handle(&store, &NODE_B, &relay, 200).expect("relais");
    assert_eq!(node.open_sessions(), 3);
    node.close_sessions(&NODE_B);
    assert_eq!(node.open_sessions(), 1);
    let reply = NaiveHeads::default()
        .handle(&store, &NODE_A, &to_b, 200)
        .expect("réponse")
        .reply
        .expect("réponse");
    assert_eq!(
        node.handle(&store, &NODE_B, &reply, 200),
        Ok(mx_ports::ReconcileStep::default())
    );
}

#[test]
fn a_relay_is_taken_once_and_only_by_a_session_that_waits() {
    let store = store_of(&(0..3).map(routine).collect::<Vec<_>>());
    let mut node = NaiveHeads::default();
    let relay = frame(3, REQUEST_TO_ADOPTER, vec![]);
    let step = node.handle(&store, &NODE_A, &relay, 1_200).expect("relais");
    assert!(step.reply.is_some());
    assert_eq!(node.open_sessions(), 1);
    let again = node.handle(&store, &NODE_A, &relay, 1_200).expect("relais");
    assert_eq!(again, mx_ports::ReconcileStep::default());
    let unknown = frame(4, 0, vec![]);
    let step = node
        .handle(&store, &NODE_A, &unknown, 1_200)
        .expect("relais");
    assert_eq!(step, mx_ports::ReconcileStep::default());
    assert_eq!(node.open_sessions(), 1);
}

#[test]
fn a_closing_message_removes_a_waiting_session_and_is_illegible_to_a_driving_one() {
    let store = store_of(&[]);
    let mut node = NaiveHeads::default();
    node.initiate(&store, &NODE_B, 200).expect("ouverture");
    let closing = |pass_bit: u64| frame(0, RESPONDER_TO_ORIGINATOR | pass_bit, vec![]);
    assert_eq!(
        node.handle(&store, &NODE_B, &closing(0), 200),
        Err(ReconcileError::Malformed)
    );
    let nothing_left = |pass_bit: u64| {
        frame(
            0,
            RESPONDER_TO_ORIGINATOR | pass_bit,
            vec![entry(Value::Null, Value::Array(vec![]))],
        )
    };
    let relay = node
        .handle(&store, &NODE_B, &nothing_left(0), 200)
        .expect("lecture");
    assert!(relay.reply.is_some());
    assert_eq!(node.open_sessions(), 1, "la session attend le tour du pair");
    assert_eq!(
        node.handle(&store, &NODE_B, &closing(1), 200),
        Ok(mx_ports::ReconcileStep::default())
    );
    assert_eq!(node.open_sessions(), 1, "la passe ne correspond pas");
    let peer_relay = frame(0, 0b01, vec![]);
    let started = node
        .handle(&store, &NODE_B, &peer_relay, 200)
        .expect("relais");
    assert!(started.reply.is_some());
    node.handle(&store, &NODE_B, &nothing_left(1), 200)
        .expect("lecture");
    node.handle(&store, &NODE_B, &closing(1), 200).expect("fin");
    assert_eq!(node.open_sessions(), 0);
}

#[test]
fn a_reply_flagged_for_the_other_table_finds_no_session() {
    let store = store_of(&[]);
    let mut node = NaiveHeads::default();
    node.initiate(&store, &NODE_B, 200).expect("ouverture");
    let heads = frame(
        0,
        RESPONDER_TO_ADOPTER,
        vec![entry(Value::Null, Value::Array(vec![id_value(5)]))],
    );
    let step = node.handle(&store, &NODE_B, &heads, 200).expect("lecture");
    assert_eq!(step, mx_ports::ReconcileStep::default());
}

fn parents_frame(records: Vec<Value>) -> SyncMessage {
    frame(
        0,
        RESPONDER_TO_ORIGINATOR,
        vec![entry(
            Value::Null,
            Value::Array(vec![Value::Unsigned(2), Value::Array(records)]),
        )],
    )
}

fn state_record(id: u8, parents: &[u8]) -> Value {
    Value::Array(vec![
        id_value(id),
        Value::Array(parents.iter().map(|byte| id_value(*byte)).collect()),
    ])
}

/// Un pilote qui a lu deux têtes inconnues, 5 et 6, et leur demande les parents.
fn driver_asking_for_5_and_6(store: &dyn Store) -> NaiveHeads {
    let mut driver = NaiveHeads::default();
    driver.initiate(store, &NODE_B, 1_200).expect("ouverture");
    let heads = frame(
        0,
        RESPONDER_TO_ORIGINATOR,
        vec![entry(
            Value::Null,
            Value::Array(vec![id_value(5), id_value(6)]),
        )],
    );
    let step = driver.handle(store, &NODE_B, &heads, 1_200).expect("têtes");
    assert_eq!(
        asked(&step.reply.expect("question").bytes),
        Some(vec![oid(5), oid(6)])
    );
    driver
}

#[test]
fn answers_are_matched_to_the_questions_by_identifier_whatever_their_order() {
    let store = store_of_nodes(&[]);
    let mut driver = driver_asking_for_5_and_6(&store);
    let reply = parents_frame(vec![state_record(6, &[]), state_record(5, &[])]);
    let step = driver
        .handle(&store, &NODE_B, &reply, 1_200)
        .expect("lecture");
    let requested: BTreeSet<OpId> = step.to_request.into_iter().collect();
    assert_eq!(requested, set_of(&[5, 6]));
    assert!(entries_of(&step.reply.expect("relais").bytes).is_empty());
}

#[test]
fn an_empty_reply_to_a_question_asks_nothing_more_and_requests_nothing() {
    let store = store_of_nodes(&[]);
    let mut driver = driver_asking_for_5_and_6(&store);
    let step = driver
        .handle(&store, &NODE_B, &parents_frame(vec![]), 1_200)
        .expect("lecture");
    assert!(step.to_request.is_empty());
    assert!(entries_of(&step.reply.expect("relais").bytes).is_empty());
}

#[test]
fn an_answer_about_an_identifier_nobody_asked_is_ignored() {
    let store = store_of_nodes(&[]);
    let mut driver = driver_asking_for_5_and_6(&store);
    let reply = parents_frame(vec![
        state_record(5, &[]),
        state_record(6, &[]),
        state_record(9, &[7]),
    ]);
    let step = driver
        .handle(&store, &NODE_B, &reply, 1_200)
        .expect("lecture");
    let requested: BTreeSet<OpId> = step.to_request.into_iter().collect();
    assert_eq!(requested, set_of(&[5, 6]));
    assert!(entries_of(&step.reply.expect("relais").bytes).is_empty());
}

#[test]
fn a_repeated_answer_counts_once() {
    let store = store_of_nodes(&[]);
    let mut driver = driver_asking_for_5_and_6(&store);
    let reply = parents_frame(vec![state_record(5, &[]), state_record(5, &[7])]);
    let step = driver
        .handle(&store, &NODE_B, &reply, 1_200)
        .expect("lecture");
    assert_eq!(step.to_request, vec![oid(5)]);
    assert_eq!(
        asked(&step.reply.expect("question").bytes),
        Some(vec![oid(6)])
    );
}

#[test]
fn an_identifier_without_an_answer_is_asked_again_until_it_is_answered() {
    let store = store_of_nodes(&[]);
    let mut driver = driver_asking_for_5_and_6(&store);
    let partial = parents_frame(vec![state_record(5, &[])]);
    let step = driver
        .handle(&store, &NODE_B, &partial, 1_200)
        .expect("lecture");
    assert_eq!(step.to_request, vec![oid(5)]);
    assert_eq!(
        asked(&step.reply.expect("question").bytes),
        Some(vec![oid(6)])
    );
    let rest = parents_frame(vec![state_record(6, &[])]);
    let step = driver
        .handle(&store, &NODE_B, &rest, 1_200)
        .expect("lecture");
    assert_eq!(step.to_request, vec![oid(6)]);
    assert!(entries_of(&step.reply.expect("relais").bytes).is_empty());
}

#[test]
fn a_question_names_as_many_identifiers_as_the_budget_allows() {
    let store = store_of_nodes(&[]);
    let unknown: Vec<Value> = (1..=40).map(id_value).collect();
    for (budget, held) in [(160, 4), (200, 5), (1_200, 34)] {
        let mut driver = NaiveHeads::default();
        driver.initiate(&store, &NODE_B, budget).expect("ouverture");
        let heads = frame(
            0,
            RESPONDER_TO_ORIGINATOR,
            vec![entry(Value::Null, Value::Array(unknown.clone()))],
        );
        let step = driver
            .handle(&store, &NODE_B, &heads, budget)
            .expect("têtes");
        let question = step.reply.expect("question");
        assert_eq!(asked(&question.bytes).map(|ids| ids.len()), Some(held));
        assert!(question.bytes.len() <= budget);
    }
}

#[test]
fn an_answer_that_fills_the_budget_exactly_is_sent_whole() {
    let roots: Vec<Node> = (1..=6).map(|id| state('a', id, &[])).collect();
    let store = store_of_nodes(&roots);
    let ask = frame(
        0,
        REQUEST_TO_ADOPTER,
        vec![entry(
            Value::Null,
            Value::Array(vec![
                Value::Unsigned(1),
                Value::Array((1..=5).map(id_value).collect()),
            ]),
        )],
    );
    let exact = NaiveHeads::default()
        .handle(&store, &NODE_A, &ask, 190)
        .expect("réponse")
        .reply
        .expect("réponse");
    assert_eq!(exact.bytes.len(), 190);
    assert_eq!(answers(&exact.bytes), Some(5));
    let short = NaiveHeads::default()
        .handle(&store, &NODE_A, &ask, 189)
        .expect("réponse")
        .reply
        .expect("réponse");
    assert_eq!(answers(&short.bytes), Some(4));
}

fn obs_record(id: u8, name: &str, hlc: u64, author: u8) -> Value {
    Value::Array(vec![
        id_value(id),
        Value::Text(name.to_owned()),
        Value::Unsigned(hlc),
        id_value(author),
    ])
}

#[test]
fn the_answer_for_an_obs_carries_its_entity_hlc_and_author() {
    let store = store_of_nodes(&[obs('a', 7, 300, 4), state('a', 8, &[])]);
    let ask = frame(
        0,
        REQUEST_TO_ADOPTER,
        vec![entry(
            Value::Null,
            Value::Array(vec![
                Value::Unsigned(1),
                Value::Array(vec![id_value(7), id_value(8)]),
            ]),
        )],
    );
    let reply = NaiveHeads::default()
        .handle(&store, &NODE_A, &ask, 1_200)
        .expect("réponse")
        .reply
        .expect("réponse");
    let entries = entries_of(&reply.bytes);
    let Value::Array(body) = body_of(entries.first().expect("entrée")) else {
        panic!("corps illisible");
    };
    let [Value::Unsigned(2), Value::Array(records)] = body.as_slice() else {
        panic!("réponse de parents attendue");
    };
    assert_eq!(
        records.first(),
        Some(&obs_record(7, "/t1/c1/obs/track/a", 300, 4))
    );
    assert_eq!(records.get(1), Some(&state_record(8, &[])));
}

#[test]
fn a_driver_requests_an_obs_only_if_it_beats_the_one_it_holds() {
    let name = "/t1/c1/obs/track/a";
    let step_for = |held: &[Node], hlc: u64, author: u8, id: u8| {
        let store = store_of_nodes(held);
        let mut driver = NaiveHeads::default();
        driver.initiate(&store, &NODE_B, 1_200).expect("ouverture");
        let heads = frame(
            0,
            RESPONDER_TO_ORIGINATOR,
            vec![entry(Value::Null, Value::Array(vec![id_value(id)]))],
        );
        driver
            .handle(&store, &NODE_B, &heads, 1_200)
            .expect("têtes");
        let reply = parents_frame(vec![obs_record(id, name, hlc, author)]);
        driver
            .handle(&store, &NODE_B, &reply, 1_200)
            .expect("lecture")
            .to_request
    };
    let held = [obs('a', 1, 200, 2)];
    assert_eq!(step_for(&held, 100, 2, 5), Vec::<OpId>::new());
    assert_eq!(step_for(&held, 200, 1, 5), Vec::<OpId>::new());
    assert_eq!(step_for(&held, 200, 2, 0), Vec::<OpId>::new());
    assert_eq!(step_for(&held, 300, 2, 5), vec![oid(5)]);
    assert_eq!(step_for(&held, 200, 3, 5), vec![oid(5)]);
    assert_eq!(step_for(&held, 200, 2, 5), vec![oid(5)]);
    assert_eq!(step_for(&[], 100, 2, 5), vec![oid(5)]);
}

#[derive(Debug, Clone)]
struct Universe {
    nodes: Vec<Node>,
}

fn universe() -> impl Strategy<Value = Universe> {
    proptest::collection::vec(
        (
            0_usize..5,
            proptest::collection::btree_set(0_usize..24, 0..4),
            0_u8..3,
            1_u64..400,
            0_u8..3,
        ),
        1..24,
    )
    .prop_map(|drafts| {
        let mut nodes: Vec<Node> = Vec::new();
        for (at, (entity, parents, author, hlc, priority)) in drafts.into_iter().enumerate() {
            let id = u8::try_from(at + 1).expect("peu d'opérations");
            let priority =
                [Priority::Flash, Priority::Immediate, Priority::Routine][usize::from(priority)];
            let name = char::from(b'a' + u8::try_from(entity).expect("entité"));
            let node = if entity >= 3 {
                obs(name, id, hlc, author + 1)
            } else {
                let parents: Vec<u8> = parents
                    .into_iter()
                    .filter_map(|index| nodes.get(index))
                    .filter(|earlier| earlier.entity.ends_with(name))
                    .map(|earlier| earlier.id)
                    .take(3)
                    .collect();
                state(name, id, &parents)
            };
            nodes.push(node.with_priority(priority));
        }
        Universe { nodes }
    })
}

/// Le sous-ensemble d'un univers que détient un pair, sans exiger ses ancêtres : un journal qui
/// cite des parents qu'il n'a pas.
fn held_open(universe: &Universe, mask: &[bool]) -> Vec<Node> {
    universe
        .nodes
        .iter()
        .zip(mask.iter().cycle())
        .filter(|(_, keep)| **keep)
        .map(|(node, _)| node.clone())
        .collect()
}

/// Le sous-ensemble d'un univers que détient un pair : fermé par ancêtres.
fn held(universe: &Universe, mask: &[bool]) -> Vec<Node> {
    let mut kept: Vec<Node> = Vec::new();
    for (node, keep) in universe.nodes.iter().zip(mask.iter().cycle()) {
        let closed = node
            .parents
            .iter()
            .all(|parent| kept.iter().any(|node| node.id == *parent));
        if *keep && closed {
            kept.push(node.clone());
        }
    }
    kept
}

fn newest_obs(nodes: &[Node]) -> std::collections::BTreeMap<String, (u64, u8, u8)> {
    let mut latest = std::collections::BTreeMap::new();
    for node in nodes.iter().filter(|node| node.entity.contains("/obs/")) {
        let rank = (node.hlc, node.author, node.id);
        let slot = latest.entry(node.entity.clone()).or_insert(rank);
        *slot = (*slot).max(rank);
    }
    latest
}

/// Ce que `mine` n'a pas de `theirs` : les `state` absents, et les `obs` qui l'emportent.
fn lacks(mine: &[Node], theirs: &[Node]) -> BTreeSet<OpId> {
    let have: BTreeSet<u8> = mine.iter().map(|node| node.id).collect();
    let mut missing: BTreeSet<OpId> = theirs
        .iter()
        .filter(|node| node.entity.contains("/state/") && !have.contains(&node.id))
        .map(|node| oid(node.id))
        .collect();
    let mine_obs = newest_obs(mine);
    for (entity, rank) in newest_obs(theirs) {
        if mine_obs.get(&entity).is_none_or(|held| *held < rank) {
            missing.insert(oid(rank.2));
        }
    }
    missing
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn two_logs_of_any_shape_converge_by_their_heads_within_any_budget(
        universe in universe(),
        mask_a in proptest::collection::vec(any::<bool>(), 1..24),
        mask_b in proptest::collection::vec(any::<bool>(), 1..24),
        budget in 160_usize..1_400,
        open_a in any::<bool>(),
        open_b in any::<bool>(),
    ) {
        let pick = |open: bool, mask: &[bool]| {
            if open { held_open(&universe, mask) } else { held(&universe, mask) }
        };
        let (nodes_a, nodes_b) = (pick(open_a, &mask_a), pick(open_b, &mask_b));
        let (store_a, store_b) = (store_of_nodes(&nodes_a), store_of_nodes(&nodes_b));
        let (outcome, a, b) = heads_run(&store_a, &store_b, budget);
        prop_assert_eq!(outcome.b_only(), lacks(&nodes_a, &nodes_b));
        prop_assert_eq!(outcome.a_only(), lacks(&nodes_b, &nodes_a));
        prop_assert!(outcome.largest <= budget);
        prop_assert_eq!(a.open_sessions() + b.open_sessions(), 0);
    }

    #[test]
    fn arbitrary_bytes_never_break_a_peer_and_its_replies_fit_the_budget(
        bytes in proptest::collection::vec(any::<u8>(), 0..300),
        budget in 1_usize..1_500,
    ) {
        let store = store_of(&(0..80).map(flash).collect::<Vec<_>>());
        let mut peer = NaiveHeads::default();
        peer.initiate(&store, &NODE_A, budget).expect("ouverture");
        let mut with_tag = vec![0x06];
        with_tag.extend(&bytes);
        for bytes in [bytes, with_tag] {
            if let Ok(step) = peer.handle(&store, &NODE_A, &SyncMessage { bytes }, budget) {
                if let Some(reply) = step.reply {
                    prop_assert!(reply.bytes.len() <= budget.max(mx_sync::MIN_BUDGET_BYTES));
                }
            }
        }
    }
}
