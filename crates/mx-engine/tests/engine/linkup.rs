use mx_core::{Millis, NodeId, Priority, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_parents_request_frame, Action, Engine,
    EngineConfig, EngineError, Event, FrameBody, FrameBudget, FrameError, HostTime, Ingestion,
    LinkId, Output, ParentsRequest, ReleasedBytes, RetryLimit,
};
use mx_ports::AllowAll;
use mx_ports::{Frame, LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    enrolment_op, host, name, read_sent, read_sent_all, registry_enrolling, sealed, set, signer,
    state_at, without_sync, Observer, ADMIN_SEED, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const LINK: LinkId = LinkId(4);
const CLOSED: LinkId = LinkId(9);
const PEER_SEED: [u8; 32] = [0x09; 32];
const STATE: &str = "/t1/c42/state/track/7f3a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn node(seed: [u8; 32], registry: mx_registry::Registry) -> TestEngine {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    Engine::with_access(
        MemStore::new(),
        signer(seed),
        registry,
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn deliver(engine: &mut TestEngine, from: LinkId, peer: NodeId, frame: Frame) -> Output {
    engine
        .handle(Event::FrameReceived {
            from,
            peer,
            frame,
            now: host(NOW),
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
            now: host(NOW),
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
            now: host(NOW),
        })
        .expect("LinkUp");
    let b_up = b
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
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
            now: host(NOW),
        })
        .expect("LinkUp");
    let b_up = b
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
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
    assert_eq!(without_sync(first), Output::default());
    assert_eq!(without_sync(second), Output::default());
}

fn tick(engine: &mut TestEngine, at: u64) -> Output {
    engine
        .handle(Event::Tick {
            now: HostTime::new(UnixMillis(at), Millis(at)),
        })
        .expect("tic")
}

