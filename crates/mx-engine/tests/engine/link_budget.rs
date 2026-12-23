//! Budget par lien : encodage asymétrique, opération sautée sur un lien trop étroit, signal
//! quand aucun lien ne peut la porter, et indice de nom en réponse à une demande de nom.

use mx_core::{NodeId, Operation, Priority, UnixMillis};
use mx_crypto::{name_short_id, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_name_hint_frame, encode_parents_request_frame,
    Action, Engine, EngineError, Event, FrameBody, FrameBudget, FrameError, Ingestion, LinkId,
    NameHint, Output, ParentsRequest,
};
use mx_ports::{AllowAll, Frame, LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    acl_retraction_op, name, open_link, read_sent, registry_enrolling, registry_with_grants,
    sealed, signer, state_at, stored, Observer, Sent, ADMIN_SEED, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const WRITER_SEED: [u8; 32] = [0x09; 32];
const OBS: &str = "/t1/c42/obs/track/7f3a";
const STATE: &str = "/t1/c42/state/track/7f3a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const SMALL: LinkId = LinkId(1);
const LARGE: LinkId = LinkId(2);

fn node() -> TestEngine {
    Engine::with_access(
        MemStore::new(),
        signer(WRITER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        crate::support::quiet_config(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn node_with_two_links() -> TestEngine {
    let mut engine = node();
    engine.set_link_frame_budget(SMALL, FrameBudget(200));
    engine.set_link_frame_budget(LARGE, FrameBudget(1_200));
    open_link(&mut engine, SMALL);
    open_link(&mut engine, LARGE);
    engine
}

fn write(engine: &mut TestEngine, entity: &str, payload_len: usize) -> Output {
    let mut output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority: Priority::Routine,
                payload: vec![7; payload_len],
            },
            now: NOW,
        })
        .expect("écriture");
    let tick = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: mx_core::Millis(NOW.0),
        })
        .expect("Tick");
    output.actions.extend(tick.actions);
    output.ingestions.extend(tick.ingestions);
    output
}

fn frames_to(output: &Output, link: LinkId) -> Vec<&Frame> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { to, frame } if *to == link => Some(frame),
            _ => None,
        })
        .collect()
}

fn observed(engine: &TestEngine, frame: &Frame) -> Sent {
    let observer = Observer {
        keys: vec![signer(WRITER_SEED).public_key()],
        names: vec![name(OBS)],
        store: engine.store(),
    };
    read_sent(frame, &observer)
}

#[test]
fn an_unset_link_follows_the_configured_budget_and_a_set_link_its_own() {
    let mut engine = node();
    assert_eq!(engine.link_frame_budget(SMALL), FrameBudget(200));
    engine.set_link_frame_budget(SMALL, FrameBudget(1_200));
    assert_eq!(engine.link_frame_budget(SMALL), FrameBudget(1_200));
    assert_eq!(engine.link_frame_budget(LARGE), FrameBudget(200));
}

#[test]
fn a_full_name_that_fits_goes_in_full_on_a_small_link_as_on_a_large_one() {
    let mut engine = node_with_two_links();
    write(&mut engine, OBS, 32);
    let output = write(&mut engine, OBS, 32);
    let small = frames_to(&output, SMALL);
    let large = frames_to(&output, LARGE);
    assert_eq!(small.len(), 1);
    assert_eq!(large.len(), 1);
    assert!(small[0].bytes.len() <= 200);
    assert!(matches!(
        observed(&engine, small[0]),
        Sent::CompressedFull(_)
    ));
    assert!(matches!(
        observed(&engine, large[0]),
        Sent::CompressedFull(_)
    ));
}

#[test]
fn the_short_id_is_targeted_on_a_small_link_when_the_full_name_exceeds_its_budget() {
    let mut engine = node_with_two_links();
    let output = write(&mut engine, OBS, 100);
    let small = frames_to(&output, SMALL);
    let large = frames_to(&output, LARGE);
    assert_eq!(small.len(), 1);
    assert_eq!(large.len(), 1);
    assert!(small[0].bytes.len() <= 200);
    assert!(matches!(
        observed(&engine, small[0]),
        Sent::CompressedShort(_)
    ));
    assert!(large[0].bytes.len() > 200);
    assert!(matches!(
        observed(&engine, large[0]),
        Sent::CompressedFull(_)
    ));
}

