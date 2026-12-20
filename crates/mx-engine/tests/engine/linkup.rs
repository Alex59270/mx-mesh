use mx_core::{Millis, NodeId, Priority, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_parents_request_frame, Action, Engine,
    EngineConfig, EngineError, Event, FrameBody, FrameBudget, FrameError, Ingestion, LinkId,
    Output, ParentsRequest, RetryLimit,
};
use mx_ports::{Frame, LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    enrolment_op, name, read_sent, read_sent_all, registry_enrolling, sealed, set, signer,
    state_at, Observer, ADMIN_SEED, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer>;

const LINK: LinkId = LinkId(4);
const CLOSED: LinkId = LinkId(9);
const PEER_SEED: [u8; 32] = [0x09; 32];
const STATE: &str = "/t1/c42/state/track/7f3a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn node(seed: [u8; 32], registry: mx_registry::Registry) -> TestEngine {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    Engine::new(
        MemStore::new(),
        signer(seed),
        registry,
        config,
        mx_custody::StaticPolicy::unsecured(),
    )
}

fn deliver(engine: &mut TestEngine, from: LinkId, peer: NodeId, frame: Frame) -> Output {
    engine
        .handle(Event::FrameReceived {
            from,
            peer,
            frame,
            now: NOW,
        })
        .expect("réception")
}

fn fingerprint_frame(output: &Output, link: LinkId) -> Frame {
    let [Action::Send { to, frame }] = output.actions.as_slice() else {
        panic!(
            "une seule trame d'empreinte attendue à l'ouverture du lien, obtenu {:?}",
            output.actions
        );
    };
    assert_eq!(*to, link);
    let Ok(FrameBody::RegistryFingerprint(_)) = decode_frame(frame) else {
        panic!(
            "empreinte du registre attendue, obtenu {:?}",
            decode_frame(frame)
        );
    };
    frame.clone()
}

fn feed_mx(engine: &mut TestEngine, target: &mx_core::PublicKey) -> mx_core::Operation {
    let enrolment = enrolment_op(target, 1_000);
    let frame = encode_envelope_frame(&sealed(&enrolment, ADMIN_SEED), 400).expect("tient");
    let output = deliver(engine, CLOSED, NodeId([0; 32]), frame);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    enrolment
}

fn local_state_write(engine: &mut TestEngine, payload: u8) -> Output {
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE),
                priority: Priority::Flash,
                payload: set(&[payload]),
            },
            now: NOW,
        })
        .expect("écriture locale")
}

fn send_frames(output: &Output) -> Vec<Frame> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame.clone()),
            _ => None,
        })
        .collect()
}

fn sent_operations(
    engine: &TestEngine,
    frames: &[Frame],
    keys: Vec<mx_core::PublicKey>,
) -> Vec<mx_core::Operation> {
    let observer = Observer {
        keys,
        names: vec![
            mx_registry::key_entity_name("t1", &signer(REFERENCE_SEED).public_key()).expect("nom"),
            mx_registry::key_entity_name("t1", &signer(PEER_SEED).public_key()).expect("nom"),
            name(STATE),
        ],
        store: engine.store(),
    };
    frames
        .iter()
        .flat_map(|frame| read_sent_all(frame, &observer))
        .map(|sent| sent.op().clone())
        .collect()
}

