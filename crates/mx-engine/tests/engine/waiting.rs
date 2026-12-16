use std::num::NonZeroUsize;

use mx_core::{Millis, OpId, Operation, UnixMillis, VerifiedOp};
use mx_crypto::{op_id, open, open_compressed_proof, open_proof, seal_batch_proof, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_parents_request_frame, Action, Engine,
    EngineConfig, Event, FrameBody, FrameBudget, Ingestion, LinkId, Output, ParentsRequest,
    RetryLimit,
};
use mx_ports::{EntityUpdate, Frame, Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    name, read_sent, registry_enrolling, sealed, set_value, signer, state_at, stored, Observer,
    Sent, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer>;

const STATE: &str = "/t1/c42/state/track/7f3a";
const ORIGIN: LinkId = LinkId(7);
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn engine_with(configure: impl FnOnce(&mut EngineConfig)) -> TestEngine {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    configure(&mut config);
    Engine::new(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
    )
}

fn node() -> TestEngine {
    engine_with(|_| {})
}

fn op(hlc_offset: u64, parents: Vec<OpId>, payload: u8) -> Operation {
    state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + hlc_offset,
        parents,
        vec![payload],
    )
}

fn form_0(op: &Operation) -> Frame {
    encode_envelope_frame(&sealed(op, REFERENCE_SEED), 200).expect("tient")
}

fn deliver(engine: &mut TestEngine, from: LinkId, frame: Frame, now: UnixMillis) -> Output {
    engine
        .handle(Event::FrameReceived { from, frame, now })
        .expect("réception")
}

fn request_for(parents: &[OpId]) -> Frame {
    let prefixes = parents.iter().map(OpId::prefix).collect();
    let request = ParentsRequest::new(prefixes, Vec::new()).expect("une à huit références");
    encode_parents_request_frame(&request, 200).expect("tient")
}

fn update(op: &Operation) -> Action {
    Action::Publish(EntityUpdate {
        entity: op.id().clone(),
        hlc: op.hlc(),
        value: set_value(op),
    })
}

#[test]
fn a_form_0_op_without_its_parent_asks_the_origin_link_and_publishes_nothing() {
    let mut engine = node();
    let parent = op(0, Vec::new(), 1);
    let child = op(1, vec![op_id(&parent)], 2);
    let output = deliver(&mut engine, ORIGIN, form_0(&child), NOW);
    assert_eq!(
        output,
        Output {
            actions: vec![Action::Send {
                to: ORIGIN,
                frame: request_for(&[op_id(&parent)]),
            }],
            ingestions: vec![Ingestion::AwaitingParents {
                id: op_id(&child),
                missing: vec![op_id(&parent)],
            }],
        }
    );
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn the_parent_arriving_inserts_and_publishes_the_parent_then_the_child() {
    let mut engine = node();
    let parent = op(0, Vec::new(), 1);
    let child = op(1, vec![op_id(&parent)], 2);
    deliver(&mut engine, ORIGIN, form_0(&child), NOW);
    let output = deliver(&mut engine, LinkId(8), form_0(&parent), NOW);
    assert_eq!(
        output,
        Output {
            actions: vec![update(&parent), update(&child)],
            ingestions: vec![
                Ingestion::Inserted(op_id(&parent)),
                Ingestion::Inserted(op_id(&child)),
            ],
        }
    );
    assert_eq!(stored(engine.store()), 2);
}

fn neighbour_holding(ops: Vec<VerifiedOp>, frame_budget: usize) -> TestEngine {
    let mut store = MemStore::new();
    for op in ops {
        store.insert(op).expect("insertion");
    }
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(frame_budget);
    Engine::new(
        store,
        signer([0x0a; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
    )
}

fn alone(op: &Operation) -> VerifiedOp {
    open(sealed(op, REFERENCE_SEED)).expect("signature valide")
}

fn observer(engine: &TestEngine) -> Observer<'_> {
    Observer {
        keys: vec![signer(REFERENCE_SEED).public_key()],
        names: vec![name(STATE)],
        store: engine.store(),
    }
}

fn sent_to(output: &Output, link: LinkId) -> Vec<&Frame> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { to, frame } if *to == link => Some(frame),
            _ => None,
        })
        .collect()
}

