use mx_core::{DataClass, Hlc, OpId, Operation, Priority, UnixMillis, VerifiedOp};
use mx_crypto::{Ed25519Signer, VerifyEquivocation};
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineError, Event, FrameBudget, FrameError, Ingestion,
    LinkId, Output, Refusal,
};
use mx_ports::AllowAll;
use mx_ports::{EntityUpdate, Frame, LocalWrite, Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    name, open_link, read_sent_all, registry_enrolling, sealed, set, signer, state_at, stored,
    stored_ops, FlakyStore, Observer, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const STATE: &str = "/t1/c42/state/track/7f3a";
const OTHER_STATE: &str = "/t1/c42/state/track/9999";
const WRITER_SEED: [u8; 32] = [0x09; 32];
const NOW_MS: u64 = REFERENCE_HLC >> 16;
const NOW: UnixMillis = UnixMillis(NOW_MS);

fn node() -> TestEngine {
    let mut config = crate::support::quiet_config();
    config.frame_budget = FrameBudget(400);
    Engine::with_access(
        MemStore::new(),
        signer(WRITER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn state_write(payload: u8) -> LocalWrite {
    LocalWrite {
        entity: name(STATE),
        priority: Priority::Routine,
        payload: set(&[payload]),
    }
}

fn write(engine: &mut TestEngine, payload: u8) -> Output {
    let mut output = engine
        .handle(Event::LocalWrite {
            write: state_write(payload),
            now: NOW,
        })
        .expect("écriture");
    let tick = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: mx_core::Millis(NOW.0),
        })
        .expect("Tick");
    output.actions.extend(tick.actions);
    output.ingestions.extend(tick.ingestions);
    output
}

fn frame_of(op: &Operation) -> Frame {
    encode_envelope_frame(&sealed(op, REFERENCE_SEED), 200).expect("tient")
}

fn receive(engine: &mut TestEngine, op: &Operation) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame: frame_of(op),
            now: NOW,
        })
        .expect("réception")
}

fn root(hlc_offset: u64, payload: u8) -> Operation {
    state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + hlc_offset,
        Vec::new(),
        vec![payload],
    )
}

fn inserted_id(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("une insertion attendue, obtenu {other:?}"),
    }
}

fn op_of(engine: &TestEngine, id: OpId) -> VerifiedOp {
    Store::get(engine.store(), &id)
        .expect("lecture")
        .expect("opération stockée")
}

fn with_four_heads() -> (TestEngine, Vec<OpId>) {
    let mut engine = node();
    let heads = (0..4)
        .map(|i| {
            inserted_id(&receive(
                &mut engine,
                &root(i, u8::try_from(i).expect("petit")),
            ))
        })
        .collect::<Vec<_>>();
    (engine, heads)
}

fn sent_ops(engine: &TestEngine, output: &Output) -> Vec<Operation> {
    let observer = Observer {
        keys: vec![signer(WRITER_SEED).public_key()],
        names: vec![name(STATE)],
        store: engine.store(),
    };
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame),
            _ => None,
        })
        .flat_map(|frame| read_sent_all(frame, &observer))
        .map(|sent| sent.op().clone())
        .collect()
}

#[test]
fn the_first_state_write_of_an_entity_has_no_parent_and_is_published_and_stored() {
    let mut engine = node();
    let output = write(&mut engine, 5);
    let id = inserted_id(&output);
    assert!(op_of(&engine, id).op().parents().is_empty());
    assert_eq!(
        output.actions,
        vec![Action::Publish(EntityUpdate {
            entity: name(STATE),
            hlc: Hlc::from_raw(REFERENCE_HLC),
            value: vec![5],
        })]
    );
}

#[test]
fn two_successive_state_writes_form_a_chain() {
    let mut engine = node();
    let first = inserted_id(&write(&mut engine, 1));
    let second = inserted_id(&write(&mut engine, 2));
    assert_eq!(op_of(&engine, second).op().parents(), [first]);
    assert_eq!(
        Store::heads(engine.store(), &name(STATE)).expect("têtes"),
        [second]
    );
}

#[test]
fn a_state_write_cites_the_known_heads_up_to_three_in_a_single_operation() {
    let mut engine = node();
    let heads: Vec<OpId> = (0..3)
        .map(|i| inserted_id(&receive(&mut engine, &root(i, 1))))
        .collect();
    let output = write(&mut engine, 9);
    let mut expected = heads;
    expected.sort();
    assert_eq!(
        op_of(&engine, inserted_id(&output)).op().parents(),
        expected
    );
    assert_eq!(stored(engine.store()), 4);
}

