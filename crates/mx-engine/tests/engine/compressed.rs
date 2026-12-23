use mx_core::{Operation, Signature, UnixMillis, VerifiedOp};
use mx_crypto::{
    author_fingerprint, compress, compress_batch, compress_proof, compress_short, name_short_id,
    seal_batch, seal_batch_proof, Ed25519Signer, ResolveError,
};
use mx_engine::{
    encode_compressed_frame, Action, Engine, EngineConfig, EngineError, Event, Ingestion, LinkId,
    MissingData, Output, Refusal,
};
use mx_ports::AllowAll;
use mx_ports::{Frame, Signer, Store, StoreError};
use mx_store_mem::MemStore;

use crate::support::{
    host, name, obs_at, open_link, registry_enrolling, sealed, signer, state_at, stored,
    FlakyStore, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const OBS: &str = "/t1/c42/obs/track/7f3a";
const OTHER_OBS: &str = "/t1/c42/obs/track/9999";
const STATE: &str = "/t1/c42/state/track/7f3a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn receiver() -> TestEngine {
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link(&mut engine, LinkId(7));
    engine
}

fn deliver(engine: &mut TestEngine, frame: Frame) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

fn raw(body: &[u8]) -> Frame {
    Frame {
        bytes: [&[0x00][..], body].concat(),
    }
}

fn author() -> Ed25519Signer {
    signer(REFERENCE_SEED)
}

fn obs(entity: &str, offset: u64) -> Operation {
    obs_at(
        REFERENCE_SEED,
        entity,
        REFERENCE_HLC + offset,
        vec![0x22; 32],
    )
}

fn full_frame(op: &Operation) -> Frame {
    let unit = compress(&sealed(op, REFERENCE_SEED)).expect("compressible");
    encode_compressed_frame(&unit, 200).expect("tient")
}

fn short_frame(op: &Operation) -> Frame {
    let unit = compress_short(&sealed(op, REFERENCE_SEED)).expect("compressible");
    encode_compressed_frame(&unit, 200).expect("tient")
}

fn id_of(op: &Operation) -> mx_core::OpId {
    mx_crypto::op_id(op)
}

fn refusal(output: &Output) -> &Refusal {
    match output.ingestions.as_slice() {
        [Ingestion::Refused(refusal)] => refusal,
        other => panic!("un refus attendu, obtenu {other:?}"),
    }
}

fn awaiting(output: &Output) -> &MissingData {
    match output.ingestions.as_slice() {
        [Ingestion::AwaitingReferences { missing, .. }] => missing,
        other => panic!("une attente de références attendue, obtenu {other:?}"),
    }
}

fn published(output: &Output) -> usize {
    output
        .actions
        .iter()
        .filter(|action| matches!(action, Action::Publish(_)))
        .count()
}

#[test]
fn every_form_from_0_to_5_is_opened_inserted_and_published() {
    let op = obs(OBS, 0);
    let id = id_of(&op);
    let unit = sealed(&op, REFERENCE_SEED);
    let batch = seal_batch(std::slice::from_ref(&op), &author()).expect("lot");
    let proof = seal_batch_proof(std::slice::from_ref(&op), 0, &author()).expect("preuve");
    let frames = [
        ("0", raw(&unit.encode())),
        ("1", raw(&batch.encode())),
        ("2", raw(&proof.encode())),
        ("3", full_frame(&op)),
        (
            "4",
            raw(&compress_batch(&batch).expect("compressible").encode()),
        ),
        (
            "5",
            raw(&compress_proof(&proof).expect("compressible").encode()),
        ),
    ];
    for (form, frame) in frames {
        let mut engine = receiver();
        let output = deliver(&mut engine, frame);
        assert_eq!(
            output.ingestions,
            vec![Ingestion::Inserted(id)],
            "forme {form}"
        );
        assert_eq!(published(&output), 1, "forme {form}");
        assert_eq!(stored(engine.store()), 1, "forme {form}");
    }
}