#[test]
fn without_peer_fingerprint_the_link_retries_then_releases_the_held_traffic() {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.parents_retry_limit = RetryLimit(1);
    config.parents_retry_delay = Millis(100);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let fingerprint = fingerprint_frame(&up, LINK);
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 100)));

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
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let enrolment = feed_mx(&mut engine, &author.public_key());
    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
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
            now: host(NOW),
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
            now: host(NOW),
        })
        .expect("LinkUp");
    let _ = fingerprint_frame(&up, LINK);
    let mut b = node(PEER_SEED, registry_enrolling(&[]));
    let b_up = b
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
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
            now: host(NOW),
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
            now: host(NOW),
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
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 1_000)));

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
            now: host(NOW),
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
            now: host(NOW),
        })
        .expect("LinkUp");
    let fingerprint = fingerprint_frame(&up, LINK);
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 1_000)));
    engine
        .handle(Event::LinkDown { link: LINK })
        .expect("LinkDown");
    assert_eq!(engine.next_deadline(), None);

    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    assert_eq!(fingerprint_frame(&up, LINK), fingerprint);
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 1_000)));
    let released = deliver(
        &mut engine,
        LINK,
        NodeId(signer(PEER_SEED).public_key().0),
        fingerprint.clone(),
    );
    assert_eq!(without_sync(released), Output::default());
    assert_eq!(engine.next_deadline(), None);
    let again = deliver(
        &mut engine,
        LINK,
        NodeId(signer(PEER_SEED).public_key().0),
        fingerprint.clone(),
    );
    assert_eq!(send_frames(&again), vec![fingerprint]);
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn a_budget_too_small_for_the_fingerprint_refuses_the_link_up_without_opening_the_link() {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(34);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let error = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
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

#[test]
fn asymmetric_fingerprint_loss_recovers_on_retry_and_enables_custody_retransmit() {
    let author = signer(REFERENCE_SEED);
    let guardian = signer(PEER_SEED);
    let enrolled = [author.public_key(), guardian.public_key()];

    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.parents_retry_delay = Millis(100);

    let policy_a = mx_custody::StaticPolicy::with_factor(
        author.public_key(),
        [guardian.public_key()],
        mx_custody::GuardFactor::new(1),
    )
    .expect("politique valide");
    let policy_b = mx_custody::StaticPolicy::with_factor(
        guardian.public_key(),
        [author.public_key(), guardian.public_key()],
        mx_custody::GuardFactor::new(1),
    )
    .expect("politique valide");

    let mut a = Engine::with_access(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&enrolled),
        config,
        policy_a,
        AllowAll,
    );
    let mut b = Engine::with_access(
        MemStore::new(),
        signer(PEER_SEED),
        registry_enrolling(&enrolled),
        config,
        policy_b,
        AllowAll,
    );
    let _ = feed_mx(&mut a, &author.public_key());
    let _ = feed_mx(&mut b, &author.public_key());

    let written = local_state_write(&mut a, 7);
    let [Ingestion::Inserted(op_id)] = written.ingestions.as_slice() else {
        panic!("écriture locale insérée attendue, obtenu {written:?}");
    };
    assert!(!a.is_secured(op_id));

    let a_up = a
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp A");
    let b_up = b
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp B");
    let a_fp = fingerprint_frame(&a_up, LINK);
    let b_fp = fingerprint_frame(&b_up, LINK);
    assert_eq!(a_fp, b_fp);

    // B reçoit l'empreinte de A et sort d'amorçage ; B -> A est perdu.
    let b_released = deliver(&mut b, LINK, NodeId(author.public_key().0), a_fp.clone());
    assert_eq!(without_sync(b_released), Output::default());
    assert_eq!(b.next_deadline(), None);

    // A arme puis émet sa première relance d'empreinte.
    assert!(send_frames(&tick(&mut a, NOW.0)).is_empty());
    let a_retry = tick(&mut a, NOW.0 + 100);
    assert_eq!(send_frames(&a_retry), vec![a_fp.clone()]);

    // B (déjà sorti d'amorçage, differs == false) répond uniquement avec son empreinte.
    let b_reply = deliver(&mut b, LINK, NodeId(author.public_key().0), a_fp);
    let b_reply_frames = send_frames(&b_reply);
    assert_eq!(b_reply_frames, vec![b_fp]);

    // A reçoit la réponse de B : enregistre B dans peers et sort d'amorçage.
    let a_released = deliver(
        &mut a,
        LINK,
        NodeId(guardian.public_key().0),
        b_reply_frames[0].clone(),
    );
    assert_eq!(without_sync(a_released), Output::default());

    // A peut maintenant réémettre son opération vers B et obtenir l'accusé de garde.
    let retransmit_at = a.next_deadline().expect("échéance de réémission");
    let a_retransmit = tick(&mut a, retransmit_at.0);
    let retransmitted = send_frames(&a_retransmit);
    assert!(
        !retransmitted.is_empty(),
        "A doit réémettre vers B après avoir appris son identité"
    );
    let mut to_b = retransmitted;
    let mut to_a = Vec::new();
    for _ in 0..4 {
        for frame in to_b.drain(..) {
            let out = deliver(&mut b, LINK, NodeId(author.public_key().0), frame);
            to_a.extend(send_frames(&out));
        }
        let b_tick = tick(&mut b, retransmit_at.0);
        to_a.extend(send_frames(&b_tick));
        for frame in to_a.drain(..) {
            let out = deliver(&mut a, LINK, NodeId(guardian.public_key().0), frame);
            to_b.extend(send_frames(&out));
        }
        let a_tick = tick(&mut a, retransmit_at.0);
        to_b.extend(send_frames(&a_tick));
        if a.is_secured(op_id) {
            break;
        }
    }
    assert!(a.is_secured(op_id));
}

