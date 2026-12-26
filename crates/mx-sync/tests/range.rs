mod common;

use mx_core::{OpId, Priority};
use mx_ports::{ReconcileError, Reconciler, SyncMessage};
use mx_sync::{message_priority, RangeConfig, RangeReconciler, WorkLimits};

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

fn reconcile(specs_a: &[Spec], specs_b: &[Spec], budget: usize) -> Run {
    let (store_a, store_b) = (store_of(specs_a), store_of(specs_b));
    let (mut a, mut b) = (RangeReconciler::default(), RangeReconciler::default());
    run(&mut a, &store_a, &mut b, &store_b, budget)
}

fn assert_converges(specs_a: &[Spec], specs_b: &[Spec], budget: usize) -> Run {
    let outcome = reconcile(specs_a, specs_b, budget);
    let (a, b) = apply(&outcome, specs_a, specs_b);
    let union: std::collections::BTreeSet<OpId> =
        ids_of(specs_a).union(&ids_of(specs_b)).copied().collect();
    assert_eq!(a, union, "A converge");
    assert_eq!(b, union, "B converge");
    outcome
}

#[test]
fn two_equal_sets_exchange_one_round_and_nothing_to_move() {
    let specs: Vec<Spec> = (0..300).map(routine).collect();
    let outcome = assert_converges(&specs, &specs, 200);
    assert!(outcome.events.is_empty());
    // ouverture et réponse de la passe 0, ouverture et réponse de la passe 1
    assert_eq!(outcome.messages, 4);
}

#[test]
fn a_missing_operation_is_found_among_a_thousand_at_the_smallest_budget() {
    let specs: Vec<Spec> = (0..1_000).map(routine).collect();
    let (missing, rest) = specs.split_last().expect("non vide");
    let outcome = assert_converges(&specs, rest, 200);
    assert_eq!(outcome.a_only(), ids_of(std::slice::from_ref(missing)));
    assert!(outcome.b_only().is_empty());
}

#[test]
fn disjoint_sets_converge_at_every_budget() {
    let a: Vec<Spec> = (0..120).map(routine).collect();
    let b: Vec<Spec> = (1_000..1_150).map(immediate).collect();
    for budget in [160, 200, 400, 1_200] {
        assert_converges(&a, &b, budget);
    }
}

#[test]
fn an_empty_side_receives_everything() {
    let a: Vec<Spec> = (0..90).map(routine).collect();
    for budget in [200, 1_200] {
        assert_converges(&a, &[], budget);
        assert_converges(&[], &a, budget);
        assert_converges(&[], &[], budget);
    }
}

#[test]
fn flash_operations_are_delivered_before_the_others() {
    let a: Vec<Spec> = (0..40)
        .map(flash)
        .chain((100..160).map(routine))
        .chain((200..230).map(immediate))
        .collect();
    let b: Vec<Spec> = (20..30).map(flash).chain((300..320).map(routine)).collect();
    let outcome = assert_converges(&a, &b, 200);
    let flash_ids: std::collections::BTreeSet<OpId> = a
        .iter()
        .chain(&b)
        .filter(|spec| spec.priority == Priority::Flash)
        .map(|spec| OpId(spec.id))
        .collect();
    let last_flash = outcome
        .events
        .iter()
        .rposition(|(_, _, id)| flash_ids.contains(id))
        .expect("des opérations Flash à échanger");
    let first_other = outcome
        .events
        .iter()
        .position(|(_, _, id)| !flash_ids.contains(id))
        .expect("des opérations hors Flash à échanger");
    assert!(last_flash < first_other, "{last_flash} < {first_other}");
}