#[test]
fn a_batch_frame_ingests_each_operation_in_wire_order() {
    let ops = [obs(OBS, 0), obs(OTHER_OBS, 1)];
    let batch = seal_batch(&ops, &author()).expect("lot");
    let compressed = compress_batch(&batch).expect("compressible");
    for body in [batch.encode(), compressed.encode()] {
        let mut engine = receiver();
        let output = deliver(&mut engine, raw(&body));
        assert_eq!(
            output.ingestions,
            ops.iter()
                .map(|op| Ingestion::Inserted(id_of(op)))
                .collect::<Vec<_>>()
        );
        assert_eq!(published(&output), 2);
    }
}

#[test]
fn a_compressed_batch_resolves_a_parent_that_is_an_earlier_entry() {
    let root = state_at(REFERENCE_SEED, STATE, REFERENCE_HLC, Vec::new(), vec![1]);
    let child = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 1,
        vec![id_of(&root)],
        vec![2],
    );
    let batch = seal_batch(&[root.clone(), child.clone()], &author()).expect("lot");
    let compressed = compress_batch(&batch).expect("compressible");
    let mut engine = receiver();
    let output = deliver(&mut engine, raw(&compressed.encode()));
    assert_eq!(
        output.ingestions,
        vec![
            Ingestion::Inserted(id_of(&root)),
            Ingestion::Inserted(id_of(&child))
        ]
    );
}

#[test]
fn a_short_name_not_yet_learned_waits_as_missing_data_and_nothing_is_stored() {
    let op = obs(OBS, 0);
    let mut engine = receiver();
    let output = deliver(&mut engine, short_frame(&op));
    assert_eq!(
        awaiting(&output),
        &MissingData {
            names: vec![name_short_id(&name(OBS))],
            authors: Vec::new(),
            parents: Vec::new(),
        }
    );
    assert_eq!(output.actions.len(), 1);
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn a_short_name_is_resolved_once_the_full_name_was_received() {
    let mut engine = receiver();
    deliver(&mut engine, full_frame(&obs(OBS, 0)));
    let second = obs(OBS, 1);
    let output = deliver(&mut engine, short_frame(&second));
    assert_eq!(output.ingestions, vec![Ingestion::Inserted(id_of(&second))]);
    assert_eq!(published(&output), 1);
}

#[test]
fn a_name_in_a_refused_frame_is_not_learned() {
    let mut engine = receiver();
    let unit = compress(&sealed(&obs(OBS, 0), REFERENCE_SEED)).expect("compressible");
    let mut tampered = unit.encode();
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    deliver(&mut engine, raw(&tampered));
    let output = deliver(&mut engine, short_frame(&obs(OBS, 1)));
    assert_eq!(awaiting(&output).names.len(), 1);
}

#[test]
fn an_author_without_an_enrolled_key_waits_as_missing_data() {
    let stranger = signer([0x44; 32]);
    let op = Operation::new(
        name(OBS),
        Vec::new(),
        mx_core::Hlc::from_raw(REFERENCE_HLC),
        stranger.public_key(),
        mx_core::Priority::Routine,
        vec![1],
    )
    .expect("obs");
    let unit = compress(&mx_crypto::seal(&op, &stranger).expect("scellé")).expect("compressible");
    let mut engine = receiver();
    let output = deliver(
        &mut engine,
        encode_compressed_frame(&unit, 200).expect("tient"),
    );
    assert_eq!(
        awaiting(&output),
        &MissingData {
            names: Vec::new(),
            authors: vec![author_fingerprint(&stranger.public_key())],
            parents: Vec::new(),
        }
    );
}

#[test]
fn a_parent_prefix_is_resolved_in_the_journal() {
    let root = state_at(REFERENCE_SEED, STATE, REFERENCE_HLC, Vec::new(), vec![1]);
    let child = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 1,
        vec![id_of(&root)],
        vec![2],
    );
    let mut engine = receiver();
    let first = deliver(&mut engine, full_frame(&root));
    assert_eq!(first.ingestions, vec![Ingestion::Inserted(id_of(&root))]);
    let output = deliver(&mut engine, short_frame(&child));
    assert_eq!(output.ingestions, vec![Ingestion::Inserted(id_of(&child))]);
    let stored_child: VerifiedOp = Store::get(engine.store(), &id_of(&child))
        .expect("lecture")
        .expect("stockée");
    assert_eq!(stored_child.op().parents(), [id_of(&root)]);
}