#[test]
fn an_operation_beyond_a_link_budget_is_sent_on_the_large_link_and_skipped_on_the_small_one() {
    let mut engine = node_with_two_links();
    let output = write(&mut engine, OBS, 187);
    assert!(frames_to(&output, SMALL).is_empty());
    let large = frames_to(&output, LARGE);
    assert_eq!(large.len(), 1);
    assert!(large[0].bytes.len() > 250 && large[0].bytes.len() <= 400);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert!(!output
        .actions
        .iter()
        .any(|action| matches!(action, Action::NoLinkFits(_))));
    assert_eq!(stored(engine.store()), 1);

    let later = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: mx_core::Millis(NOW.0),
        })
        .expect("Tick");
    assert!(later.actions.is_empty());
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn an_operation_that_no_open_link_can_carry_is_signalled() {
    let mut engine = node();
    engine.set_link_frame_budget(LARGE, FrameBudget(1_200));
    open_link(&mut engine, SMALL);
    let output = write(&mut engine, OBS, 187);
    assert!(frames_to(&output, SMALL).is_empty());
    let [Ingestion::Inserted(id)] = output.ingestions.as_slice() else {
        panic!("insertion attendue, obtenu {output:?}");
    };
    assert_eq!(
        output
            .actions
            .iter()
            .filter(|action| matches!(action, Action::NoLinkFits(_)))
            .collect::<Vec<_>>(),
        vec![&Action::NoLinkFits(*id)]
    );
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn no_signal_is_raised_when_no_link_is_open() {
    let mut engine = node();
    engine.set_link_frame_budget(LARGE, FrameBudget(1_200));
    let output = write(&mut engine, OBS, 187);
    assert!(output
        .actions
        .iter()
        .all(|action| !matches!(action, Action::NoLinkFits(_) | Action::Send { .. })));
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn a_write_beyond_every_budget_the_node_can_use_is_refused_and_stores_nothing() {
    let mut engine = node();
    engine.set_link_frame_budget(LARGE, FrameBudget(1_200));
    let result = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: name(OBS),
            priority: Priority::Routine,
            payload: vec![7; 1_200],
        },
        now: NOW,
    });
    assert!(matches!(
        result,
        Err(EngineError::Frame(FrameError::TooLarge {
            budget: 1_200,
            ..
        }))
    ));
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn the_registry_fingerprint_of_a_link_up_is_checked_against_the_link_budget() {
    let mut engine = node();
    engine.set_link_frame_budget(SMALL, FrameBudget(10));
    let result = engine.handle(Event::LinkUp {
        link: SMALL,
        now: NOW,
    });
    assert!(matches!(
        result,
        Err(EngineError::Frame(FrameError::TooLarge { budget: 10, .. }))
    ));
}

fn holder_of_a_large_op() -> (TestEngine, Operation) {
    let mut engine = node_with_two_links();
    let op = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC,
        Vec::new(),
        vec![5; 220],
    );
    let frame = encode_envelope_frame(&sealed(&op, REFERENCE_SEED), 1_200).expect("tient");
    assert!(frame.bytes.len() > 250);
    let received = engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: LARGE,
            frame,
            now: NOW,
        })
        .expect("réception");
    assert!(matches!(
        received.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    (engine, op)
}

fn ask_by_prefix(engine: &mut TestEngine, from: LinkId, op: &Operation) -> Output {
    let request = ParentsRequest::new(vec![mx_crypto::op_id(op).prefix()], Vec::new())
        .expect("demande valide");
    let frame = encode_parents_request_frame(&request, 200).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from,
            frame,
            now: NOW,
        })
        .expect("demande")
}

#[test]
fn an_answer_is_sized_by_the_budget_of_the_link_that_asked() {
    let (mut engine, op) = holder_of_a_large_op();
    let on_small = ask_by_prefix(&mut engine, SMALL, &op);
    assert!(on_small.actions.is_empty());
    let on_large = ask_by_prefix(&mut engine, LARGE, &op);
    let frames = frames_to(&on_large, LARGE);
    assert_eq!(frames.len(), 1);
    assert!(frames[0].bytes.len() > 250);
}

