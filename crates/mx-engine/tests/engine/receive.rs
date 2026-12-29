use mx_core::{CodecError, Envelope, Hlc, HlcError, OpId, Operation, Priority, UnixMillis};
use mx_crypto::{Ed25519Signer, OpenError};
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineConfig, Event, FrameError, Ingestion, LinkId,
    Output, Refusal,
};
use mx_ports::AllowAll;
use mx_ports::StoreError;
use std::cell::Cell;
use std::rc::Rc;

use mx_ports::{EntityUpdate, Frame, LocalWrite, Signer, Store};
use mx_store_mem::MemStore;

use crate::hex::block;
use crate::support::{
    host, name, obs_at, open_link, reference_obs, registry_enrolling, sealed, signer, stored,
    FlakyStore, REFERENCE_HLC, REFERENCE_NAME, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const OUTSIDER_SEED: [u8; 32] = [0x0b; 32];
const REFERENCE_MS: u64 = REFERENCE_HLC >> 16;
const FROM: LinkId = LinkId(7);

fn receiver() -> TestEngine {
    Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn receive(engine: &mut TestEngine, frame: Frame, now_ms: u64) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame,
            now: host(UnixMillis(now_ms)),
        })
        .expect("réception")
}

fn frame_of(op: &Operation, seed: [u8; 32]) -> Frame {
    encode_envelope_frame(&sealed(op, seed), 200).expect("tient")
}

fn reference_frame() -> Frame {
    Frame {
        bytes: block("trame-enveloppe"),
    }
}

fn reference_id() -> OpId {
    OpId(block("obs-op-id").try_into().expect("32 octets"))
}

#[test]
fn a_valid_obs_frame_is_inserted_and_published_without_relay() {
    let mut engine = receiver();
    open_link(&mut engine, LinkId(1));
    let output = receive(&mut engine, reference_frame(), REFERENCE_MS);
    assert_eq!(
        output,
        Output {
            actions: vec![Action::Publish(EntityUpdate {
                entity: name(REFERENCE_NAME),
                hlc: Hlc::from_raw(REFERENCE_HLC),
                value: vec![0x22; 32],
            })],
            ingestions: vec![Ingestion::Inserted(reference_id())],
        }
    );
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn the_same_frame_received_twice_is_already_present_the_second_time() {
    let mut engine = receiver();
    receive(&mut engine, reference_frame(), REFERENCE_MS);
    let second = receive(&mut engine, reference_frame(), REFERENCE_MS);
    assert_eq!(
        second,
        Output {
            actions: Vec::new(),
            ingestions: vec![Ingestion::AlreadyPresent(reference_id())],
        }
    );
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn an_older_obs_arriving_after_a_newer_one_is_neither_published_nor_kept() {
    let mut engine = receiver();
    let newer = obs_at(REFERENCE_SEED, REFERENCE_NAME, REFERENCE_HLC + 10, vec![2]);
    let older = obs_at(REFERENCE_SEED, REFERENCE_NAME, REFERENCE_HLC, vec![1]);
    receive(&mut engine, frame_of(&newer, REFERENCE_SEED), REFERENCE_MS);
    let output = receive(&mut engine, frame_of(&older, REFERENCE_SEED), REFERENCE_MS);
    assert!(output.actions.is_empty());
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::AlreadyPresent(_)]
    ));
    assert_eq!(stored(engine.store()), 1);
    assert_eq!(
        engine
            .store()
            .latest_obs(&name(REFERENCE_NAME))
            .expect("lecture")
            .map(|op| op.op().hlc()),
        Some(Hlc::from_raw(REFERENCE_HLC + 10))
    );
}