#[test]
fn a_parent_absent_from_the_journal_waits_as_missing_data_by_prefix() {
    let root = state_at(REFERENCE_SEED, STATE, REFERENCE_HLC, Vec::new(), vec![1]);
    let child = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 1,
        vec![id_of(&root)],
        vec![2],
    );
    let mut engine = receiver();
    let output = deliver(&mut engine, full_frame(&child));
    assert_eq!(
        awaiting(&output),
        &MissingData {
            names: Vec::new(),
            authors: Vec::new(),
            parents: vec![id_of(&root).prefix()],
        }
    );
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn a_compressed_frame_with_a_bad_signature_is_refused_and_never_guessed() {
    let mut engine = receiver();
    let unit = compress(&sealed(&obs(OBS, 0), REFERENCE_SEED)).expect("compressible");
    let forged = mx_core::CompressedUnit::new(
        &obs(OBS, 0),
        mx_core::NameRef::Full(name(OBS)),
        author_fingerprint(&author().public_key()),
        Signature([0x5a; 64]),
    );
    assert_ne!(forged, unit);
    let output = deliver(
        &mut engine,
        encode_compressed_frame(&forged, 200).expect("tient"),
    );
    assert_eq!(
        refusal(&output),
        &Refusal::Resolve(ResolveError::InvalidSignature)
    );
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn a_compressed_order_operation_is_refused_as_unsupported() {
    let op = obs_at(
        REFERENCE_SEED,
        "/t1/c42/order/track/7f3a",
        REFERENCE_HLC,
        vec![1],
    );
    let mut engine = receiver();
    let output = deliver(&mut engine, full_frame(&op));
    assert_eq!(
        refusal(&output),
        &Refusal::UnsupportedClass(mx_core::DataClass::Order)
    );
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn a_store_failure_while_resolving_a_parent_is_an_engine_error_not_missing_data() {
    let root = state_at(REFERENCE_SEED, STATE, REFERENCE_HLC, Vec::new(), vec![1]);
    let child = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 1,
        vec![id_of(&root)],
        vec![2],
    );
    let store = FlakyStore::new(std::rc::Rc::new(std::cell::Cell::new(false)));
    let scan_fails = std::rc::Rc::clone(&store.fail_scan);
    let mut engine = Engine::with_access(
        store,
        signer(RECEIVER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    scan_fails.set(true);
    let result = engine.handle(Event::FrameReceived {
        peer: mx_core::NodeId([0; 32]),
        from: LinkId(7),
        frame: full_frame(&child),
        now: host(NOW),
    });
    assert_eq!(result, Err(EngineError::Store(StoreError::Corrupted)));
}

#[test]
fn a_compressed_batch_lists_each_missing_short_name_once_in_wire_order() {
    let ops = [obs(OBS, 0), obs(OTHER_OBS, 1), obs(OBS, 2)];
    let batch = seal_batch(&ops, &author()).expect("lot");
    let compressed = mx_crypto::compress_batch_short(&batch).expect("compressible");
    let mut engine = receiver();
    let output = deliver(&mut engine, raw(&compressed.encode()));
    assert_eq!(
        awaiting(&output),
        &MissingData {
            names: vec![name_short_id(&name(OBS)), name_short_id(&name(OTHER_OBS))],
            authors: Vec::new(),
            parents: Vec::new(),
        }
    );
    assert_eq!(stored(engine.store()), 0);
}