#[test]
fn asymmetric_fingerprint_loss_with_different_registries_syncs_mx_unless_leaf() {
    let author = signer(REFERENCE_SEED);
    let peer = signer(PEER_SEED);

    for leaf in [false, true] {
        let mut config_b = EngineConfig::default();
        config_b.frame_budget = FrameBudget(400);
        config_b.leaf = leaf;

        let mut a = node(REFERENCE_SEED, registry_enrolling(&[]));
        let mut b = Engine::with_access(
            MemStore::new(),
            signer(PEER_SEED),
            registry_enrolling(&[]),
            config_b,
            mx_custody::StaticPolicy::unsecured(),
            AllowAll,
        );
        let enrolment_b = feed_mx(&mut b, &peer.public_key());

        let a_up = a
            .handle(Event::LinkUp {
                link: LINK,
                now: host(NOW),
            })
            .expect("LinkUp A");
        let b_up = b
            .handle(Event::LinkUp {
                link: LINK,
                now: host(NOW),
            })
            .expect("LinkUp B");
        let a_fp = fingerprint_frame(&a_up, LINK);
        let b_fp = fingerprint_frame(&b_up, LINK);
        assert_ne!(a_fp, b_fp);

        // B reçoit l'empreinte de A et sort d'amorçage ; tout ce que B a émis vers A est perdu.
        let _ = deliver(&mut b, LINK, NodeId(author.public_key().0), a_fp.clone());
        assert_eq!(b.next_deadline(), None);

        // Relance A -> B : B répond avec son empreinte, et _mx en Flash s'il n'est pas feuille.
        let reply = deliver(&mut b, LINK, NodeId(author.public_key().0), a_fp);
        let frames = send_frames(&reply);
        assert!(
            !frames.is_empty(),
            "B doit répondre à la relance d'empreinte (leaf={leaf})"
        );
        assert_eq!(frames[0], b_fp, "l'empreinte de B part en premier");

        let ops = sent_operations(
            &b,
            &frames[1..],
            vec![signer(ADMIN_SEED).public_key(), peer.public_key()],
        );
        if leaf {
            assert!(
                ops.is_empty(),
                "un nœud feuille ne relaie pas _mx sur une relance d'empreinte"
            );
        } else {
            assert_eq!(ops.len(), 1, "B doit synchroniser son opération _mx");
            assert_eq!(ops[0].id().cell(), "_mx");
            assert_eq!(ops[0].id(), enrolment_b.id());
            assert_eq!(ops[0].priority(), Priority::Flash);
        }

        // A reçoit la réponse de B et sort d'amorçage.
        let mut ingested = Vec::new();
        for frame in frames {
            let out = deliver(&mut a, LINK, NodeId(peer.public_key().0), frame);
            ingested.extend(out.ingestions);
        }
        assert_eq!(a.next_deadline(), None);
        if !leaf {
            assert!(matches!(
                ingested.as_slice(),
                [Ingestion::Inserted(id)] if *id == mx_crypto::op_id(&enrolment_b)
            ));
        }
    }
}

#[test]
fn duplicate_or_crossed_fingerprints_after_bootstrap_stop_after_one_answer_each() {
    let author = signer(REFERENCE_SEED);
    let peer = signer(PEER_SEED);
    let registry = || registry_enrolling(&[author.public_key(), peer.public_key()]);
    let mut a = node(REFERENCE_SEED, registry());
    let mut b = node(PEER_SEED, registry());

    // Un lien fermé ignore toute empreinte.
    let a_up = a
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp A");
    let b_up = b
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp B");
    let a_fp = fingerprint_frame(&a_up, LINK);
    let b_fp = fingerprint_frame(&b_up, LINK);
    assert_eq!(
        without_sync(deliver(
            &mut b,
            CLOSED,
            NodeId(author.public_key().0),
            a_fp.clone()
        )),
        Output::default()
    );

    // Les deux nœuds sortent normalement d'amorçage.
    assert_eq!(
        without_sync(deliver(
            &mut a,
            LINK,
            NodeId(peer.public_key().0),
            b_fp.clone()
        )),
        Output::default()
    );
    assert_eq!(
        without_sync(deliver(
            &mut b,
            LINK,
            NodeId(author.public_key().0),
            a_fp.clone()
        )),
        Output::default()
    );

    // Un doublon d'empreinte déclenche un échange croisé qui doit s'arrêter en un nombre borné.
    let mut to_b = vec![a_fp.clone()];
    let mut to_a = Vec::new();
    let mut replies_a = 0usize;
    let mut replies_b = 0usize;
    for _ in 0..32 {
        for frame in to_b.drain(..) {
            let out = deliver(&mut b, LINK, NodeId(author.public_key().0), frame);
            let sent = send_frames(&out);
            replies_b += sent.len();
            to_a.extend(sent);
        }
        for frame in to_a.drain(..) {
            let out = deliver(&mut a, LINK, NodeId(peer.public_key().0), frame);
            let sent = send_frames(&out);
            replies_a += sent.len();
            to_b.extend(sent);
        }
        if to_a.is_empty() && to_b.is_empty() {
            break;
        }
    }
    assert!(
        to_a.is_empty() && to_b.is_empty(),
        "l'échange d'empreintes doit s'arrêter sans boucle infinie"
    );
    assert_eq!((replies_b, replies_a), (1, 1));

    // Après LinkDown + LinkUp, la réponse est de nouveau disponible.
    b.handle(Event::LinkDown { link: LINK }).expect("LinkDown");
    let b_reup = b
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let _ = fingerprint_frame(&b_reup, LINK);
    assert_eq!(
        without_sync(deliver(
            &mut b,
            LINK,
            NodeId(author.public_key().0),
            a_fp.clone()
        )),
        Output::default()
    );
    let after_reset = deliver(&mut b, LINK, NodeId(author.public_key().0), a_fp);
    assert_eq!(send_frames(&after_reset), vec![b_fp]);
}