fn name_request(entity: &str) -> Frame {
    let request =
        ParentsRequest::new(Vec::new(), vec![name_short_id(&name(entity))]).expect("une référence");
    encode_parents_request_frame(&request, 200).expect("tient")
}

fn ask_name(engine: &mut TestEngine, from: LinkId, entity: &str) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from,
            frame: name_request(entity),
            now: NOW,
        })
        .expect("demande")
}

#[test]
fn a_name_request_for_a_known_name_is_answered_with_a_name_hint_not_with_operations() {
    let (mut engine, _) = holder_of_a_large_op();
    let output = ask_name(&mut engine, LARGE, STATE);
    let [Action::Send { to, frame }] = output.actions.as_slice() else {
        panic!("un indice attendu, obtenu {output:?}");
    };
    assert_eq!(*to, LARGE);
    let expected = NameHint::new(name_short_id(&name(STATE)), name(STATE)).expect("cohérent");
    assert_eq!(decode_frame(frame), Ok(FrameBody::NameHint(expected)));
    assert!(frame.bytes.len() < 60);
}

#[test]
fn a_name_hint_is_sent_only_on_a_link_whose_budget_holds_it() {
    let (mut engine, _) = holder_of_a_large_op();
    let hint = NameHint::new(name_short_id(&name(STATE)), name(STATE)).expect("cohérent");
    let len = encode_name_hint_frame(&hint, usize::MAX)
        .expect("tient")
        .bytes
        .len();
    engine.set_link_frame_budget(SMALL, FrameBudget(len - 1));
    assert!(ask_name(&mut engine, SMALL, STATE).actions.is_empty());
    engine.set_link_frame_budget(SMALL, FrameBudget(len));
    let output = ask_name(&mut engine, SMALL, STATE);
    assert_eq!(frames_to(&output, SMALL).len(), 1);
}

#[test]
fn a_name_hint_inherits_the_highest_priority_of_the_entity_and_leaves_first() {
    let mut engine = node();
    engine.set_link_frame_budget(LARGE, FrameBudget(400));
    open_link(&mut engine, LARGE);
    let routine = state_at(REFERENCE_SEED, STATE, REFERENCE_HLC, Vec::new(), vec![1]);
    let urgent = Operation::new(
        name(STATE),
        Vec::new(),
        mx_core::Hlc::from_raw(REFERENCE_HLC + 1),
        signer(REFERENCE_SEED).public_key(),
        Priority::Flash,
        crate::support::set(&[2]),
    )
    .expect("racine");
    let other = state_at(
        REFERENCE_SEED,
        "/t1/c42/state/track/9999",
        REFERENCE_HLC + 2,
        Vec::new(),
        vec![3],
    );
    for op in [&routine, &urgent, &other] {
        let frame = encode_envelope_frame(&sealed(op, REFERENCE_SEED), 400).expect("tient");
        engine
            .handle(Event::FrameReceived {
                peer: NodeId([0; 32]),
                from: LARGE,
                frame,
                now: NOW,
            })
            .expect("réception");
    }
    let request = ParentsRequest::new(
        vec![mx_crypto::op_id(&other).prefix()],
        vec![name_short_id(&name(STATE))],
    )
    .expect("deux références");
    let output = engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: LARGE,
            frame: encode_parents_request_frame(&request, 200).expect("tient"),
            now: NOW,
        })
        .expect("demande");
    let [Action::Send { frame, .. }] = output.actions.as_slice() else {
        panic!("une trame attendue, obtenu {output:?}");
    };
    let Ok(FrameBody::Composite(items)) = decode_frame(frame) else {
        panic!("trame composite attendue");
    };
    assert!(matches!(items.first(), Some(FrameBody::NameHint(_))));
    assert_eq!(items.len(), 2);
}