#[test]
fn the_reserved_cell_is_never_reconciled() {
    let reserved = Spec {
        reserved: true,
        ..flash(7)
    };
    let a: Vec<Spec> = vec![reserved, flash(1), routine(2)];
    let b: Vec<Spec> = vec![flash(3)];
    let outcome = reconcile(&a, &b, 200);
    assert!(outcome
        .events
        .iter()
        .all(|(_, _, id)| *id != OpId(reserved.id)));
    let only_reserved = reconcile(&[reserved], &[], 200);
    assert!(only_reserved.events.is_empty());
}

#[test]
fn every_message_of_a_pass_carries_the_priority_of_its_pass() {
    let a: Vec<Spec> = (0..30).map(flash).chain((50..80).map(routine)).collect();
    let (store_a, store_b) = (store_of(&a), store_of(&[]));
    let (mut ra, mut rb) = (RangeReconciler::default(), RangeReconciler::default());
    let first = ra.initiate(&store_a, &NODE_B, 200).expect("ouverture");
    assert_eq!(message_priority(&first), Ok(Priority::Flash));
    let step = rb.handle(&store_b, &NODE_A, &first, 200).expect("réponse");
    let reply = step.reply.expect("réponse");
    assert_eq!(message_priority(&reply), Ok(Priority::Flash));
}

#[test]
fn a_hostile_message_is_refused_without_a_panic() {
    let store = store_of(&(0..50).map(routine).collect::<Vec<_>>());
    let mut responder = RangeReconciler::default();
    for bytes in [
        vec![],
        vec![0x06],
        vec![0x06, 0xff],
        vec![0x05, 0x83, 0x01, 0x00, 0x80],
        vec![0x06, 0x83, 0x01, 0x00, 0x81, 0x82, 0x00, 0x00],
    ] {
        let result = responder.handle(&store, &NODE_A, &SyncMessage { bytes }, 200);
        assert_eq!(result, Err(ReconcileError::Malformed));
    }
}

#[test]
fn a_reply_that_matches_no_open_session_is_ignored() {
    let store = store_of(&(0..50).map(routine).collect::<Vec<_>>());
    let (mut ra, mut rb) = (RangeReconciler::default(), RangeReconciler::default());
    let first = ra.initiate(&store, &NODE_B, 200).expect("ouverture");
    let reply = rb
        .handle(&store, &NODE_A, &first, 200)
        .expect("réponse")
        .reply
        .expect("réponse");
    let mut stranger = RangeReconciler::default();
    let step = stranger
        .handle(&store, &NODE_B, &reply, 200)
        .expect("ignorée");
    assert_eq!(step, mx_ports::ReconcileStep::default());
    let other_peer = ra.handle(&store, &NODE_A, &reply, 200).expect("ignorée");
    assert_eq!(other_peer, mx_ports::ReconcileStep::default());
    assert_eq!(ra.open_sessions(), 1);
}

#[test]
fn open_sessions_are_bounded_and_the_oldest_gives_way() {
    let store = store_of(&(0..10).map(routine).collect::<Vec<_>>());
    let mut initiator = RangeReconciler::new(RangeConfig::new().with_max_sessions(2));
    let mut responder = RangeReconciler::default();
    let first = initiator.initiate(&store, &NODE_B, 200).expect("1");
    let second = initiator.initiate(&store, &NODE_B, 200).expect("2");
    assert_eq!(initiator.open_sessions(), 2);
    let third = initiator.initiate(&store, &NODE_B, 200).expect("3");
    assert_eq!(initiator.open_sessions(), 2);
    let answer = |message: &SyncMessage, responder: &mut RangeReconciler| {
        responder
            .handle(&store, &NODE_A, message, 200)
            .expect("réponse")
            .reply
            .expect("réponse")
    };
    let evicted = answer(&first, &mut responder);
    assert_eq!(
        initiator.handle(&store, &NODE_B, &evicted, 200),
        Ok(mx_ports::ReconcileStep::default())
    );
    let live = answer(&second, &mut responder);
    assert!(initiator.handle(&store, &NODE_B, &live, 200).is_ok());
    let live = answer(&third, &mut responder);
    assert!(initiator.handle(&store, &NODE_B, &live, 200).is_ok());
}