#[test]
fn a_newer_obs_is_published_and_replaces_the_older_one() {
    let mut engine = receiver();
    let older = obs_at(REFERENCE_SEED, REFERENCE_NAME, REFERENCE_HLC, vec![1]);
    let newer = obs_at(REFERENCE_SEED, REFERENCE_NAME, REFERENCE_HLC + 10, vec![2]);
    receive(&mut engine, frame_of(&older, REFERENCE_SEED), REFERENCE_MS);
    let output = receive(&mut engine, frame_of(&newer, REFERENCE_SEED), REFERENCE_MS);
    assert_eq!(
        output.actions,
        vec![Action::Publish(EntityUpdate {
            entity: name(REFERENCE_NAME),
            hlc: Hlc::from_raw(REFERENCE_HLC + 10),
            value: vec![2],
        })]
    );
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert_eq!(stored(engine.store()), 1);
    let again = receive(&mut engine, frame_of(&older, REFERENCE_SEED), REFERENCE_MS);
    assert!(again.actions.is_empty());
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn an_author_missing_from_the_registry_waits_without_insertion() {
    let mut engine = receiver();
    let op = obs_at(OUTSIDER_SEED, REFERENCE_NAME, REFERENCE_HLC, vec![1]);
    let output = receive(&mut engine, frame_of(&op, OUTSIDER_SEED), REFERENCE_MS);
    assert!(output.actions.is_empty());
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::AwaitingReferences { .. }]
    ));
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn an_obs_hlc_exactly_at_the_drift_limit_is_accepted_and_one_millisecond_beyond_is_refused() {
    let at_limit = obs_at(
        REFERENCE_SEED,
        REFERENCE_NAME,
        (REFERENCE_MS + 600_000) << 16,
        vec![1],
    );
    let mut engine = receiver();
    let output = receive(
        &mut engine,
        frame_of(&at_limit, REFERENCE_SEED),
        REFERENCE_MS,
    );
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    let beyond = obs_at(
        REFERENCE_SEED,
        REFERENCE_NAME,
        (REFERENCE_MS + 600_001) << 16,
        vec![1],
    );
    let mut engine = receiver();
    let output = receive(&mut engine, frame_of(&beyond, REFERENCE_SEED), REFERENCE_MS);
    assert_eq!(
        output,
        Output {
            actions: Vec::new(),
            ingestions: vec![Ingestion::Refused(Refusal::Clock(
                HlcError::DriftExceeded {
                    remote: Hlc::from_raw((REFERENCE_MS + 600_001) << 16),
                    now: UnixMillis(REFERENCE_MS),
                    max_drift_ms: 600_000,
                }
            ))],
        }
    );
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn a_tampered_signature_is_refused_without_insertion() {
    let mut frame = reference_frame();
    let last = frame.bytes.len() - 1;
    frame.bytes[last] ^= 0x01;
    let mut engine = receiver();
    let output = receive(&mut engine, frame, REFERENCE_MS);
    assert_eq!(
        output.ingestions,
        vec![Ingestion::Refused(Refusal::Unverified(
            OpenError::InvalidSignature
        ))]
    );
    assert!(output.actions.is_empty());
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn a_batch_envelope_with_a_bad_root_signature_is_refused() {
    let op = reference_obs();
    let envelope = Envelope::Batch {
        ops: vec![op],
        root_signature: mx_core::Signature([0; 64]),
    };
    let mut engine = receiver();
    let output = receive(
        &mut engine,
        encode_envelope_frame(&envelope, 200).expect("tient"),
        REFERENCE_MS,
    );
    assert_eq!(
        output.ingestions,
        vec![Ingestion::Refused(Refusal::Unverified(
            OpenError::InvalidSignature
        ))]
    );
}

#[test]
fn malformed_frames_are_refused_with_the_frame_error() {
    let mut engine = receiver();
    let empty = receive(&mut engine, Frame { bytes: Vec::new() }, REFERENCE_MS);
    assert_eq!(
        empty.ingestions,
        vec![Ingestion::Refused(Refusal::Frame(FrameError::Empty))]
    );
    let unknown = receive(&mut engine, Frame { bytes: vec![0x42] }, REFERENCE_MS);
    assert_eq!(
        unknown.ingestions,
        vec![Ingestion::Refused(Refusal::Frame(FrameError::UnknownType(
            0x42
        )))]
    );
    let truncated = receive(
        &mut engine,
        Frame {
            bytes: vec![0x00, 0x84],
        },
        REFERENCE_MS,
    );
    assert!(matches!(
        truncated.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::Frame(FrameError::Envelope(
            CodecError::Malformed
        )))]
    ));
}