#[test]
fn two_nodes_with_different_registries_sync_the_registry_before_their_state_operations() {
    let author = signer(REFERENCE_SEED);
    let peer = signer(PEER_SEED);
    let mut a = node(REFERENCE_SEED, registry_enrolling(&[]));
    let enrolment_a = feed_mx(&mut a, &author.public_key());
    let mut b = node(PEER_SEED, registry_enrolling(&[]));
    let enrolment_b = feed_mx(&mut b, &peer.public_key());

    let a_up = a
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let b_up = b
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let a_fingerprint = fingerprint_frame(&a_up, LINK);
    let b_fingerprint = fingerprint_frame(&b_up, LINK);
    assert_ne!(a_fingerprint, b_fingerprint);

    let written_a = local_state_write(&mut a, 7);
    let [Ingestion::Inserted(state_a)] = written_a.ingestions.as_slice() else {
        panic!("écriture locale insérée attendue, obtenu {written_a:?}");
    };
    assert!(send_frames(&written_a).is_empty());
    let written_b = local_state_write(&mut b, 9);
    let [Ingestion::Inserted(state_b)] = written_b.ingestions.as_slice() else {
        panic!("écriture locale insérée attendue, obtenu {written_b:?}");
    };
    assert!(send_frames(&written_b).is_empty());

    let released_a = deliver(&mut a, LINK, NodeId(peer.public_key().0), b_fingerprint);
    let frames_a = send_frames(&released_a);
    assert!(!frames_a.is_empty());
    let ordered_a = sent_operations(
        &a,
        &frames_a,
        vec![signer(ADMIN_SEED).public_key(), author.public_key()],
    );
    assert_eq!(ordered_a.len(), 2, "enrôlement puis état");
    assert_eq!(ordered_a[0].id().cell(), "_mx");
    assert_eq!(ordered_a[0].id(), enrolment_a.id());
    assert!(*ordered_a[1].id() == name(STATE) && ordered_a[1].payload() == set(&[7]));

    let released_b = deliver(&mut b, LINK, NodeId(author.public_key().0), a_fingerprint);
    let frames_b = send_frames(&released_b);
    assert!(!frames_b.is_empty());
    let ordered_b = sent_operations(
        &b,
        &frames_b,
        vec![signer(ADMIN_SEED).public_key(), peer.public_key()],
    );
    assert_eq!(ordered_b.len(), 2, "enrôlement puis état");
    assert_eq!(ordered_b[0].id().cell(), "_mx");
    assert_eq!(ordered_b[0].id(), enrolment_b.id());
    assert!(*ordered_b[1].id() == name(STATE) && ordered_b[1].payload() == set(&[9]));

    let mut received = Vec::new();
    for frame in frames_a {
        let output = deliver(&mut b, LINK, NodeId(author.public_key().0), frame);
        received.extend(output.ingestions);
    }
    assert!(
        !received
            .iter()
            .any(|ingestion| matches!(ingestion, Ingestion::AwaitingReferences { .. })),
        "aucune opération ne doit attendre l'auteur : {received:?}"
    );
    assert!(matches!(
        received.as_slice(),
        [Ingestion::Inserted(enrolment), Ingestion::Inserted(state)]
            if *enrolment == mx_crypto::op_id(&enrolment_a) && *state == *state_a
    ));
    let mut received = Vec::new();
    let mut published = Vec::new();
    for frame in frames_b {
        let output = deliver(&mut a, LINK, NodeId(peer.public_key().0), frame);
        received.extend(output.ingestions);
        published.extend(output.actions);
    }
    assert!(
        !received
            .iter()
            .any(|ingestion| matches!(ingestion, Ingestion::AwaitingReferences { .. })),
        "aucune opération ne doit attendre l'auteur : {received:?}"
    );
    assert!(matches!(
        received.as_slice(),
        [Ingestion::Inserted(enrolment), Ingestion::Inserted(state)]
            if *enrolment == mx_crypto::op_id(&enrolment_b) && *state == *state_b
    ));
    assert!(published.iter().any(|action| matches!(
        action,
        Action::Publish(update) if update.entity == name(STATE) && update.value == vec![9]
    )));
}

#[test]
fn two_nodes_with_identical_registries_exchange_only_the_fingerprint() {
    let author = signer(REFERENCE_SEED);
    let registry = || registry_enrolling(&[author.public_key()]);
    let mut a = node(REFERENCE_SEED, registry());
    let mut b = node(PEER_SEED, registry());
    let _ = feed_mx(&mut a, &author.public_key());
    let _ = feed_mx(&mut b, &author.public_key());

    let a_up = a
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let b_up = b
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let a_fingerprint = fingerprint_frame(&a_up, LINK);
    let b_fingerprint = fingerprint_frame(&b_up, LINK);
    assert_eq!(a_fingerprint, b_fingerprint);

    let first = deliver(
        &mut a,
        LINK,
        NodeId(signer(PEER_SEED).public_key().0),
        b_fingerprint,
    );
    let second = deliver(&mut b, LINK, NodeId(author.public_key().0), a_fingerprint);
    assert_eq!(first, Output::default());
    assert_eq!(second, Output::default());
}

fn tick(engine: &mut TestEngine, at: u64) -> Output {
    engine
        .handle(Event::Tick {
            now: UnixMillis(at),
        })
        .expect("tic")
}