#[test]
fn a_peer_never_evicts_the_session_of_another() {
    let store = store_of(&(0..10).map(routine).collect::<Vec<_>>());
    let mut initiator = RangeReconciler::new(RangeConfig::new().with_max_sessions(1));
    let peers: Vec<mx_core::NodeId> = (1..=8).map(|byte| mx_core::NodeId([byte; 32])).collect();
    let openings: Vec<SyncMessage> = peers
        .iter()
        .map(|peer| initiator.initiate(&store, peer, 200).expect("ouverture"))
        .collect();
    assert_eq!(initiator.open_sessions(), 8);
    for (peer, opening) in peers.iter().zip(&openings) {
        let reply = RangeReconciler::default()
            .handle(&store, &NODE_A, opening, 200)
            .expect("réponse")
            .reply
            .expect("réponse");
        let step = initiator
            .handle(&store, peer, &reply, 200)
            .expect("lecture");
        assert!(
            step.reply.is_some(),
            "la session du pair {peer:?} est vivante"
        );
    }
    initiator.initiate(&store, &peers[0], 200).expect("seconde");
    assert_eq!(initiator.open_sessions(), 8);
}

#[test]
fn closing_a_peer_drops_its_sessions_and_leaves_the_others() {
    let store = store_of(&(0..10).map(routine).collect::<Vec<_>>());
    let mut initiator = RangeReconciler::default();
    let mut responder = RangeReconciler::default();
    let to_b = initiator.initiate(&store, &NODE_B, 200).expect("B");
    initiator.initiate(&store, &NODE_B, 200).expect("B encore");
    let to_a = initiator.initiate(&store, &NODE_A, 200).expect("A");
    assert_eq!(initiator.open_sessions(), 3);
    initiator.close_sessions(&NODE_B);
    assert_eq!(initiator.open_sessions(), 1);
    let reply = responder
        .handle(&store, &NODE_A, &to_b, 200)
        .expect("réponse")
        .reply
        .expect("réponse");
    assert_eq!(
        initiator.handle(&store, &NODE_B, &reply, 200),
        Ok(mx_ports::ReconcileStep::default())
    );
    let reply = responder
        .handle(&store, &NODE_B, &to_a, 200)
        .expect("réponse")
        .reply
        .expect("réponse");
    assert!(initiator.handle(&store, &NODE_A, &reply, 200).is_ok());
    assert_eq!(initiator.open_sessions(), 1);
}

#[test]
fn the_responder_stays_within_its_work_limit_whatever_the_size_of_its_journal() {
    let limit = mx_sync::MIN_WORK_UNITS;
    let opening = RangeReconciler::default()
        .initiate(&store_of(&[]), &NODE_B, 1_200)
        .expect("ouverture");
    let mut responder = RangeReconciler::new(RangeConfig::new().with_work(WorkLimits::new(limit)));
    for size in [3_000, 20_000] {
        let store = store_of(&(0..size).map(routine).collect::<Vec<_>>());
        let counting = Counting::new(&store);
        for budget in [200, 1_200] {
            counting.calls.set(0);
            counting.items.set(0);
            let step = responder
                .handle(&counting, &NODE_A, &opening, budget)
                .expect("réponse");
            assert!(step.reply.is_some());
            assert!(
                counting.calls.get() + counting.items.get() <= limit + 4,
                "{size} opérations, {budget} o : {} appels et {} éléments",
                counting.calls.get(),
                counting.items.get()
            );
            assert!(step.to_send.len() <= limit);
        }
    }
}

#[test]
fn a_work_limit_below_the_floor_is_raised_to_it() {
    assert_eq!(WorkLimits::new(0).max_units(), mx_sync::MIN_WORK_UNITS);
    assert_eq!(WorkLimits::new(5_000).max_units(), 5_000);
    assert_eq!(WorkLimits::default(), WorkLimits::DEFAULT);
}