#[test]
fn a_local_write_after_a_reception_gets_an_hlc_above_the_received_one() {
    let mut engine = receiver();
    let ahead = obs_at(
        REFERENCE_SEED,
        REFERENCE_NAME,
        (REFERENCE_MS + 3_000) << 16,
        vec![1],
    );
    receive(&mut engine, frame_of(&ahead, REFERENCE_SEED), REFERENCE_MS);
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name("/t1/c42/obs/track/aaaa"),
                priority: Priority::Routine,
                payload: vec![9],
            },
            now: host(UnixMillis(REFERENCE_MS)),
        })
        .expect("écriture");
    assert!(matches!(
        output.actions.first(),
        Some(Action::Publish(update)) if update.hlc == Hlc::from_raw(((REFERENCE_MS + 3_000) << 16) + 2)
    ));
}

#[test]
fn a_refused_frame_does_not_move_the_local_clock() {
    let mut engine = receiver();
    let outsider = obs_at(
        OUTSIDER_SEED,
        REFERENCE_NAME,
        (REFERENCE_MS + 3_000) << 16,
        vec![1],
    );
    receive(
        &mut engine,
        frame_of(&outsider, OUTSIDER_SEED),
        REFERENCE_MS,
    );
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name("/t1/c42/obs/track/aaaa"),
                priority: Priority::Routine,
                payload: vec![9],
            },
            now: host(UnixMillis(REFERENCE_MS)),
        })
        .expect("écriture");
    assert!(matches!(
        output.actions.first(),
        Some(Action::Publish(update)) if update.hlc == Hlc::from_raw(REFERENCE_HLC)
    ));
}

#[test]
fn a_commit_is_asked_of_the_store_and_its_failure_is_returned() {
    let fail = Rc::new(Cell::new(false));
    let mut engine = Engine::with_access(
        FlakyStore::new(Rc::clone(&fail)),
        signer(RECEIVER_SEED),
        registry_enrolling(&[]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    assert_eq!(engine.commit(), Ok(()));
    fail.set(true);
    assert_eq!(engine.commit(), Err(StoreError::Corrupted));
}

#[test]
fn a_reception_whose_insertion_fails_does_not_move_the_local_clock() {
    let fail = Rc::new(Cell::new(true));
    let mut engine = Engine::with_access(
        FlakyStore::new(Rc::clone(&fail)),
        signer(RECEIVER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let ahead = obs_at(
        REFERENCE_SEED,
        REFERENCE_NAME,
        (REFERENCE_MS + 3_000) << 16,
        vec![1],
    );
    let failed = engine.handle(Event::FrameReceived {
        peer: mx_core::NodeId([0; 32]),
        from: FROM,
        frame: frame_of(&ahead, REFERENCE_SEED),
        now: host(UnixMillis(REFERENCE_MS)),
    });
    assert!(matches!(failed, Err(mx_engine::EngineError::Store(_))));
    fail.set(false);
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name("/t1/c42/obs/track/aaaa"),
                priority: Priority::Routine,
                payload: vec![9],
            },
            now: host(UnixMillis(REFERENCE_MS)),
        })
        .expect("écriture");
    assert!(matches!(
        output.actions.first(),
        Some(Action::Publish(update)) if update.hlc == Hlc::from_raw(REFERENCE_HLC)
    ));
}

#[test]
fn a_valid_parents_request_gives_an_empty_output_and_leaves_the_engine_unchanged() {
    let mut engine = receiver();
    receive(&mut engine, reference_frame(), REFERENCE_MS);
    let before = stored(engine.store());
    let output = receive(
        &mut engine,
        Frame {
            bytes: block("demande-mixte"),
        },
        REFERENCE_MS,
    );
    assert_eq!(output, Output::default());
    assert_eq!(stored(engine.store()), before);
}

#[test]
fn a_malformed_parents_request_is_refused() {
    let mut engine = receiver();
    let output = receive(
        &mut engine,
        Frame {
            bytes: vec![0x01, 0x82, 0x80, 0x80],
        },
        REFERENCE_MS,
    );
    assert_eq!(
        output.ingestions,
        vec![Ingestion::Refused(Refusal::Frame(FrameError::EmptyRequest))]
    );
    assert!(output.actions.is_empty());
}