#[test]
fn without_peer_fingerprint_the_link_retries_then_releases_the_held_traffic() {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.parents_retry_limit = RetryLimit(1);
    config.parents_retry_delay = Millis(100);
    let mut engine = Engine::new(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[]),
        config,
        mx_custody::StaticPolicy::unsecured(),
    );
    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let fingerprint = fingerprint_frame(&up, LINK);
    assert_eq!(engine.next_deadline(), Some(UnixMillis(0)));

    let written = local_state_write(&mut engine, 7);
    assert!(send_frames(&written).is_empty());
    assert!(send_frames(&tick(&mut engine, NOW.0)).is_empty());
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 100)));
    assert!(send_frames(&tick(&mut engine, NOW.0 + 99)).is_empty());

    let resent = tick(&mut engine, NOW.0 + 100);
    assert_eq!(send_frames(&resent), vec![fingerprint]);
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 200)));

    let released = tick(&mut engine, NOW.0 + 200);
    let frames = send_frames(&released);
    assert_eq!(frames.len(), 1);
    let observer = Observer {
        keys: vec![signer(REFERENCE_SEED).public_key()],
        names: vec![name(STATE)],
        store: engine.store(),
    };
    assert_eq!(read_sent_all(&frames[0], &observer).len(), 1);
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn the_last_retry_release_syncs_the_registry_before_the_other_traffic() {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.parents_retry_limit = RetryLimit(1);
    config.parents_retry_delay = Millis(100);
    let admin = signer(ADMIN_SEED);
    let author = signer(REFERENCE_SEED);
    let mut engine = Engine::new(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[]),
        config,
        mx_custody::StaticPolicy::unsecured(),
    );
    let enrolment = feed_mx(&mut engine, &author.public_key());
    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let _ = fingerprint_frame(&up, LINK);
    let written = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE),
                priority: Priority::Immediate,
                payload: set(&[7]),
            },
            now: NOW,
        })
        .expect("écriture locale");
    let [Ingestion::Inserted(state_id)] = written.ingestions.as_slice() else {
        panic!("écriture locale insérée attendue, obtenu {written:?}");
    };
    assert!(send_frames(&tick(&mut engine, NOW.0)).is_empty());
    assert_eq!(send_frames(&tick(&mut engine, NOW.0 + 100)).len(), 1);

    let released = tick(&mut engine, NOW.0 + 200);
    let frames = send_frames(&released);
    assert!(!frames.is_empty());
    let ordered = sent_operations(
        &engine,
        &frames,
        vec![admin.public_key(), author.public_key()],
    );
    assert_eq!(ordered.len(), 2, "enrôlement puis état");
    assert_eq!(ordered[0].id().cell(), "_mx");
    assert_eq!(ordered[0].id(), enrolment.id());
    assert_eq!(mx_crypto::op_id(&ordered[1]), *state_id);
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn a_registry_operation_held_while_bootstrapping_is_sent_once_before_the_other_traffic() {
    let admin = signer(ADMIN_SEED);
    let target = signer(REFERENCE_SEED);
    let mut a = node(ADMIN_SEED, registry_enrolling(&[]));
    let up = a
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let _ = fingerprint_frame(&up, LINK);
    let mut b = node(PEER_SEED, registry_enrolling(&[]));
    let b_up = b
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let b_fingerprint = fingerprint_frame(&b_up, LINK);

    let state = local_state_write(&mut a, 7);
    let [Ingestion::Inserted(state_id)] = state.ingestions.as_slice() else {
        panic!("état local inséré attendu");
    };
    let enrolment = enrolment_op(&target.public_key(), 1_000);
    let written = a
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: enrolment.id().clone(),
                priority: Priority::Flash,
                payload: enrolment.payload().to_vec(),
            },
            now: NOW,
        })
        .expect("enrôlement local");
    assert!(send_frames(&written).is_empty());

    let released = deliver(
        &mut a,
        LINK,
        NodeId(signer(PEER_SEED).public_key().0),
        b_fingerprint,
    );
    let frames = send_frames(&released);
    assert!(!frames.is_empty());
    let ordered = sent_operations(&a, &frames, vec![admin.public_key(), target.public_key()]);
    assert_eq!(ordered.len(), 2, "un seul enrôlement puis l'état");
    assert_eq!(ordered[0].id().cell(), "_mx");
    assert_eq!(ordered[0].id(), enrolment.id());
    assert_eq!(mx_crypto::op_id(&ordered[1]), *state_id);
}