#[test]
fn the_responder_answers_the_same_message_the_same_way_every_time() {
    let specs: Vec<Spec> = (0..500).map(routine).collect();
    let store = store_of(&specs);
    let other = store_of(&specs[..400]);
    let opening = RangeReconciler::default()
        .initiate(&other, &NODE_B, 200)
        .expect("ouverture");
    let mut responder = RangeReconciler::default();
    let first = responder.handle(&store, &NODE_A, &opening, 200);
    let second = responder.handle(&store, &NODE_A, &opening, 200);
    assert_eq!(first, second);
    assert_eq!(
        RangeReconciler::default().handle(&store, &NODE_A, &opening, 200),
        first
    );
    assert_eq!(responder.open_sessions(), 0);
}

#[test]
fn a_budget_below_the_floor_is_served_at_the_floor() {
    let specs: Vec<Spec> = (0..200).map(routine).collect();
    let outcome = assert_converges(&specs, &specs[..150], mx_sync::MIN_BUDGET_BYTES);
    assert!(outcome.largest <= mx_sync::MIN_BUDGET_BYTES);
    let (store_a, store_b) = (store_of(&specs), store_of(&specs[..150]));
    let (mut a, mut b) = (RangeReconciler::default(), RangeReconciler::default());
    let tiny = run_floor(&mut a, &store_a, &mut b, &store_b);
    assert!(tiny <= mx_sync::MIN_BUDGET_BYTES);
}

fn run_floor(
    a: &mut RangeReconciler,
    store_a: &dyn mx_ports::Store,
    b: &mut RangeReconciler,
    store_b: &dyn mx_ports::Store,
) -> usize {
    let mut largest = 0;
    let mut message = a.initiate(store_a, &NODE_B, 1).expect("ouverture");
    loop {
        largest = largest.max(message.bytes.len());
        let reply = b
            .handle(store_b, &NODE_A, &message, 1)
            .expect("réponse")
            .reply
            .expect("réponse");
        largest = largest.max(reply.bytes.len());
        match a
            .handle(store_a, &NODE_B, &reply, 1)
            .expect("lecture")
            .reply
        {
            Some(next) => message = next,
            None => return largest,
        }
    }
}

