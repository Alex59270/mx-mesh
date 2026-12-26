use mx_core::{Hlc, Operation, Priority, UnixMillis};
use mx_crypto::{compress, open_compressed, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_envelope_frame, encode_parents_request_frame,
    Action, Engine, EngineConfig, EngineError, Event, FrameBody, Ingestion, LinkId, Output,
    ParentsRequest, Refusal,
};
use mx_ports::AllowAll;
use mx_ports::{Frame, LocalWrite, Signer};
use mx_registry::RegistryError;
use mx_store_mem::MemStore;

use crate::support::{
    enrolment_op, enrolment_op_by, enrolment_op_with_expiry, host, obs_at, open_link,
    registry_enrolling, registry_enrolling_with_expiry, revocation_op, sealed, signer, stored,
    ADMIN_SEED, REFERENCE_HLC, REFERENCE_NAME, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const NEWCOMER_SEED: [u8; 32] = [0x0b; 32];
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

fn receive(engine: &mut TestEngine, op: &Operation, seed: [u8; 32]) -> Output {
    let frame: Frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame,
            now: host(UnixMillis(REFERENCE_MS)),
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

fn receiver_enrolling_until(expires_at: u64) -> TestEngine {
    Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling_with_expiry(&[newcomer_key()], expires_at),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

#[test]
fn an_op_beyond_the_enrolment_expiry_is_refused_as_unauthorized() {
    let mut engine = receiver_enrolling_until(REFERENCE_HLC);
    let at_expiry = receive(&mut engine, &newcomer_obs(), NEWCOMER_SEED);
    assert!(matches!(
        at_expiry.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert_eq!(stored(engine.store()), 1);

    let later = obs_at(NEWCOMER_SEED, REFERENCE_NAME, REFERENCE_HLC + 1, vec![2]);
    let output = receive(&mut engine, &later, NEWCOMER_SEED);
    assert_eq!(
        output,
        Output {
            actions: Vec::new(),
            ingestions: vec![Ingestion::Refused(Refusal::Unauthorized {
                author: newcomer_key(),
                hlc: Hlc::from_raw(REFERENCE_HLC + 1),
            })],
        }
    );
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn receiving_a_renewal_enrolment_reauthorizes_later_writes() {
    let mut engine = receiver_enrolling_until(REFERENCE_HLC);
    let at_expiry = receive(&mut engine, &newcomer_obs(), NEWCOMER_SEED);
    assert!(matches!(
        at_expiry.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    let later = obs_at(NEWCOMER_SEED, REFERENCE_NAME, REFERENCE_HLC + 1, vec![2]);
    let refused = receive(&mut engine, &later, NEWCOMER_SEED);
    assert_eq!(
        refused.ingestions,
        vec![Ingestion::Refused(Refusal::Unauthorized {
            author: newcomer_key(),
            hlc: Hlc::from_raw(REFERENCE_HLC + 1),
        })]
    );

    let renewal = enrolment_op_with_expiry(&newcomer_key(), 1_000, REFERENCE_HLC + 10_000);
    let renewed = receive(&mut engine, &renewal, ADMIN_SEED);
    assert!(matches!(
        renewed.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    let admitted = receive(&mut engine, &later, NEWCOMER_SEED);
    assert!(matches!(
        admitted.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert_eq!(stored(engine.store()), 2);
}

#[test]
fn an_unknown_author_waits_then_is_inserted_once_its_enrolment_is_received() {
    let mut engine = receiver();
    let before = receive(&mut engine, &newcomer_obs(), NEWCOMER_SEED);
    assert!(before.actions.is_empty());
    assert!(matches!(
        before.ingestions.as_slice(),
        [Ingestion::AwaitingReferences { .. }]
    ));
    assert_eq!(stored(engine.store()), 0);

    let enrolment = enrolment_op(&newcomer_key(), 1_000);
    let enrolled = receive(&mut engine, &enrolment, ADMIN_SEED);
    assert!(matches!(
        enrolled.ingestions.as_slice(),
        [Ingestion::Inserted(_), Ingestion::Inserted(_)]
    ));
    assert_eq!(enrolled.actions.len(), 1);
    assert_eq!(stored(engine.store()), 2);

    let after = receive(&mut engine, &newcomer_obs(), NEWCOMER_SEED);
    assert!(matches!(
        after.ingestions.as_slice(),
        [Ingestion::AlreadyPresent(_)]
    ));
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
                hlc: Hlc::from_raw(REFERENCE_HLC + 1),
            })],
        }
    );
    assert_eq!(stored(engine.store()), 3);
}

#[test]
fn a_revocation_waiting_for_its_parent_revokes_nothing_until_it_is_inserted() {
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[newcomer_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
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
    let now = UnixMillis(REFERENCE_MS);
    let mut output = engine.handle(Event::LocalWrite {
        write,
        now: host(now),
    })?;
    let tick = engine.handle(Event::Tick { now: host(now) })?;
    output.actions.extend(tick.actions);
    output.ingestions.extend(tick.ingestions);
    Ok(output)
}

fn administrator() -> TestEngine {
    Engine::with_access(
        MemStore::new(),
        signer(ADMIN_SEED),
        registry_enrolling(&[]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

#[test]
fn a_host_write_under_the_reserved_cell_by_a_non_administrator_is_refused() {
    let mut engine = receiver();
    open_link(&mut engine, LinkId(1));
    let result = local_write(&mut engine, enrolment_write(&newcomer_key()));
    assert_eq!(
        result,
        Err(EngineError::Registry(RegistryError::AuthorOutsideAnchor(
            signer(RECEIVER_SEED).public_key()
        )))
    );
    assert_eq!(stored(engine.store()), 0);
}

fn revocation_write(target: &mx_core::PublicKey, horizon: u64) -> LocalWrite {
    let (entity, payload) =
        mx_registry::revocation("t1", target, Hlc::from_raw(horizon)).expect("révocation");
    LocalWrite {
        entity,
        priority: Priority::Flash,
        payload,
    }
}

#[test]
fn an_administrator_enrolment_is_sent_in_form_3_unpublished_and_admitted_locally() {
    let mut engine = administrator();
    open_link(&mut engine, LinkId(1));
    let output = local_write(&mut engine, enrolment_write(&newcomer_key())).expect("écriture");
    let [Action::Send { to, frame }] = output.actions.as_slice() else {
        panic!("un seul Send attendu, obtenu {:?}", output.actions);
    };
    assert_eq!(*to, LinkId(1));
    assert!(frame.bytes.len() <= 200);
    let Ok(FrameBody::CompressedUnit(unit)) = decode_frame(frame) else {
        panic!("forme 3 attendue, obtenu {:?}", decode_frame(frame));
    };
    let observer = crate::support::Observer {
        keys: vec![signer(ADMIN_SEED).public_key()],
        names: Vec::new(),
        store: engine.store(),
    };
    let opened = open_compressed(&unit, &observer).expect("ouvrable par le voisin");
    assert_eq!(opened.op().author(), signer(ADMIN_SEED).public_key());
    assert_eq!(opened.op().id(), enrolment_op(&newcomer_key(), 0).id());
    assert!(opened.op().parents().is_empty());
    assert_eq!(stored(engine.store()), 1);

    let accepted = receive(&mut engine, &newcomer_obs(), NEWCOMER_SEED);
    assert!(matches!(
        accepted.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
}

#[test]
fn a_revocation_by_an_administrator_is_sent_in_form_3_within_200_bytes_and_admitted_by_a_peer() {
    let mut admin = administrator();
    open_link(&mut admin, LinkId(1));
    let output = local_write(&mut admin, revocation_write(&newcomer_key(), REFERENCE_HLC))
        .expect("révocation dans le budget de 200 o");
    let [Action::Send { to, frame }] = output.actions.as_slice() else {
        panic!("un seul Send attendu, obtenu {:?}", output.actions);
    };
    assert_eq!(*to, LinkId(1));
    assert!(
        frame.bytes.len() <= 200,
        "trame de {} o > 200 o",
        frame.bytes.len()
    );
    let Ok(FrameBody::CompressedUnit(unit)) = decode_frame(frame) else {
        panic!("forme 3 attendue, obtenu {:?}", decode_frame(frame));
    };
    assert!(
        unit.encode().len() <= 196,
        "enveloppe de {} o > 196 o",
        unit.encode().len()
    );

    let mut peer = Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[newcomer_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let delivered = peer
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame: frame.clone(),
            now: host(UnixMillis(REFERENCE_MS)),
        })
        .expect("réception de la révocation");
    assert!(delivered.actions.is_empty());
    assert!(matches!(
        delivered.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    let at_horizon = receive(&mut peer, &newcomer_obs(), NEWCOMER_SEED);
    assert!(matches!(
        at_horizon.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    let after_horizon = obs_at(NEWCOMER_SEED, REFERENCE_NAME, REFERENCE_HLC + 1, vec![2]);
    let refused = receive(&mut peer, &after_horizon, NEWCOMER_SEED);
    assert_eq!(
        refused.ingestions,
        vec![Ingestion::Refused(Refusal::Unauthorized {
            author: newcomer_key(),
            hlc: Hlc::from_raw(REFERENCE_HLC + 1),
        })]
    );
}

#[test]
fn more_than_three_concurrent_writes_on_a_registry_entity_never_fold_heads_and_converge() {
    for head_count in 4..=8_u64 {
        let mut admin = administrator();
        let mut peer = administrator();
        open_link(&mut admin, LinkId(1));
        // Les enrôlements relayés prendraient le crédit, faute de `LinkReady`.
        admin.set_link_credit_frames(LinkId(1), None);

        for offset in 0..head_count {
            let concurrent = enrolment_op(&newcomer_key(), (REFERENCE_MS << 16) + offset);
            let a = receive(&mut admin, &concurrent, ADMIN_SEED);
            let p = receive(&mut peer, &concurrent, ADMIN_SEED);
            assert!(matches!(a.ingestions.as_slice(), [Ingestion::Inserted(_)]));
            assert!(matches!(p.ingestions.as_slice(), [Ingestion::Inserted(_)]));
        }

        let output = local_write(&mut admin, revocation_write(&newcomer_key(), REFERENCE_HLC))
            .expect("écriture _mx sans fold_heads");
        let [Action::Send { frame, .. }] = output.actions.as_slice() else {
            panic!(
                "une seule trame attendue sans opération de fusion, obtenu {:?}",
                output.actions
            );
        };
        let Ok(FrameBody::CompressedUnit(unit)) = decode_frame(frame) else {
            panic!("forme 3 attendue");
        };
        assert!(unit.parents().is_empty());

        let delivered = peer
            .handle(Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: FROM,
                frame: frame.clone(),
                now: host(UnixMillis(REFERENCE_MS)),
            })
            .expect("réception chez le voisin");
        assert!(matches!(
            delivered.ingestions.as_slice(),
            [Ingestion::Inserted(_)]
        ));
        assert_eq!(peer.equivocations(&signer(ADMIN_SEED).public_key()), 0);

        let later = obs_at(NEWCOMER_SEED, REFERENCE_NAME, REFERENCE_HLC + 1, vec![9]);
        for engine in [&mut admin, &mut peer] {
            let refused = receive(engine, &later, NEWCOMER_SEED);
            assert_eq!(
                refused.ingestions,
                vec![Ingestion::Refused(Refusal::Unauthorized {
                    author: newcomer_key(),
                    hlc: Hlc::from_raw(REFERENCE_HLC + 1),
                })]
            );
        }
    }
}

#[test]
fn an_anchor_op_outside_mx_in_form_3_is_refused_as_unauthorized_not_held() {
    let mut peer = receiver();
    let non_mx = obs_at(ADMIN_SEED, REFERENCE_NAME, REFERENCE_HLC, vec![1]);
    let unit = compress(&sealed(&non_mx, ADMIN_SEED)).expect("forme 3");
    let frame = encode_compressed_frame(&unit, 200).expect("tient");
    let output = peer
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame,
            now: host(UnixMillis(REFERENCE_MS)),
        })
        .expect("réception");
    assert_eq!(
        output.ingestions,
        vec![Ingestion::Refused(Refusal::Unauthorized {
            author: signer(ADMIN_SEED).public_key(),
            hlc: Hlc::from_raw(REFERENCE_HLC),
        })]
    );
}

#[test]
fn a_parents_request_for_a_registry_op_is_answered_in_form_3() {
    let mut engine = administrator();
    open_link(&mut engine, FROM);
    let written = local_write(&mut engine, enrolment_write(&newcomer_key())).expect("écriture");
    let [Ingestion::Inserted(id)] = written.ingestions.as_slice() else {
        panic!("enrôlement inséré attendu, obtenu {written:?}");
    };
    let request = ParentsRequest::new(vec![id.prefix()], Vec::new()).expect("demande valide");
    let frame = encode_parents_request_frame(&request, 200).expect("tient");
    let output = engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame,
            now: host(UnixMillis(REFERENCE_MS)),
        })
        .expect("réception");
    let [Action::Send { to, frame }] = output.actions.as_slice() else {
        panic!("une seule réponse attendue, obtenu {:?}", output.actions);
    };
    assert_eq!(*to, FROM);
    assert!(matches!(
        decode_frame(frame),
        Ok(FrameBody::CompressedUnit(_))
    ));
}