#[derive(Debug, Default)]
struct NoScanStore {
    inner: MemStore,
    gets: std::rc::Rc<std::cell::Cell<usize>>,
    /// Le seul parcours permis a eu lieu.
    scanned: std::cell::Cell<bool>,
}

impl NoScanStore {
    fn new() -> (Self, std::rc::Rc<std::cell::Cell<usize>>) {
        let gets = std::rc::Rc::new(std::cell::Cell::new(0));
        (
            Self {
                inner: MemStore::new(),
                gets: std::rc::Rc::clone(&gets),
                scanned: std::cell::Cell::new(false),
            },
            gets,
        )
    }
}

impl mx_ports::Store for NoScanStore {
    fn commit(&mut self) -> Result<(), mx_ports::StoreError> {
        self.inner.commit()
    }

    fn remove_obs(&mut self, entity: &mx_core::EntityName) -> Result<(), mx_ports::StoreError> {
        self.inner.remove_obs(entity)
    }

    fn insert(
        &mut self,
        op: mx_core::VerifiedOp,
    ) -> Result<mx_ports::Inserted, mx_ports::StoreError> {
        self.inner.insert(op)
    }

    fn get(&self, id: &mx_core::OpId) -> Result<Option<mx_core::VerifiedOp>, mx_ports::StoreError> {
        self.gets.set(self.gets.get().saturating_add(1));
        self.inner.get(id)
    }

    fn heads(
        &self,
        entity: &mx_core::EntityName,
    ) -> Result<Vec<mx_core::OpId>, mx_ports::StoreError> {
        self.inner.heads(entity)
    }

    fn latest_obs(
        &self,
        entity: &mx_core::EntityName,
    ) -> Result<Option<mx_core::VerifiedOp>, mx_ports::StoreError> {
        self.inner.latest_obs(entity)
    }

    fn missing_parents(&self) -> Result<Vec<mx_core::OpId>, mx_ports::StoreError> {
        self.inner.missing_parents()
    }

    fn sync_keys_by_priority(
        &self,
        priority: Priority,
        after: Option<&mx_ports::SyncKey>,
        limit: usize,
    ) -> Result<Vec<mx_ports::SyncKey>, mx_ports::StoreError> {
        self.inner.sync_keys_by_priority(priority, after, limit)
    }

    fn sync_digest(
        &self,
        range: mx_ports::SyncRange,
        priority: Priority,
    ) -> Result<mx_ports::SyncDigest, mx_ports::StoreError> {
        self.inner.sync_digest(range, priority)
    }

    fn sync_keys(
        &self,
        _after: Option<&mx_ports::SyncKey>,
        _limit: usize,
    ) -> Result<Vec<mx_ports::SyncKey>, mx_ports::StoreError> {
        // Un seul parcours permis : celui de la republication du démarrage, journal encore vide.
        if !self.scanned.replace(true) && self.inner.sync_keys(None, 1)?.is_empty() {
            return Ok(Vec::new());
        }
        Err(mx_ports::StoreError::Backend(
            "scan complet du journal interdit".into(),
        ))
    }

    fn ops_by_prefix(
        &self,
        prefix: mx_core::ParentPrefix,
    ) -> Result<Vec<mx_core::OpId>, mx_ports::StoreError> {
        self.inner.ops_by_prefix(prefix)
    }

    fn entity_ops(
        &self,
        entity: &mx_core::EntityName,
    ) -> Result<Vec<mx_core::OpId>, mx_ports::StoreError> {
        self.inner.entity_ops(entity)
    }

    fn max_local_hlc(
        &self,
        author: &mx_core::PublicKey,
    ) -> Result<Option<mx_core::Hlc>, mx_ports::StoreError> {
        self.inner.max_local_hlc(author)
    }

    fn entities_by_author(
        &self,
        _author: &mx_core::PublicKey,
    ) -> Result<Vec<mx_core::EntityName>, mx_ports::StoreError> {
        Err(mx_ports::StoreError::Backend(
            "liste complète par auteur interdite".into(),
        ))
    }

    fn entities_by_author_page(
        &self,
        author: &mx_core::PublicKey,
        after: Option<&mx_core::EntityName>,
        limit: usize,
    ) -> Result<Vec<mx_core::EntityName>, mx_ports::StoreError> {
        self.inner.entities_by_author_page(author, after, limit)
    }
}

