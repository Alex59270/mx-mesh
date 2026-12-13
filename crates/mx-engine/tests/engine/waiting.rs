use mx_core::{OpId, Operation, UnixMillis, VerifiedOp};
use mx_crypto::{op_id, open, open_compressed_proof, open_proof, seal_batch_proof, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_parents_request_frame, Action, Engine,
    EngineConfig, Event, FrameBody, FrameBudget, Ingestion, LinkId, Output, ParentsRequest,
};
use mx_ports::{EntityUpdate, Frame, Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    name, read_sent, registry_enrolling, sealed, signer, state_at, stored, Observer, Sent,
    REFERENCE_HLC, REFERENCE_SEED,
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
        value: op.payload().to_vec(),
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