#[test]
fn a_neighbour_answers_a_prefix_request_with_the_signed_alone_op_in_form_3() {
    let parent = op(0, Vec::new(), 1);
    let mut neighbour = neighbour_holding(vec![alone(&parent)], 400);
    let output = deliver(
        &mut neighbour,
        LinkId(3),
        request_for(&[op_id(&parent)]),
        NOW,
    );
    assert!(output.ingestions.is_empty());
    let frames = sent_to(&output, LinkId(3));
    let [frame] = frames.as_slice() else {
        panic!("une réponse attendue, obtenu {output:?}");
    };
    assert_eq!(output.actions.len(), 1);
    assert_eq!(
        read_sent(frame, &observer(&neighbour)),
        Sent::CompressedFull(parent)
    );
}

fn in_a_batch(ops: &[Operation], position: u32) -> VerifiedOp {
    let envelope = seal_batch_proof(ops, position, &signer(REFERENCE_SEED)).expect("lot valide");
    open_proof(envelope).expect("preuve valide")
}

#[test]
fn an_op_from_a_batch_goes_back_in_the_form_with_proof() {
    let (first, second) = (op(0, Vec::new(), 1), op(1, Vec::new(), 2));
    let held = in_a_batch(&[first, second.clone()], 1);
    let mut neighbour = neighbour_holding(vec![held.clone()], 400);
    let output = deliver(
        &mut neighbour,
        LinkId(3),
        request_for(&[op_id(&second)]),
        NOW,
    );
    let frames = sent_to(&output, LinkId(3));
    let [frame] = frames.as_slice() else {
        panic!("une réponse attendue, obtenu {output:?}");
    };
    let Ok(FrameBody::CompressedProof(proof)) = decode_frame(frame) else {
        panic!("forme 5 attendue");
    };
    assert_eq!(
        open_compressed_proof(&proof, &observer(&neighbour)),
        Ok(held)
    );
}

#[test]
fn a_neighbour_stays_silent_when_no_form_fits_the_frame_budget() {
    let parent = op(0, Vec::new(), 1);
    let mut neighbour = neighbour_holding(vec![alone(&parent)], 40);
    let output = deliver(
        &mut neighbour,
        LinkId(3),
        request_for(&[op_id(&parent)]),
        NOW,
    );
    assert_eq!(output, Output::default());
}

const DELAY: u64 = 100;

fn retrying(limit: u32) -> TestEngine {
    engine_with(|config| {
        config.parents_retry_limit = RetryLimit(limit);
        config.parents_retry_delay = Millis(DELAY);
    })
}

fn tick(engine: &mut TestEngine, at: u64) -> Output {
    engine
        .handle(Event::Tick {
            now: UnixMillis(at),
        })
        .expect("tic")
}

fn resent(parent: &Operation) -> Output {
    Output {
        actions: vec![Action::Send {
            to: ORIGIN,
            frame: request_for(&[op_id(parent)]),
        }],
        ingestions: Vec::new(),
    }
}

#[test]
fn a_request_without_answer_is_resent_at_the_tick_after_the_delay_and_the_delay_doubles() {
    let mut engine = retrying(3);
    let parent = op(0, Vec::new(), 1);
    let child = op(1, vec![op_id(&parent)], 2);
    let start = NOW.0;
    deliver(&mut engine, ORIGIN, form_0(&child), NOW);
    assert_eq!(tick(&mut engine, start + DELAY - 1), Output::default());
    assert_eq!(tick(&mut engine, start + DELAY), resent(&parent));
    let second = start + DELAY + 2 * DELAY;
    assert_eq!(tick(&mut engine, second - 1), Output::default());
    assert_eq!(tick(&mut engine, second), resent(&parent));
    let third = second + 4 * DELAY;
    assert_eq!(tick(&mut engine, third - 1), Output::default());
    assert_eq!(tick(&mut engine, third), resent(&parent));
}