#[test]
fn divergent_fingerprint_syncs_mx_without_scanning_application_operations() {
    let admin_a = signer(ADMIN_SEED);
    let admin_b_seed = [0xa2; 32];
    let admin_b = signer(admin_b_seed);
    let author = signer(REFERENCE_SEED);
    let peer = signer(PEER_SEED);
    let third = signer([0x11; 32]);

    let registry = mx_registry::Registry::new("t1", [admin_a.public_key(), admin_b.public_key()])
        .expect("registre valide");
    let (store, gets) = NoScanStore::new();
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    let mut engine = Engine::with_access(
        store,
        signer(REFERENCE_SEED),
        registry,
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );

    // 4 opérations _mx : deux admins, deux opérations sur la même entité _mx (enrôlement + révocation).
    let mx_ops = [
        enrolment_op(&author.public_key(), 1_000),
        enrolment_op(&peer.public_key(), 1_001),
        enrolment_op(&third.public_key(), 1_002),
        {
            let (entity, payload) =
                mx_registry::revocation("t1", &third.public_key(), mx_core::Hlc::from_raw(900))
                    .expect("révocation");
            mx_core::Operation::new(
                entity,
                Vec::new(),
                mx_core::Hlc::from_raw(1_003),
                admin_b.public_key(),
                Priority::Flash,
                payload,
            )
            .expect("opération valide")
        },
    ];
    for (index, op) in mx_ops.iter().enumerate() {
        let seed = if index == 3 { admin_b_seed } else { ADMIN_SEED };
        let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
        let out = engine
            .handle(Event::FrameReceived {
                from: CLOSED,
                peer: NodeId([0; 32]),
                frame,
                now: host(NOW),
            })
            .expect("ingestion _mx");
        assert!(matches!(
            out.ingestions.as_slice(),
            [Ingestion::Inserted(_)]
        ));
    }

    // 200 opérations applicatives dans le journal.
    for index in 0..200_u64 {
        let entity = format!("/t1/c42/state/track/e{index:04}");
        let op = state_at(
            REFERENCE_SEED,
            &entity,
            REFERENCE_HLC + index + 1,
            Vec::new(),
            set(&[u8::try_from(index % 250).unwrap_or(0)]),
        );
        let frame = encode_envelope_frame(&sealed(&op, REFERENCE_SEED), 400).expect("tient");
        let out = engine
            .handle(Event::FrameReceived {
                from: CLOSED,
                peer: NodeId([0; 32]),
                frame,
                now: host(NOW),
            })
            .expect("ingestion applicative");
        assert!(matches!(
            out.ingestions.as_slice(),
            [Ingestion::Inserted(_)]
        ));
    }

    let mut other = node(PEER_SEED, registry_enrolling(&[]));
    let other_up = other
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let other_fp = fingerprint_frame(&other_up, LINK);

    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let _ = fingerprint_frame(&up, LINK);

    gets.set(0);
    let released = engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(peer.public_key().0),
            frame: other_fp.clone(),
            now: host(NOW),
        })
        .expect("la synchronisation _mx ne doit pas scanner tout le journal");
    let gets_during_bootstrap = gets.get();
    assert!(
        gets_during_bootstrap <= 16,
        "trop de lectures du store ({gets_during_bootstrap}) : les opérations applicatives ne doivent pas être lues"
    );

    let sent_ids: std::collections::BTreeSet<_> = {
        let observer = Observer {
            keys: vec![admin_a.public_key(), admin_b.public_key()],
            names: mx_ops.iter().map(|op| op.id().clone()).collect(),
            store: &engine.store().inner,
        };
        send_frames(&released)
            .iter()
            .flat_map(|frame| read_sent_all(frame, &observer))
            .map(|sent| mx_crypto::op_id(sent.op()))
            .collect()
    };
    let expected_ids: std::collections::BTreeSet<_> = mx_ops.iter().map(mx_crypto::op_id).collect();
    assert_eq!(sent_ids, expected_ids);

    // Même exigence sur une relance d'empreinte divergente après sortie d'amorçage.
    gets.set(0);
    let reply = engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(peer.public_key().0),
            frame: other_fp,
            now: host(NOW),
        })
        .expect("la réponse après amorçage ne doit pas scanner tout le journal");
    assert!(
        gets.get() <= 16,
        "trop de lectures sur relance : {}",
        gets.get()
    );
    let reply_frames = send_frames(&reply);
    let observer = Observer {
        keys: vec![admin_a.public_key(), admin_b.public_key()],
        names: mx_ops.iter().map(|op| op.id().clone()).collect(),
        store: &engine.store().inner,
    };
    let reply_ids: std::collections::BTreeSet<_> = reply_frames[1..]
        .iter()
        .flat_map(|frame| read_sent_all(frame, &observer))
        .map(|sent| mx_crypto::op_id(sent.op()))
        .collect();
    assert_eq!(reply_ids, expected_ids);
}