#[test]
fn with_four_known_heads_the_write_is_a_cascade_of_at_most_three_parents_ending_in_one_head() {
    let (mut engine, heads) = with_four_heads();
    let output = write(&mut engine, 9);
    let last = inserted_id(&output);
    let heads_after = Store::heads(engine.store(), &name(STATE)).expect("têtes");
    assert_eq!(heads_after, [last]);
    let all = stored_ops(engine.store());
    assert_eq!(all.len(), 6);
    assert!(all.iter().all(|op| op.op().parents().len() <= 3));
    let merge: Vec<&VerifiedOp> = all
        .iter()
        .filter(|op| !heads.contains(&op.id()) && op.id() != last)
        .collect();
    let [merge] = merge.as_slice() else {
        panic!("une opération de fusion attendue");
    };
    let mut first_three = heads.clone();
    first_three.sort();
    first_three.truncate(3);
    assert_eq!(merge.op().parents(), first_three);
    let final_parents: Vec<OpId> = {
        let mut rest: Vec<OpId> = heads
            .iter()
            .copied()
            .filter(|head| !merge.op().parents().contains(head))
            .collect();
        rest.push(merge.id());
        rest.sort();
        rest
    };
    assert_eq!(op_of(&engine, last).op().parents(), final_parents);
}

#[test]
fn a_cascade_publishes_only_the_write_and_sends_each_operation_in_causal_order() {
    let (mut engine, _) = with_four_heads();
    open_link(&mut engine, LinkId(1));
    let output = write(&mut engine, 9);
    let publishes: Vec<&Action> = output
        .actions
        .iter()
        .filter(|action| matches!(action, Action::Publish(_)))
        .collect();
    assert_eq!(publishes.len(), 1);
    assert!(matches!(
        publishes.first(),
        Some(Action::Publish(update)) if update.value == vec![9]
    ));
    let sent = sent_ops(&engine, &output);
    assert_eq!(sent.len(), 2);
    let [merge, last] = sent.as_slice() else {
        panic!("deux opérations émises");
    };
    assert!(merge.payload().is_empty());
    assert_eq!(last.payload(), set(&[9]));
    assert!(merge.hlc() < last.hlc());
    assert_eq!(last.class(), DataClass::State);
}

#[test]
fn a_long_cascade_of_six_heads_still_ends_in_one_head_with_bounded_parents() {
    let mut engine = node();
    for i in 0..6 {
        receive(&mut engine, &root(i, 1));
    }
    let output = write(&mut engine, 9);
    let last = inserted_id(&output);
    assert_eq!(
        Store::heads(engine.store(), &name(STATE)).expect("têtes"),
        [last]
    );
    assert!(stored_ops(engine.store())
        .iter()
        .all(|op| op.op().parents().len() <= 3));
    assert_eq!(stored(engine.store()), 6 + 3);
}