#[test]
fn short_fingerprints_are_used_up_to_the_configured_budget_only() {
    let specs: Vec<Spec> = (0..100).map(flash).collect();
    let store = store_of(&specs);
    let config = RangeConfig::new().with_short_fingerprint_up_to(200);
    let short = RangeReconciler::new(config)
        .initiate(&store, &NODE_B, 200)
        .expect("ouverture");
    let long = RangeReconciler::new(config)
        .initiate(&store, &NODE_B, 201)
        .expect("ouverture");
    let default = RangeReconciler::default()
        .initiate(&store, &NODE_B, 200)
        .expect("ouverture");
    assert_eq!(long.bytes.len(), short.bytes.len() + 8);
    assert_eq!(default.bytes, long.bytes);
    let (a, b) = (store_of(&specs), store_of(&specs[..60]));
    let (mut ra, mut rb) = (RangeReconciler::new(config), RangeReconciler::new(config));
    let outcome = run(&mut ra, &a, &mut rb, &b, 200);
    assert_eq!(outcome.a_only(), ids_of(&specs[60..]));
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(64))]

    #[test]
    fn any_two_sets_converge_within_any_budget_and_flash_comes_first(
        budget in 160_usize..1_400,
        size in 0_u64..250,
        only_a in 0_u64..60,
        only_b in 0_u64..60,
        mix in proptest::prelude::any::<u64>(),
    ) {
        let priority = |seed: u64| match seed.wrapping_add(mix) % 3 {
            0 => Priority::Flash,
            1 => Priority::Immediate,
            _ => Priority::Routine,
        };
        let build = |seeds: std::ops::Range<u64>| -> Vec<Spec> {
            seeds.map(|seed| spec(seed, priority(seed))).collect()
        };
        let mut a = build(0..size);
        a.extend(build(1_000..1_000 + only_a));
        let mut b = build(0..size);
        b.extend(build(2_000..2_000 + only_b));
        let outcome = assert_converges(&a, &b, budget);
        proptest::prop_assert_eq!(outcome.a_only(), ids_of(&a[usize::try_from(size).expect("petit")..]));
        proptest::prop_assert_eq!(outcome.b_only(), ids_of(&b[usize::try_from(size).expect("petit")..]));
        let is_flash = |id: &OpId| {
            a.iter().chain(&b).any(|spec| OpId(spec.id) == *id && spec.priority == Priority::Flash)
        };
        let last_flash = outcome.events.iter().rposition(|(_, _, id)| is_flash(id));
        let first_other = outcome.events.iter().position(|(_, _, id)| !is_flash(id));
        if let (Some(last_flash), Some(first_other)) = (last_flash, first_other) {
            proptest::prop_assert!(last_flash < first_other);
        }
    }

    #[test]
    fn arbitrary_bytes_never_break_the_responder(
        bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..300),
        budget in 1_usize..1_500,
    ) {
        let store = store_of(&(0..80).map(routine).collect::<Vec<_>>());
        let mut responder = RangeReconciler::default();
        let mut with_tag = vec![0x06];
        with_tag.extend(&bytes);
        for bytes in [bytes, with_tag] {
            if let Ok(step) = responder.handle(&store, &NODE_A, &SyncMessage { bytes }, budget) {
                if let Some(reply) = step.reply {
                    proptest::prop_assert!(reply.bytes.len() <= budget.max(mx_sync::MIN_BUDGET_BYTES));
                }
            }
        }
    }
}

fn ack(session: u8, flags: u8) -> SyncMessage {
    SyncMessage {
        bytes: vec![0x06, 0x83, session, flags, 0x80],
    }
}

#[test]
fn an_acknowledgement_opens_the_next_pass_then_closes_the_session() {
    let specs: Vec<Spec> = (0..40).map(flash).chain((100..140).map(routine)).collect();
    let store = store_of(&specs);
    let mut initiator = RangeReconciler::default();
    initiator.initiate(&store, &NODE_B, 200).expect("ouverture");
    let next = initiator
        .handle(&store, &NODE_B, &ack(0, 0x02), 200)
        .expect("lecture");
    let opening = next.reply.expect("ouverture de la passe suivante");
    assert_eq!(message_priority(&opening), Ok(Priority::Immediate));
    assert_eq!(
        opening.bytes.get(2),
        Some(&1),
        "numéro neuf pour la nouvelle étape"
    );
    assert_eq!(opening.bytes.get(3), Some(&0x01));
    assert_eq!(initiator.open_sessions(), 1);
    let stale = initiator
        .handle(&store, &NODE_B, &ack(0, 0x03), 200)
        .expect("lecture");
    assert_eq!(stale, mx_ports::ReconcileStep::default());
    assert_eq!(initiator.open_sessions(), 1);
    let done = initiator
        .handle(&store, &NODE_B, &ack(1, 0x03), 200)
        .expect("lecture");
    assert_eq!(done, mx_ports::ReconcileStep::default());
    assert_eq!(initiator.open_sessions(), 0);
}