#[test]
fn registry_sync_enqueues_bounded_batches_across_ticks_before_held_traffic() {
    let admin_a = signer(ADMIN_SEED);
    let admin_b_seed = [0xa2; 32];
    let admin_b = signer(admin_b_seed);
    let peer = signer(PEER_SEED);

    let registry = mx_registry::Registry::new("t1", [admin_a.public_key(), admin_b.public_key()])
        .expect("registre valide");
    let (store, _) = NoScanStore::new();
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.parents_answer_capacity = core::num::NonZeroUsize::new(2).expect("non nul");
    let mut engine = Engine::with_access(
        store,
        signer(ADMIN_SEED),
        registry,
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );

    let mut targets = Vec::new();
    let mut expected_stored_ids = std::collections::BTreeSet::new();
    let mut all_names = vec![name(STATE)];
    for byte in 0x10..0x15_u8 {
        let key = signer([byte; 32]).public_key();
        targets.push(key);
        let op = enrolment_op(&key, 1_000 + u64::from(byte));
        all_names.push(op.id().clone());
        expected_stored_ids.insert(mx_crypto::op_id(&op));
        let frame = encode_envelope_frame(&sealed(&op, ADMIN_SEED), 400).expect("tient");
        let out = engine
            .handle(Event::FrameReceived {
                from: CLOSED,
                peer: NodeId([0; 32]),
                frame,
                now: host(NOW),
            })
            .expect("ingestion");
        assert!(matches!(
            out.ingestions.as_slice(),
            [Ingestion::Inserted(_)]
        ));
    }
    // Une 6e opération _mx signée par admin_b sur la même entité que la première.
    let shared_rev = {
        let (entity, payload) =
            mx_registry::revocation("t1", &targets[0], mx_core::Hlc::from_raw(500))
                .expect("révocation");
        mx_core::Operation::new(
            entity,
            Vec::new(),
            mx_core::Hlc::from_raw(2_000),
            admin_b.public_key(),
            Priority::Flash,
            payload,
        )
        .expect("opération valide")
    };
    expected_stored_ids.insert(mx_crypto::op_id(&shared_rev));
    let frame = encode_envelope_frame(&sealed(&shared_rev, admin_b_seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            from: CLOSED,
            peer: NodeId([0; 32]),
            frame,
            now: host(NOW),
        })
        .expect("ingestion");

    let mut other = node(PEER_SEED, registry_enrolling(&[]));
    let other_up = other
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let other_fp = fingerprint_frame(&other_up, LINK);

    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let _ = fingerprint_frame(&up, LINK);

    // Trafic retenu pendant l'amorçage : une écriture d'état et une opération _mx locale.
    let state_written = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE),
                priority: Priority::Flash,
                payload: set(&[7]),
            },
            now: host(NOW),
        })
        .expect("état local");
    let [Ingestion::Inserted(state_id)] = state_written.ingestions.as_slice() else {
        panic!("état attendu");
    };
    let held_target = signer([0x20; 32]).public_key();
    let held_mx_draft = enrolment_op(&held_target, 3_000);
    all_names.push(held_mx_draft.id().clone());
    let held_mx_written = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: held_mx_draft.id().clone(),
                priority: Priority::Flash,
                payload: held_mx_draft.payload().to_vec(),
            },
            now: host(NOW),
        })
        .expect("enrôlement local");
    let [Ingestion::Inserted(held_mx_id)] = held_mx_written.ingestions.as_slice() else {
        panic!("enrôlement attendu");
    };

    let keys = vec![admin_a.public_key(), admin_b.public_key()];

    let first = engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(peer.public_key().0),
            frame: other_fp,
            now: host(NOW),
        })
        .expect("divergence");
    let first_ops: Vec<_> = {
        let observer = Observer {
            keys: keys.clone(),
            names: all_names.clone(),
            store: &engine.store().inner,
        };
        send_frames(&first)
            .iter()
            .flat_map(|frame| read_sent_all(frame, &observer))
            .collect()
    };
    assert!(
        first_ops.len() <= 2 && !first_ops.is_empty(),
        "le premier lot doit être borné à 2 opérations _mx, obtenu {}",
        first_ops.len()
    );
    assert_eq!(engine.next_deadline(), Some(NOW));

    let mut emitted_order = Vec::new();
    emitted_order.extend(first_ops.iter().map(|sent| mx_crypto::op_id(sent.op())));

    for step in 1..=8_u64 {
        if engine.next_deadline().is_none() {
            break;
        }
        let ticked = engine
            .handle(Event::Tick {
                now: HostTime::new(UnixMillis(NOW.0 + step), Millis(NOW.0 + step)),
            })
            .expect("tic");
        let batch: Vec<_> = {
            let observer = Observer {
                keys: keys.clone(),
                names: all_names.clone(),
                store: &engine.store().inner,
            };
            send_frames(&ticked)
                .iter()
                .flat_map(|frame| read_sent_all(frame, &observer))
                .collect()
        };
        let mx_in_batch = batch
            .iter()
            .filter(|op| op.op().id().cell() == "_mx" && mx_crypto::op_id(op.op()) != *held_mx_id)
            .count();
        assert!(
            mx_in_batch <= 2,
            "chaque Tick doit émettre au plus 2 opérations _mx du journal, obtenu {mx_in_batch}"
        );
        emitted_order.extend(batch.iter().map(|sent| mx_crypto::op_id(sent.op())));
    }

    assert_eq!(engine.next_deadline(), None);
    let unique: std::collections::BTreeSet<_> = emitted_order.iter().copied().collect();
    assert_eq!(
        unique.len(),
        emitted_order.len(),
        "aucun doublon parmi les opérations émises"
    );
    let mut expected_all = expected_stored_ids;
    expected_all.insert(*held_mx_id);
    expected_all.insert(*state_id);
    assert_eq!(unique, expected_all);
    assert_eq!(
        emitted_order.last(),
        Some(state_id),
        "le trafic applicatif retenu part après toutes les opérations _mx"
    );
}

