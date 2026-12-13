use mx_core::{OpId, Operation, UnixMillis};
use mx_crypto::{op_id, Ed25519Signer};
use mx_engine::{
    encode_envelope_frame, encode_parents_request_frame, Action, Engine, EngineConfig, Event,
    FrameBudget, Ingestion, LinkId, Output, ParentsRequest,
};
use mx_ports::{EntityUpdate, Frame, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    registry_enrolling, sealed, signer, state_at, stored, REFERENCE_HLC, REFERENCE_SEED,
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
