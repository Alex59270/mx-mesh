use mx_core::{Millis, NodeId, Priority, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_parents_request_frame, Action, Engine,
    EngineConfig, EngineError, Event, FrameBody, FrameBudget, FrameError, Ingestion, LinkId,
    Output, ParentsRequest, RetryLimit,
};
use mx_ports::AllowAll;
use mx_ports::{Frame, LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    enrolment_op, name, read_sent, read_sent_all, registry_enrolling, sealed, set, signer,
    state_at, Observer, ADMIN_SEED, REFERENCE_HLC, REFERENCE_SEED,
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
            now: NOW,
        })
        .expect("LinkUp A");
    let b_up = b
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp B");
    let a_fp = fingerprint_frame(&a_up, LINK);
    let b_fp = fingerprint_frame(&b_up, LINK);
    assert_eq!(a_fp, b_fp);

    // B reçoit l'empreinte de A et sort d'amorçage ; B -> A est perdu.
    let b_released = deliver(&mut b, LINK, NodeId(author.public_key().0), a_fp.clone());
    assert_eq!(b_released, Output::default());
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
    assert_eq!(a_released, Output::default());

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
                now: NOW,
            })
            .expect("LinkUp A");
        let b_up = b
            .handle(Event::LinkUp {
                link: LINK,
                now: NOW,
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
fn duplicate_or_crossed_fingerprints_after_bootstrap_stop_after_a_bounded_count() {
    let author = signer(REFERENCE_SEED);
    let peer = signer(PEER_SEED);
    let registry = || registry_enrolling(&[author.public_key(), peer.public_key()]);
    let mut a = node(REFERENCE_SEED, registry());
    let mut b = node(PEER_SEED, registry());

    // Un lien fermé ignore toute empreinte.
    let a_up = a
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp A");
    let b_up = b
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp B");
    let a_fp = fingerprint_frame(&a_up, LINK);
    let b_fp = fingerprint_frame(&b_up, LINK);
    assert_eq!(
        deliver(&mut b, CLOSED, NodeId(author.public_key().0), a_fp.clone()),
        Output::default()
    );

    // Les deux nœuds sortent normalement d'amorçage.
    assert_eq!(
        deliver(&mut a, LINK, NodeId(peer.public_key().0), b_fp.clone()),
        Output::default()
    );
    assert_eq!(
        deliver(&mut b, LINK, NodeId(author.public_key().0), a_fp.clone()),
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
    assert!(replies_b > 0, "B doit avoir répondu au moins une fois");
    assert_eq!(replies_b, 8);
    assert_eq!(replies_a, 8);

    // Après LinkDown + LinkUp, le plafond est réinitialisé.
    b.handle(Event::LinkDown { link: LINK }).expect("LinkDown");
    let b_reup = b
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let _ = fingerprint_frame(&b_reup, LINK);
    assert_eq!(
        deliver(&mut b, LINK, NodeId(author.public_key().0), a_fp.clone()),
        Output::default()
    );
    let after_reset = deliver(&mut b, LINK, NodeId(author.public_key().0), a_fp);
    assert_eq!(send_frames(&after_reset), vec![b_fp]);
}
