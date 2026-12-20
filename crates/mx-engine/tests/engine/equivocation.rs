use mx_core::{OpId, Operation, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{encode_envelope_frame, Engine, EngineConfig, Event, Ingestion, LinkId, Output};
use mx_ports::Signer;
use mx_store_mem::MemStore;

use crate::support::{registry_enrolling, sealed, signer, state_at, REFERENCE_HLC, REFERENCE_SEED};

type TestEngine = Engine<MemStore, Ed25519Signer>;

const STATE: &str = "/t1/c42/state/track/7f3a";
const OTHER_STATE: &str = "/t1/c42/state/track/9999";
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn author(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn node() -> TestEngine {
    Engine::new(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[author(REFERENCE_SEED), author(OTHER_SEED)]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
    )
}

fn receive(engine: &mut TestEngine, op: &Operation, seed: [u8; 32]) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame: encode_envelope_frame(&sealed(op, seed), 200).expect("tient"),
            now: NOW,
        })
        .expect("réception")
}

fn inserted_id(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("une insertion attendue, obtenu {other:?}"),
    }
}

fn root(seed: [u8; 32], entity: &str, offset: u64, payload: u8) -> Operation {
    state_at(
        seed,
        entity,
        REFERENCE_HLC + offset,
        Vec::new(),
        vec![payload],
    )
}

#[test]
fn two_concurrent_ops_of_one_author_count_one_equivocation_for_that_author() {
    let mut engine = node();
    receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 1, 1),
        REFERENCE_SEED,
    );
    receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 2, 2),
        REFERENCE_SEED,
    );
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 1);
    assert_eq!(engine.equivocations(&author(OTHER_SEED)), 0);
}

#[test]
fn concurrent_ops_of_two_different_authors_count_no_equivocation() {
    let mut engine = node();
    receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 1, 1),
        REFERENCE_SEED,
    );
    receive(&mut engine, &root(OTHER_SEED, STATE, 2, 2), OTHER_SEED);
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);
    assert_eq!(engine.equivocations(&author(OTHER_SEED)), 0);
}

#[test]
fn a_chain_by_one_author_counts_no_equivocation() {
    let mut engine = node();
    let first = receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 1, 1),
        REFERENCE_SEED,
    );
    let second = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 2,
        vec![inserted_id(&first)],
        vec![2],
    );
    receive(&mut engine, &second, REFERENCE_SEED);
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);
}

#[test]
fn the_same_op_received_twice_counts_no_equivocation() {
    let mut engine = node();
    let op = root(REFERENCE_SEED, STATE, 1, 1);
    receive(&mut engine, &op, REFERENCE_SEED);
    receive(&mut engine, &op, REFERENCE_SEED);
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);
}

#[test]
fn ops_of_one_author_on_two_entities_count_no_equivocation() {
    let mut engine = node();
    receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 1, 1),
        REFERENCE_SEED,
    );
    receive(
        &mut engine,
        &root(REFERENCE_SEED, OTHER_STATE, 2, 2),
        REFERENCE_SEED,
    );
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);
}