#[test]
fn registry_sync_resumes_within_same_entity_and_cancels_on_link_down() {
    let admin = signer(ADMIN_SEED);
    let target = signer(REFERENCE_SEED).public_key();
    let peer = signer(PEER_SEED);

    let registry = mx_registry::Registry::new("t1", [admin.public_key()]).expect("registre");
    let (store, _) = NoScanStore::new();
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.parents_answer_capacity = core::num::NonZeroUsize::new(2).expect("non nul");
    let mut engine = Engine::with_access(
        store,
        signer(REFERENCE_SEED),
        registry,
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );

    // 5 opérations ACL sur la MÊME entité `/t1/_mx/state/acl/{fp}` : oblige la reprise intra-entité.
    let mut expected_ids = std::collections::BTreeSet::new();
    let mut acl_entity = None;
    for index in 0..5_u64 {
        let prefix: mx_core::EntityPrefix = format!("c{index}").parse().expect("préfixe");
        let (entity, payload) = mx_registry::acl_grant("t1", &target, &prefix).expect("octroi");
        acl_entity = Some(entity.clone());
        let op = mx_core::Operation::new(
            entity,
            Vec::new(),
            mx_core::Hlc::from_raw(1_000 + index),
            admin.public_key(),
            Priority::Flash,
            payload,
        )
        .expect("op valide");
        expected_ids.insert(mx_crypto::op_id(&op));
        let frame = encode_envelope_frame(&sealed(&op, ADMIN_SEED), 400).expect("tient");
        let out = engine
            .handle(Event::FrameReceived {
                from: CLOSED,
                peer: NodeId([0; 32]),
                frame,
                now: host(NOW),
            })
            .expect("ingestion");
        assert!(matches!(
            out.ingestions.as_slice(),
            [Ingestion::Inserted(_)]
        ));
    }

    let mut other = node(PEER_SEED, registry_enrolling(&[]));
    let other_up = other
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let other_fp = fingerprint_frame(&other_up, LINK);

    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let _ = fingerprint_frame(&up, LINK);

    let first = engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(peer.public_key().0),
            frame: other_fp.clone(),
            now: host(NOW),
        })
        .expect("premier lot");
    assert_eq!(engine.next_deadline(), Some(NOW));

    // Une empreinte divergente reçue pendant une synchronisation en cours ne la réinitialise pas.
    let mid_retry = engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(peer.public_key().0),
            frame: other_fp.clone(),
            now: host(NOW),
        })
        .expect("empreinte en cours");
    assert_eq!(send_frames(&mid_retry).len(), 1);

    let mut emitted = Vec::new();
    let names = vec![acl_entity.expect("entité ACL")];
    let keys = vec![admin.public_key()];
    {
        let observer = Observer {
            keys: keys.clone(),
            names: names.clone(),
            store: &engine.store().inner,
        };
        emitted.extend(
            send_frames(&first)
                .iter()
                .flat_map(|f| read_sent_all(f, &observer))
                .map(|s| mx_crypto::op_id(s.op())),
        );
    }
    assert_eq!(emitted.len(), 2);

    for step in 1..=4_u64 {
        if engine.next_deadline().is_none() {
            break;
        }
        let ticked = engine
            .handle(Event::Tick {
                now: HostTime::new(UnixMillis(NOW.0 + step), Millis(NOW.0 + step)),
            })
            .expect("tic");
        let observer = Observer {
            keys: keys.clone(),
            names: names.clone(),
            store: &engine.store().inner,
        };
        let batch: Vec<_> = send_frames(&ticked)
            .iter()
            .flat_map(|f| read_sent_all(f, &observer))
            .map(|s| mx_crypto::op_id(s.op()))
            .collect();
        assert!(batch.len() <= 2);
        emitted.extend(batch);
    }
    assert_eq!(engine.next_deadline(), None);
    let unique: std::collections::BTreeSet<_> = emitted.iter().copied().collect();
    assert_eq!(unique.len(), emitted.len(), "aucun doublon intra-entité");
    assert_eq!(unique, expected_ids);

    // LinkDown sur un autre lien ne doit pas effacer l'échéance de la reprise en cours sur LINK.
    const OTHER_LINK: LinkId = LinkId(5);
    engine
        .handle(Event::LinkDown { link: LINK })
        .expect("LinkDown");
    let _ = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let _ = engine
        .handle(Event::LinkUp {
            link: OTHER_LINK,
            now: host(NOW),
        })
        .expect("LinkUp OTHER");
    let _ = engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(peer.public_key().0),
            frame: other_fp,
            now: host(NOW),
        })
        .expect("reprise");
    engine
        .handle(Event::LinkDown { link: OTHER_LINK })
        .expect("LinkDown OTHER_LINK");
    assert_eq!(
        engine.next_deadline(),
        Some(NOW),
        "couper un autre lien ne doit pas effacer l'échéance de la synchronisation _mx en cours"
    );

    // LinkDown sur LINK annule la reprise et efface l'échéance.
    engine
        .handle(Event::LinkDown { link: LINK })
        .expect("LinkDown mid-sync");
    assert_eq!(engine.next_deadline(), None);
    let after_down = engine
        .handle(Event::Tick {
            now: HostTime::new(UnixMillis(NOW.0 + 10), Millis(NOW.0 + 10)),
        })
        .expect("tic après coupure");
    assert!(send_frames(&after_down).is_empty());
}

