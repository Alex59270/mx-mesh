use mx_core::{
    CompressedUnit, Envelope, NameRef, Operation, ParentPrefix, ShortNameId, UnixMillis,
};
use mx_crypto::{author_fingerprint, compress_short, name_short_id, op_id, Ed25519Signer};
use mx_engine::{
    encode_compressed_frame, encode_name_hint_frame, encode_parents_request_frame, Engine,
    EngineConfig, Event, FrameError, Ingestion, LinkId, NameHint, NameHintError, Output,
    ParentsRequest, Refusal,
};
use mx_ports::{Frame, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    name, obs_at, registry_enrolling, sealed, signer, stored, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer>;

const ORIGIN: LinkId = LinkId(7);
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const OBS: &str = "/t1/c42/obs/track/7f3a";

fn node() -> TestEngine {
    let mut engine = Engine::new(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
    );
    engine
        .handle(Event::LinkUp {
            link: ORIGIN,
            now: NOW,
        })
        .expect("LinkUp");
    engine
}

fn deliver(engine: &mut TestEngine, frame: Frame) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: ORIGIN,
            frame,
            now: NOW,
        })
        .expect("réception")
}

fn short_form_3(op: &Operation) -> Frame {
    let unit = compress_short(&sealed(op, REFERENCE_SEED)).expect("compressible");
    encode_compressed_frame(&unit, 200).expect("tient")
}

fn hint_frame(short: ShortNameId, entity: &str) -> Frame {
    let hint = NameHint::new(short, name(entity)).expect("indice cohérent");
    encode_name_hint_frame(&hint, 200).expect("tient")
}

fn raw_hint_frame(short: ShortNameId, entity: &str) -> Frame {
    let body = mx_core::Value::Array(vec![
        mx_core::Value::Bytes(short.0.to_vec()),
        mx_core::Value::Text(entity.to_owned()),
    ])
    .encode()
    .expect("CBOR");
    Frame {
        bytes: [&[0x04][..], &body].concat(),
    }
}

/// Forme 3 de `op` portant `short`, même si ce n'est pas l'identifiant court de son nom.
fn suggested_short_form_3(op: &Operation, short: ShortNameId) -> Frame {
    let Envelope::Unit { signature, .. } = sealed(op, REFERENCE_SEED) else {
        panic!("enveloppe unitaire");
    };
    let unit = CompressedUnit::new(
        op,
        NameRef::Short(short),
        author_fingerprint(&signer(REFERENCE_SEED).public_key()),
        signature,
    );
    encode_compressed_frame(&unit, 400).expect("tient")
}

fn composite_frame(items: &[(u8, &[u8])]) -> Frame {
    let mut bytes = vec![0x02];
    for (tag, body) in items {
        let len = u16::try_from(body.len()).expect("corps court");
        bytes.push(*tag);
        bytes.extend_from_slice(&len.to_be_bytes());
        bytes.extend_from_slice(body);
    }
    Frame { bytes }
}

#[test]
fn a_valid_name_hint_resolves_a_compressed_op_waiting_for_its_short_name() {
    let mut receiver = node();
    let op = obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC, vec![1]);
    let waiting = deliver(&mut receiver, short_form_3(&op));
    assert!(matches!(
        waiting.ingestions.as_slice(),
        [Ingestion::AwaitingReferences { .. }]
    ));
    assert_eq!(stored(receiver.store()), 0);

    let entity = name(OBS);
    let output = deliver(&mut receiver, hint_frame(name_short_id(&entity), OBS));
    assert_eq!(output.ingestions, vec![Ingestion::Inserted(op_id(&op))]);
    assert_eq!(stored(receiver.store()), 1);
    assert_eq!(receiver.next_deadline(), None);
}

#[test]
fn a_name_hint_circulates_in_a_composite_frame_and_resolves_the_waiting_op() {
    let mut receiver = node();
    let op = obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC, vec![1]);
    deliver(&mut receiver, short_form_3(&op));
    let entity = name(OBS);
    let hint = NameHint::new(name_short_id(&entity), entity).expect("indice cohérent");
    let hint_body = hint.encode().expect("CBOR");
    let request =
        ParentsRequest::new(vec![ParentPrefix([0x11; 16])], Vec::new()).expect("référence");
    let request_frame = encode_parents_request_frame(&request, 400).expect("tient");
    let request_body = request_frame.bytes.get(1..).expect("étiquette");
    let frame = composite_frame(&[(0x04, &hint_body), (0x01, request_body)]);
    let output = deliver(&mut receiver, frame);
    assert_eq!(output.ingestions, vec![Ingestion::Inserted(op_id(&op))]);
    assert_eq!(stored(receiver.store()), 1);
}

#[test]
fn a_mismatched_name_hint_is_refused_with_a_reason_and_leaves_the_dictionary_unchanged() {
    let mut receiver = node();
    let op = obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC, vec![1]);
    deliver(&mut receiver, short_form_3(&op));

    let entity = name(OBS);
    let real = name_short_id(&entity);
    let claimed = ShortNameId([0xaa; 8]);
    let refused = deliver(&mut receiver, raw_hint_frame(claimed, OBS));
    let [Ingestion::Refused(Refusal::Frame(FrameError::NameHint(error)))] =
        refused.ingestions.as_slice()
    else {
        panic!("refus attendu, obtenu {refused:?}");
    };
    assert_eq!(
        error,
        &NameHintError::Mismatch {
            claimed,
            computed: real,
            name: entity.clone(),
        }
    );
    assert!(error.to_string().contains("ne correspond pas"));
    assert_eq!(stored(receiver.store()), 0);

    // Un dictionnaire qui aurait retenu le nom sous `claimed` résoudrait cette forme.
    let other = obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC + 1_000, vec![2]);
    let output = deliver(&mut receiver, suggested_short_form_3(&other, claimed));
    let [Ingestion::AwaitingReferences { missing, .. }] = output.ingestions.as_slice() else {
        panic!("attente attendue, obtenu {output:?}");
    };
    assert_eq!(missing.names, vec![claimed]);
    assert_eq!(stored(receiver.store()), 0);

    let resolved = deliver(&mut receiver, hint_frame(real, OBS));
    assert_eq!(resolved.ingestions, vec![Ingestion::Inserted(op_id(&op))]);
    assert_eq!(stored(receiver.store()), 1);
}