#[test]
fn a_reply_to_a_step_already_taken_is_ignored_even_when_it_differs_from_the_first() {
    let a: Vec<Spec> = (0..300).map(flash).collect();
    let b: Vec<Spec> = (0..300).map(flash).chain([flash(9_000)]).collect();
    let b_later: Vec<Spec> = b.iter().copied().chain([flash(9_001)]).collect();
    let (store_a, store_b, store_later) = (store_of(&a), store_of(&b), store_of(&b_later));
    let mut initiator = RangeReconciler::default();
    let mut responder = RangeReconciler::default();
    let request = initiator
        .initiate(&store_a, &NODE_B, 200)
        .expect("ouverture");
    let first = responder
        .handle(&store_b, &NODE_A, &request, 200)
        .expect("réponse")
        .reply
        .expect("réponse");
    let second = responder
        .handle(&store_later, &NODE_A, &request, 200)
        .expect("réponse")
        .reply
        .expect("réponse");
    assert_ne!(first, second);
    let step = initiator
        .handle(&store_a, &NODE_B, &first, 200)
        .expect("lecture");
    assert!(step.reply.is_some());
    let duplicate = initiator
        .handle(&store_a, &NODE_B, &second, 200)
        .expect("lecture");
    assert_eq!(duplicate, mx_ports::ReconcileStep::default());
}

#[test]
fn every_step_of_a_session_has_a_number_of_its_own() {
    let a: Vec<Spec> = (0..300).map(flash).collect();
    let b: Vec<Spec> = (0..300).map(flash).chain([flash(9_000)]).collect();
    let (store_a, store_b) = (store_of(&a), store_of(&b));
    let mut initiator = RangeReconciler::default();
    let mut responder = RangeReconciler::default();
    let mut message = initiator
        .initiate(&store_a, &NODE_B, 200)
        .expect("ouverture");
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..200 {
        assert!(seen.insert(mx_sync::message_session(&message).expect("session")));
        let reply = responder
            .handle(&store_b, &NODE_A, &message, 200)
            .expect("réponse")
            .reply
            .expect("réponse");
        match initiator
            .handle(&store_a, &NODE_B, &reply, 200)
            .expect("lecture")
            .reply
        {
            Some(next) => message = next,
            None => {
                assert!(
                    seen.len() >= 4,
                    "une étape au moins par message : {}",
                    seen.len()
                );
                assert_eq!(initiator.open_sessions(), 0);
                return;
            }
        }
    }
    panic!("la session ne se termine pas");
}

#[test]
fn a_reply_of_another_pass_or_with_another_fingerprint_length_is_ignored() {
    let specs: Vec<Spec> = (0..40).map(flash).collect();
    let store = store_of(&specs);
    let mut initiator = RangeReconciler::default();
    initiator.initiate(&store, &NODE_B, 200).expect("ouverture");
    for flags in [0x03, 0x06, 0x07] {
        let step = initiator
            .handle(&store, &NODE_B, &ack(0, flags), 200)
            .expect("lecture");
        assert_eq!(step, mx_ports::ReconcileStep::default(), "drapeaux {flags}");
        assert_eq!(initiator.open_sessions(), 1);
    }
    let right = initiator
        .handle(&store, &NODE_B, &ack(0, 0x02), 200)
        .expect("lecture");
    assert!(right.reply.is_some());
}

#[test]
fn sessions_are_numbered_in_order_and_the_table_never_has_zero_slots() {
    let store = store_of(&(0..5).map(flash).collect::<Vec<_>>());
    let mut initiator = RangeReconciler::new(RangeConfig::new().with_max_sessions(0));
    let first = initiator.initiate(&store, &NODE_B, 200).expect("1");
    let second = initiator.initiate(&store, &NODE_B, 200).expect("2");
    assert_eq!(first.bytes.get(2), Some(&0));
    assert_eq!(second.bytes.get(2), Some(&1));
    assert_eq!(initiator.open_sessions(), 1);
}

#[test]
fn a_budget_of_the_floor_is_what_a_smaller_budget_gets() {
    let specs: Vec<Spec> = (0..200).map(flash).collect();
    let store = store_of(&specs);
    let floor = RangeReconciler::default()
        .initiate(&store, &NODE_B, mx_sync::MIN_BUDGET_BYTES)
        .expect("ouverture");
    let below = RangeReconciler::default()
        .initiate(&store, &NODE_B, mx_sync::MIN_BUDGET_BYTES - 1)
        .expect("ouverture");
    assert_eq!(floor, below);
}