#[test]
fn a_registry_sync_without_credit_waits_for_the_link_ready() {
    let admin = signer(ADMIN_SEED);
    let registry = mx_registry::Registry::new("t1", [admin.public_key()]).expect("registre valide");
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.parents_answer_capacity = core::num::NonZeroUsize::new(2).expect("non nul");
    config.link_credit_frames = core::num::NonZeroUsize::new(1);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(ADMIN_SEED),
        registry,
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    for byte in 0x10..0x15_u8 {
        let key = signer([byte; 32]).public_key();
        let op = enrolment_op(&key, 1_000 + u64::from(byte));
        let frame = encode_envelope_frame(&sealed(&op, ADMIN_SEED), 400).expect("tient");
        deliver(&mut engine, CLOSED, NodeId([0; 32]), frame);
    }
    let mut other = node(PEER_SEED, registry_enrolling(&[]));
    let other_up = other
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let other_fp = fingerprint_frame(&other_up, LINK);
    engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let ready = || Event::LinkReady {
        link: LINK,
        bytes: ReleasedBytes(400),
        now: host(NOW),
    };
    engine.handle(ready()).expect("LinkReady");

    let first = deliver(&mut engine, LINK, NodeId([0; 32]), other_fp);

    assert_eq!(send_frames(&first).len(), 1, "une trame de crédit");
    assert!(
        engine.next_deadline().is_none_or(|due| due > NOW),
        "{:?}",
        engine.next_deadline()
    );
    let mut frames = 1;
    for _ in 0..20 {
        frames += send_frames(&engine.handle(ready()).expect("LinkReady")).len();
        if engine.next_deadline() == Some(NOW) {
            frames += send_frames(&tick(&mut engine, NOW.0)).len();
        }
    }
    assert!(frames > 1, "le parcours reprend : {frames}");
    assert!(engine.next_deadline().is_none_or(|due| due > NOW));
}
