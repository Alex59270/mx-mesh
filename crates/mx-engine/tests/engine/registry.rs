use mx_core::{Envelope, Operation, Priority, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_parents_request_frame, Action, Engine,
    EngineConfig, EngineError, Event, FrameBody, Ingestion, LinkId, Output, ParentsRequest,
    Refusal,
};
use mx_ports::{Frame, LocalWrite, Signer};
use mx_registry::RegistryError;
use mx_store_mem::MemStore;

use crate::support::{
    enrolment_op, enrolment_op_by, obs_at, registry_enrolling, revocation_op, sealed, signer,
    stored, ADMIN_SEED, REFERENCE_HLC, REFERENCE_NAME, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer>;

const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const NEWCOMER_SEED: [u8; 32] = [0x0b; 32];
const REFERENCE_MS: u64 = REFERENCE_HLC >> 16;
const FROM: LinkId = LinkId(7);

fn receiver() -> TestEngine {
    Engine::new(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        EngineConfig::default(),
    )
}

fn receive(engine: &mut TestEngine, op: &Operation, seed: [u8; 32]) -> Output {
    let frame: Frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            from: FROM,
            frame,
            now: UnixMillis(REFERENCE_MS),
        })
        .expect("réception")
}

#[test]
fn a_registry_op_from_a_key_outside_the_anchor_is_refused_without_publication_or_insertion() {
    let mut engine = receiver();
    let enrolled = signer(REFERENCE_SEED);
    let forged = enrolment_op_by(
        REFERENCE_SEED,
        &signer(NEWCOMER_SEED).public_key(),
        REFERENCE_HLC,
    );
    let output = receive(&mut engine, &forged, REFERENCE_SEED);
    assert_eq!(
        output,
        Output {
            actions: Vec::new(),
            ingestions: vec![Ingestion::Refused(Refusal::Registry(
                RegistryError::AuthorOutsideAnchor(enrolled.public_key())
            ))],
        }
    );
    assert_eq!(stored(engine.store()), 0);
}

fn newcomer_obs() -> Operation {
    obs_at(NEWCOMER_SEED, REFERENCE_NAME, REFERENCE_HLC, vec![1])
}

fn newcomer_key() -> mx_core::PublicKey {
    signer(NEWCOMER_SEED).public_key()
}