#[test]
fn after_the_last_retry_the_entry_is_abandoned_and_counted() {
    let mut engine = retrying(2);
    let parent = op(0, Vec::new(), 1);
    let child = op(1, vec![op_id(&parent)], 2);
    let start = NOW.0;
    deliver(&mut engine, ORIGIN, form_0(&child), NOW);
    tick(&mut engine, start + DELAY);
    tick(&mut engine, start + 3 * DELAY);
    assert_eq!(engine.abandoned(), 0);
    let last = start + 7 * DELAY;
    assert_eq!(tick(&mut engine, last - 1), Output::default());
    assert_eq!(tick(&mut engine, last), Output::default());
    assert_eq!(engine.abandoned(), 1);
    assert_eq!(tick(&mut engine, last + 8 * DELAY), Output::default());
    assert_eq!(engine.abandoned(), 1);
    let output = deliver(&mut engine, ORIGIN, form_0(&parent), NOW);
    assert_eq!(output.ingestions, vec![Ingestion::Inserted(op_id(&parent))]);
}

#[test]
fn the_next_deadline_is_the_next_retry_due() {
    let mut engine = retrying(1);
    let parent = op(0, Vec::new(), 1);
    let child = op(1, vec![op_id(&parent)], 2);
    let start = NOW.0;
    assert_eq!(engine.next_deadline(), None);
    deliver(&mut engine, ORIGIN, form_0(&child), NOW);
    assert_eq!(engine.next_deadline(), Some(UnixMillis(start + DELAY)));
    tick(&mut engine, start + DELAY + 30);
    assert_eq!(
        engine.next_deadline(),
        Some(UnixMillis(start + DELAY + 30 + 2 * DELAY))
    );
    tick(&mut engine, start + 3 * DELAY + 30);
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn the_next_deadline_is_the_earliest_of_the_waiting_entries() {
    let mut engine = retrying(3);
    let first = op(0, vec![OpId([1; 32])], 1);
    let second = op(1, vec![OpId([2; 32])], 2);
    deliver(&mut engine, ORIGIN, form_0(&first), NOW);
    deliver(&mut engine, ORIGIN, form_0(&second), UnixMillis(NOW.0 + 50));
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + DELAY)));
    deliver(
        &mut engine,
        ORIGIN,
        form_0(&op(2, Vec::new(), 0)),
        UnixMillis(NOW.0 + 60),
    );
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + DELAY)));
}

#[test]
fn a_full_buffer_evicts_the_oldest_waiting_op() {
    let mut engine = engine_with(|config| {
        config.parents_wait_capacity = NonZeroUsize::MIN;
    });
    let (older_parent, newer_parent) = (op(0, Vec::new(), 1), op(1, Vec::new(), 2));
    let older = op(2, vec![op_id(&older_parent)], 3);
    let newer = op(3, vec![op_id(&newer_parent)], 4);
    deliver(&mut engine, ORIGIN, form_0(&older), NOW);
    deliver(&mut engine, ORIGIN, form_0(&newer), NOW);

    let after_older_parent = deliver(&mut engine, ORIGIN, form_0(&older_parent), NOW);
    assert_eq!(
        after_older_parent.ingestions,
        vec![Ingestion::Inserted(op_id(&older_parent))]
    );
    let after_newer_parent = deliver(&mut engine, ORIGIN, form_0(&newer_parent), NOW);
    assert_eq!(
        after_newer_parent.ingestions,
        vec![
            Ingestion::Inserted(op_id(&newer_parent)),
            Ingestion::Inserted(op_id(&newer)),
        ]
    );
    assert_eq!(stored(engine.store()), 3);
}