#[test]
fn a_long_acl_retraction_crosses_a_small_link_in_short_form_and_a_name_hint_unblocks_the_peer() {
    const PREFIX: &str = "c42/state/track/aaaaaaaaaaaaaaaaaaaa";
    let target = signer([0x0b; 32]).public_key();
    let grants = [(target, PREFIX)];
    let mut sender: Engine<MemStore, Ed25519Signer> = Engine::new(
        MemStore::new(),
        signer(ADMIN_SEED),
        registry_with_grants(&[target], &grants),
        crate::support::quiet_config(),
        mx_custody::StaticPolicy::unsecured(),
    );
    let mut receiver: Engine<MemStore, Ed25519Signer> = Engine::new(
        MemStore::new(),
        signer(WRITER_SEED),
        registry_with_grants(&[target], &grants),
        crate::support::quiet_config(),
        mx_custody::StaticPolicy::unsecured(),
    );
    let sender_node = NodeId(signer(ADMIN_SEED).public_key().0);
    let receiver_node = NodeId(signer(WRITER_SEED).public_key().0);
    sender.set_link_frame_budget(SMALL, FrameBudget(200));
    receiver.set_link_frame_budget(SMALL, FrameBudget(200));
    let up_sender = sender
        .handle(Event::LinkUp {
            link: SMALL,
            now: NOW,
        })
        .expect("LinkUp");
    let up_receiver = receiver
        .handle(Event::LinkUp {
            link: SMALL,
            now: NOW,
        })
        .expect("LinkUp");
    for (engine, peer, output) in [
        (&mut receiver, sender_node, up_sender),
        (&mut sender, receiver_node, up_receiver),
    ] {
        let [Action::Send { frame, .. }] = output.actions.as_slice() else {
            panic!("une empreinte attendue, obtenu {output:?}");
        };
        engine
            .handle(Event::FrameReceived {
                from: SMALL,
                peer,
                frame: frame.clone(),
                now: NOW,
            })
            .expect("empreinte");
    }

    let retraction = acl_retraction_op(&target, PREFIX, REFERENCE_HLC, 2_000);
    let full = mx_crypto::compress(&sealed(&retraction, ADMIN_SEED))
        .expect("compressible")
        .encode()
        .len();
    assert!(full + 1 > 200, "le nom complet ne tient pas : {full}");
    let (entity, payload) = mx_registry::acl_retraction(
        "t1",
        &target,
        &PREFIX.parse().expect("préfixe"),
        mx_core::Hlc::from_raw(REFERENCE_HLC),
    )
    .expect("retrait ACL");
    let written = sender
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity,
                priority: Priority::Flash,
                payload,
            },
            now: NOW,
        })
        .expect("écriture");
    let [Ingestion::Inserted(retraction_id)] = written.ingestions.as_slice() else {
        panic!("insertion attendue, obtenu {written:?}");
    };
    let retraction_id = *retraction_id;
    let tick = sender
        .handle(Event::Tick {
            now: NOW,
            monotonic: mx_core::Millis(NOW.0),
        })
        .expect("Tick");
    let mut sent = written.actions;
    sent.extend(tick.actions);
    let [Action::Send { frame, .. }] = sent.as_slice() else {
        panic!("une trame attendue, obtenu {sent:?}");
    };
    assert!(frame.bytes.len() <= 200);

    let waiting = receiver
        .handle(Event::FrameReceived {
            from: SMALL,
            peer: sender_node,
            frame: frame.clone(),
            now: NOW,
        })
        .expect("réception");
    assert!(matches!(
        waiting.ingestions.as_slice(),
        [Ingestion::AwaitingReferences { .. }]
    ));
    let [Action::Send { frame: request, .. }] = waiting.actions.as_slice() else {
        panic!("une demande de nom attendue, obtenu {waiting:?}");
    };

    let answer = sender
        .handle(Event::FrameReceived {
            from: SMALL,
            peer: receiver_node,
            frame: request.clone(),
            now: NOW,
        })
        .expect("demande");
    let [Action::Send { frame: hint, .. }] = answer.actions.as_slice() else {
        panic!("un indice attendu, obtenu {answer:?}");
    };
    assert!(matches!(decode_frame(hint), Ok(FrameBody::NameHint(_))));
    assert!(hint.bytes.len() < 80);

    let unblocked = receiver
        .handle(Event::FrameReceived {
            from: SMALL,
            peer: sender_node,
            frame: hint.clone(),
            now: NOW,
        })
        .expect("indice");
    assert_eq!(
        unblocked.ingestions,
        vec![Ingestion::Inserted(retraction_id)]
    );
    assert_eq!(receiver.next_deadline(), None);
}