fn many_empty_ranges(pass_flag: u64) -> SyncMessage {
    let entry = |at: u64| {
        mx_core::Value::Array(vec![
            mx_core::Value::Array(vec![
                mx_core::Value::Unsigned(1_000 + at),
                mx_core::Value::Bytes(vec![]),
            ]),
            mx_core::Value::Bytes(vec![0; 16]),
        ])
    };
    let message = mx_core::Value::Array(vec![
        mx_core::Value::Unsigned(0),
        mx_core::Value::Unsigned(pass_flag),
        mx_core::Value::Array((1..=255).map(entry).collect()),
    ]);
    let mut bytes = vec![0x06];
    bytes.extend(message.encode().expect("profondeur"));
    SyncMessage { bytes }
}

#[test]
fn the_configured_work_limit_is_the_one_that_stops_the_responder() {
    let store = store_of(&(0..200).map(routine).collect::<Vec<_>>());
    let message = many_empty_ranges(1);
    let work_of = |config: RangeConfig| {
        let counting = Counting::new(&store);
        let step = RangeReconciler::new(config)
            .handle(&counting, &NODE_A, &message, 1_200)
            .expect("réponse");
        assert!(step.reply.is_some());
        counting.calls.get()
    };
    let limited = work_of(RangeConfig::new().with_work(WorkLimits::new(mx_sync::MIN_WORK_UNITS)));
    assert!(
        (mx_sync::MIN_WORK_UNITS..=mx_sync::MIN_WORK_UNITS + 4).contains(&limited),
        "{limited}"
    );
    assert_eq!(work_of(RangeConfig::default()), 255 * 2);
    assert_eq!(
        work_of(RangeConfig::new().with_work(WorkLimits::new(300))),
        300 + 2
    );
}

#[test]
fn a_message_flagged_for_the_adopter_is_refused() {
    let store = store_of(&[]);
    let message = SyncMessage {
        bytes: vec![0x06, 0x83, 0x00, 0x08, 0x80],
    };
    let mut reconciler = RangeReconciler::default();
    assert_eq!(
        Reconciler::handle(&mut reconciler, &store, &NODE_A, &message, 200),
        Err(ReconcileError::Malformed)
    );
}

/// Les entrées d'une trame `06` : la borne supérieure (HLC), ou `None` jusqu'à la fin.
fn upper_hlcs(message: &SyncMessage) -> Vec<Option<u64>> {
    let body = message.bytes.get(1..).expect("corps");
    let mx_core::Value::Array(fields) = mx_core::Value::decode(body).expect("CBOR") else {
        panic!("un tableau");
    };
    let Some(mx_core::Value::Array(entries)) = fields.get(2) else {
        panic!("des plages");
    };
    entries
        .iter()
        .map(|entry| {
            let mx_core::Value::Array(entry) = entry else {
                panic!("une entrée");
            };
            match entry.first() {
                Some(mx_core::Value::Null) => None,
                Some(mx_core::Value::Array(bound)) => match bound.first() {
                    Some(mx_core::Value::Unsigned(hlc)) => Some(*hlc),
                    other => panic!("un HLC : {other:?}"),
                },
                other => panic!("une borne : {other:?}"),
            }
        })
        .collect()
}

fn evenly_spaced(count: u64) -> Vec<Spec> {
    (0..count)
        .map(|seed| Spec {
            hlc: 1_700_000_000_000 + seed * 1_000,
            ..flash(seed)
        })
        .collect()
}