#[test]
fn a_cascade_beyond_the_frame_budget_stores_nothing() {
    let mut config = crate::support::quiet_config();
    config.frame_budget = FrameBudget(10);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(WRITER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    for i in 0..4 {
        receive(&mut engine, &root(i, 1));
    }
    let result = engine.handle(Event::LocalWrite {
        write: state_write(1),
        now: NOW,
    });
    assert!(matches!(
        result,
        Err(EngineError::Frame(FrameError::TooLarge { budget: 10, .. }))
    ));
    assert_eq!(stored(engine.store()), 4);
}

#[test]
fn a_state_write_whose_insertion_fails_reports_the_store_error() {
    let fail = std::rc::Rc::new(std::cell::Cell::new(true));
    let mut engine = Engine::with_access(
        FlakyStore::new(std::rc::Rc::clone(&fail)),
        signer(WRITER_SEED),
        registry_enrolling(&[]),
        crate::support::quiet_config(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let result = engine.handle(Event::LocalWrite {
        write: state_write(1),
        now: NOW,
    });
    assert!(matches!(result, Err(EngineError::Store(_))));
}

#[test]
fn an_order_write_is_still_refused() {
    let mut engine = node();
    let result = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: name("/t1/c42/order/track/7f3a"),
            priority: Priority::Routine,
            payload: Vec::new(),
        },
        now: NOW,
    });
    assert_eq!(result, Err(EngineError::UnsupportedClass(DataClass::Order)));
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn a_received_root_state_op_is_inserted_and_published_with_its_content_and_hlc() {
    let mut engine = node();
    let op = root(0, 7);
    let output = receive(&mut engine, &op);
    assert_eq!(
        output.actions,
        vec![Action::Publish(EntityUpdate {
            entity: name(STATE),
            hlc: Hlc::from_raw(REFERENCE_HLC),
            value: vec![7],
        })]
    );
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn a_received_state_child_whose_parent_is_present_replaces_it_as_the_head() {
    let mut engine = node();
    let parent = root(0, 1);
    let parent_id = inserted_id(&receive(&mut engine, &parent));
    let child = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 1,
        vec![parent_id],
        vec![2],
    );
    let output = receive(&mut engine, &child);
    assert!(matches!(
        output.actions.as_slice(),
        [Action::Publish(update)] if update.value == vec![2] && update.hlc == Hlc::from_raw(REFERENCE_HLC + 1)
    ));
    let child_id = inserted_id(&output);
    assert_eq!(
        Store::heads(engine.store(), &name(STATE)).expect("têtes"),
        [child_id]
    );
}

#[test]
fn a_received_concurrent_state_op_older_than_the_stored_one_is_stored_without_publication() {
    let mut engine = node();
    receive(&mut engine, &root(10, 2));
    let output = receive(&mut engine, &root(0, 1));
    let [Action::Equivocation(proof)] = output.actions.as_slice() else {
        panic!(
            "preuve d'équivoque attendue sans publication, obtenu {:?}",
            output.actions
        );
    };
    assert_eq!(proof.verify(), Ok(()));
    assert_eq!(stored(engine.store()), 2);
}

#[test]
fn a_state_op_received_twice_is_already_present_the_second_time() {
    let mut engine = node();
    let op = root(0, 1);
    let first = receive(&mut engine, &op);
    let second = receive(&mut engine, &op);
    assert_eq!(
        second,
        Output {
            actions: Vec::new(),
            ingestions: vec![Ingestion::AlreadyPresent(inserted_id(&first))],
        }
    );
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn a_state_op_citing_a_parent_of_another_entity_is_refused() {
    let mut engine = node();
    let foreign_id = inserted_id(&receive(
        &mut engine,
        &state_at(
            REFERENCE_SEED,
            OTHER_STATE,
            REFERENCE_HLC,
            Vec::new(),
            vec![1],
        ),
    ));
    let child = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 1,
        vec![foreign_id],
        vec![2],
    );
    let output = receive(&mut engine, &child);
    assert_eq!(
        output.ingestions,
        vec![Ingestion::Refused(Refusal::ForeignParent {
            parent: foreign_id,
            entity: name(STATE),
        })]
    );
    assert!(output.actions.is_empty());
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn a_refused_state_op_does_not_move_the_local_clock() {
    let mut engine = node();
    let orphan = state_at(
        REFERENCE_SEED,
        STATE,
        (NOW_MS + 3_000) << 16,
        vec![OpId([0xee; 32])],
        vec![1],
    );
    receive(&mut engine, &orphan);
    let output = write(&mut engine, 1);
    assert!(matches!(
        output.actions.as_slice(),
        [Action::Publish(update)] if update.hlc == Hlc::from_raw(REFERENCE_HLC)
    ));
}

#[test]
fn a_received_order_op_is_refused_as_unsupported() {
    let mut engine = node();
    let op = Operation::new(
        name("/t1/c42/order/track/7f3a"),
        Vec::new(),
        Hlc::from_raw(REFERENCE_HLC),
        signer(REFERENCE_SEED).public_key(),
        Priority::Routine,
        vec![1],
    )
    .expect("order sans parent");
    let output = receive(&mut engine, &op);
    assert_eq!(
        output.ingestions,
        vec![Ingestion::Refused(Refusal::UnsupportedClass(
            DataClass::Order
        ))]
    );
    assert!(output.actions.is_empty());
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn the_writer_key_is_the_engine_signer() {
    let mut engine = node();
    let id = inserted_id(&write(&mut engine, 1));
    assert_eq!(
        op_of(&engine, id).op().author(),
        signer(WRITER_SEED).public_key()
    );
}