#[test]
fn a_parents_request_answered_while_bootstrapping_waits_for_the_fingerprint() {
    let author = signer(REFERENCE_SEED);
    let mut engine = node(PEER_SEED, registry_enrolling(&[author.public_key()]));
    let state = state_at(REFERENCE_SEED, STATE, REFERENCE_HLC, Vec::new(), set(&[1]));
    let state_frame = encode_envelope_frame(&sealed(&state, REFERENCE_SEED), 400).expect("tient");
    let ingested = deliver(&mut engine, CLOSED, NodeId([0; 32]), state_frame);
    assert!(matches!(
        ingested.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let fingerprint = fingerprint_frame(&up, LINK);
    let request = ParentsRequest::new(vec![mx_crypto::op_id(&state).prefix()], vec![])
        .expect("demande valide");
    let request_frame = encode_parents_request_frame(&request, 400).expect("tient");
    let held = deliver(
        &mut engine,
        LINK,
        NodeId(signer(REFERENCE_SEED).public_key().0),
        request_frame,
    );
    assert!(held.actions.is_empty(), "la réponse attend l'empreinte");
    assert_eq!(engine.next_deadline(), Some(UnixMillis(0)));

    let released = deliver(
        &mut engine,
        LINK,
        NodeId(signer(REFERENCE_SEED).public_key().0),
        fingerprint,
    );
    let frames = send_frames(&released);
    assert_eq!(frames.len(), 1);
    let observer = Observer {
        keys: vec![author.public_key()],
        names: vec![name(STATE)],
        store: engine.store(),
    };
    assert_eq!(
        mx_crypto::op_id(read_sent(&frames[0], &observer).op()),
        mx_crypto::op_id(&state)
    );
    assert_eq!(engine.next_deadline(), None);
}

fn composite(items: &[(u8, &[u8])]) -> Frame {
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
fn a_composite_frame_carries_the_fingerprint_like_a_simple_one() {
    let mut engine = node(REFERENCE_SEED, registry_enrolling(&[]));
    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let fingerprint = fingerprint_frame(&up, LINK);
    let written = local_state_write(&mut engine, 7);
    assert!(send_frames(&written).is_empty());

    let body = fingerprint.bytes.get(1..).expect("étiquette");
    let released = deliver(
        &mut engine,
        LINK,
        NodeId(signer(PEER_SEED).public_key().0),
        composite(&[(0x05, body)]),
    );
    let frames = send_frames(&released);
    assert_eq!(frames.len(), 1);
}

#[test]
fn link_down_forgets_the_pending_bootstrap_and_a_later_link_up_restarts_it() {
    let mut engine = node(REFERENCE_SEED, registry_enrolling(&[]));
    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let fingerprint = fingerprint_frame(&up, LINK);
    assert_eq!(engine.next_deadline(), Some(UnixMillis(0)));
    engine
        .handle(Event::LinkDown { link: LINK })
        .expect("LinkDown");
    assert_eq!(engine.next_deadline(), None);

    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    assert_eq!(fingerprint_frame(&up, LINK), fingerprint);
    assert_eq!(engine.next_deadline(), Some(UnixMillis(0)));
    let released = deliver(
        &mut engine,
        LINK,
        NodeId(signer(PEER_SEED).public_key().0),
        fingerprint.clone(),
    );
    assert_eq!(released, Output::default());
    assert_eq!(engine.next_deadline(), None);
    let again = deliver(
        &mut engine,
        LINK,
        NodeId(signer(PEER_SEED).public_key().0),
        fingerprint,
    );
    assert_eq!(again, Output::default());
}

#[test]
fn a_budget_too_small_for_the_fingerprint_refuses_the_link_up_without_opening_the_link() {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(34);
    let mut engine = Engine::new(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[]),
        config,
        mx_custody::StaticPolicy::unsecured(),
    );
    let error = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect_err("budget trop petit");
    assert_eq!(
        error,
        EngineError::Frame(FrameError::TooLarge {
            len: 35,
            budget: 34,
        })
    );
    assert_eq!(
        error.to_string(),
        "trame : trame de 35 octets, le budget est de 34"
    );
    assert_eq!(engine.next_deadline(), None);
}