#[test]
fn a_split_of_fingerprints_keeps_the_room_of_two_more_identifiers() {
    let specs = evenly_spaced(1_000);
    let store = store_of(&specs);
    let fewer = store_of(&specs[1..]);
    for budget in [200, 233, 400] {
        let opening = RangeReconciler::default()
            .initiate(&fewer, &NODE_B, budget)
            .expect("ouverture");
        let reply = RangeReconciler::default()
            .handle(&store, &NODE_A, &opening, budget)
            .expect("réponse")
            .reply
            .expect("réponse");
        // deux identifiants de 34 o, et une part de plus n'y aurait pas laissé leur place
        assert!(
            reply.bytes.len() + 68 <= budget,
            "{budget} o : {} o",
            reply.bytes.len()
        );
    }
}

#[test]
fn a_split_fits_the_frame_and_leaves_no_uncut_rest() {
    let specs = evenly_spaced(1_000);
    let store = store_of(&specs);
    let fewer = store_of(&specs[1..]);
    for budget in [160, 200, 233, 400, 1_200] {
        let opening = RangeReconciler::default()
            .initiate(&fewer, &NODE_B, budget)
            .expect("ouverture");
        let reply = RangeReconciler::default()
            .handle(&store, &NODE_A, &opening, budget)
            .expect("réponse")
            .reply
            .expect("réponse");
        let uppers = upper_hlcs(&reply);
        assert_eq!(uppers.last(), Some(&None), "{budget} o");
        assert!(uppers.len() >= 2, "{budget} o : {uppers:?}");
        let mut lower = 0;
        let held: Vec<usize> = uppers
            .iter()
            .map(|upper| {
                let end = upper.unwrap_or(u64::MAX);
                let held = specs
                    .iter()
                    .filter(|spec| (lower..end).contains(&spec.hlc))
                    .count();
                lower = end;
                held
            })
            .collect();
        let even = specs.len() / uppers.len();
        assert!(
            held.iter().all(|held| *held <= even + even / 4 + 2),
            "{budget} o : {held:?}"
        );
    }
}

/// Vrai si le premier corps d'une ouverture est une liste d'identifiants.
fn opens_with_a_list(store: &dyn mx_ports::Store, config: RangeConfig, budget: usize) -> bool {
    let opening = RangeReconciler::new(config)
        .initiate(store, &NODE_B, budget)
        .expect("ouverture");
    let body = opening.bytes.get(1..).expect("corps");
    let mx_core::Value::Array(fields) = mx_core::Value::decode(body).expect("CBOR") else {
        panic!("un tableau");
    };
    let Some(mx_core::Value::Array(entries)) = fields.get(2) else {
        panic!("des plages");
    };
    let Some(mx_core::Value::Array(entry)) = entries.first() else {
        panic!("une entrée");
    };
    matches!(entry.get(1), Some(mx_core::Value::Array(_)))
}

#[test]
fn a_list_holds_no_more_identifiers_than_the_configured_number() {
    let five = store_of(&(0..5).map(flash).collect::<Vec<_>>());
    let six = store_of(&(0..6).map(flash).collect::<Vec<_>>());
    let capped = RangeConfig::new().with_max_listed_ids(5);
    assert!(opens_with_a_list(&five, capped, 1_200));
    assert!(!opens_with_a_list(&six, capped, 1_200));
    let none = RangeConfig::new().with_max_listed_ids(0);
    assert!(opens_with_a_list(&store_of(&[flash(1)]), none, 1_200));
    assert!(!opens_with_a_list(&five, none, 1_200));
    // Le budget de trame reste une borne : 3 identifiants à 200 o quel que soit le plafond.
    let loose = RangeConfig::new().with_max_listed_ids(usize::MAX);
    assert!(!opens_with_a_list(&five, loose, 200));
}

#[test]
fn by_default_a_list_holds_at_most_thirty_two_identifiers_however_large_the_frame() {
    let thirty_two = store_of(&(0..32).map(flash).collect::<Vec<_>>());
    let one_more = store_of(&(0..33).map(flash).collect::<Vec<_>>());
    assert!(opens_with_a_list(&thirty_two, RangeConfig::new(), 2_000));
    assert!(!opens_with_a_list(&one_more, RangeConfig::new(), 2_000));
}