#[test]
fn an_unknown_author_is_refused_then_accepted_once_its_enrolment_is_received() {
    let mut engine = receiver();
    let before = receive(&mut engine, &newcomer_obs(), NEWCOMER_SEED);
    assert_eq!(
        before,
        Output {
            actions: Vec::new(),
            ingestions: vec![Ingestion::Refused(Refusal::Unauthorized {
                author: newcomer_key(),
                hlc: mx_core::Hlc::from_raw(REFERENCE_HLC),
            })],
        }
    );

    let enrolment = enrolment_op(&newcomer_key(), 1_000);
    let enrolled = receive(&mut engine, &enrolment, ADMIN_SEED);
    assert!(matches!(
        enrolled.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert_eq!(stored(engine.store()), 1);

    let after = receive(&mut engine, &newcomer_obs(), NEWCOMER_SEED);
    assert!(matches!(
        after.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert_eq!(stored(engine.store()), 2);
}

#[test]
fn a_registry_op_is_inserted_without_being_published_to_the_host() {
    let mut engine = receiver();
    let output = receive(
        &mut engine,
        &enrolment_op(&newcomer_key(), 1_000),
        ADMIN_SEED,
    );
    assert!(output.actions.is_empty());
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
}

#[test]
fn after_a_revocation_an_op_with_a_later_hlc_is_refused_and_one_up_to_the_horizon_is_accepted() {
    let mut engine = receiver();
    let enrolled = receive(
        &mut engine,
        &enrolment_op(&newcomer_key(), 1_000),
        ADMIN_SEED,
    );
    let [Ingestion::Inserted(enrolment_id)] = enrolled.ingestions.as_slice() else {
        panic!("enrôlement inséré attendu, obtenu {enrolled:?}");
    };
    let revocation = revocation_op(&newcomer_key(), REFERENCE_HLC, 2_000, vec![*enrolment_id]);
    let revoked = receive(&mut engine, &revocation, ADMIN_SEED);
    assert!(matches!(
        revoked.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    let at_horizon = receive(&mut engine, &newcomer_obs(), NEWCOMER_SEED);
    assert!(matches!(
        at_horizon.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    let later = obs_at(NEWCOMER_SEED, REFERENCE_NAME, REFERENCE_HLC + 1, vec![2]);
    let output = receive(&mut engine, &later, NEWCOMER_SEED);
    assert_eq!(
        output,
        Output {
            actions: Vec::new(),
            ingestions: vec![Ingestion::Refused(Refusal::Unauthorized {
                author: newcomer_key(),
                hlc: mx_core::Hlc::from_raw(REFERENCE_HLC + 1),
            })],
        }
    );
    assert_eq!(stored(engine.store()), 3);
}

#[test]
fn a_revocation_waiting_for_its_parent_revokes_nothing_until_it_is_inserted() {
    let mut engine = Engine::new(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[newcomer_key()]),
        EngineConfig::default(),
    );
    let missing = mx_core::OpId([9; 32]);
    let revocation = revocation_op(&newcomer_key(), 0, 2_000, vec![missing]);
    let waiting = receive(&mut engine, &revocation, ADMIN_SEED);
    assert!(matches!(
        waiting.ingestions.as_slice(),
        [Ingestion::AwaitingParents { .. }]
    ));
    assert_eq!(stored(engine.store()), 0);

    let output = receive(&mut engine, &newcomer_obs(), NEWCOMER_SEED);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
}

fn enrolment_write(target: &mx_core::PublicKey) -> LocalWrite {
    let op = enrolment_op(target, 0);
    LocalWrite {
        entity: op.id().clone(),
        priority: Priority::Flash,
        payload: op.payload().to_vec(),
    }
}

fn local_write(engine: &mut TestEngine, write: LocalWrite) -> Result<Output, EngineError> {
    engine.handle(Event::LocalWrite {
        write,
        now: UnixMillis(REFERENCE_MS),
    })
}

fn administrator() -> TestEngine {
    Engine::new(
        MemStore::new(),
        signer(ADMIN_SEED),
        registry_enrolling(&[]),
        EngineConfig::default(),
    )
}

#[test]
fn a_host_write_under_the_reserved_cell_by_a_non_administrator_is_refused() {
    let mut engine = receiver();
    engine
        .handle(Event::LinkUp { link: LinkId(1) })
        .expect("LinkUp");
    let result = local_write(&mut engine, enrolment_write(&newcomer_key()));
    assert_eq!(
        result,
        Err(EngineError::Registry(RegistryError::AuthorOutsideAnchor(
            signer(RECEIVER_SEED).public_key()
        )))
    );
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn an_administrator_enrolment_is_sent_in_form_0_unpublished_and_admitted_locally() {
    let mut engine = administrator();
    engine
        .handle(Event::LinkUp { link: LinkId(1) })
        .expect("LinkUp");
    let output = local_write(&mut engine, enrolment_write(&newcomer_key())).expect("écriture");
    let [Action::Send { to, frame }] = output.actions.as_slice() else {
        panic!("un seul Send attendu, obtenu {:?}", output.actions);
    };
    assert_eq!(*to, LinkId(1));
    let Ok(FrameBody::Envelope(Envelope::Unit { op, .. })) = decode_frame(frame) else {
        panic!("forme 0 attendue, obtenu {:?}", decode_frame(frame));
    };
    assert_eq!(op.author(), signer(ADMIN_SEED).public_key());
    assert_eq!(op.id(), enrolment_op(&newcomer_key(), 0).id());
    assert_eq!(stored(engine.store()), 1);

    let accepted = receive(&mut engine, &newcomer_obs(), NEWCOMER_SEED);
    assert!(matches!(
        accepted.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
}

#[test]
fn a_parents_request_for_a_registry_op_is_answered_in_form_0() {
    let mut engine = administrator();
    let written = local_write(&mut engine, enrolment_write(&newcomer_key())).expect("écriture");
    let [Ingestion::Inserted(id)] = written.ingestions.as_slice() else {
        panic!("enrôlement inséré attendu, obtenu {written:?}");
    };
    let request = ParentsRequest::new(vec![id.prefix()], Vec::new()).expect("demande valide");
    let frame = encode_parents_request_frame(&request, 200).expect("tient");
    let output = engine
        .handle(Event::FrameReceived {
            from: FROM,
            frame,
            now: UnixMillis(REFERENCE_MS),
        })
        .expect("réception");
    let [Action::Send { to, frame }] = output.actions.as_slice() else {
        panic!("une seule réponse attendue, obtenu {:?}", output.actions);
    };
    assert_eq!(*to, FROM);
    assert!(matches!(
        decode_frame(frame),
        Ok(FrameBody::Envelope(Envelope::Unit { .. }))
    ));
}
