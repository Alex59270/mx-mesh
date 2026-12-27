use mx_ports::AllowAll;
use std::cell::Cell;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{Envelope, Millis, OpId, Operation, Signature, UnixMillis};
use mx_crypto::{
    author_fingerprint, compress, compress_batch, compress_batch_short, compress_proof_short,
    compress_short, envelope_digest, name_short_id, op_id, seal_batch, seal_batch_proof,
    Ed25519Signer, OpenError, ResolveError,
};
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_envelope_frame, encode_name_hint_frame,
    encode_parents_request_frame, Action, Engine, EngineConfig, Event, FrameBody, FrameBudget,
    HostTime, Ingestion, LinkId, MissingData, NameHint, Output, ParentsRequest, Refusal,
    RetryLimit,
};
use mx_ports::{EntityUpdate, Frame, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    enrolment_op, enrolment_op_by, host, obs_at, open_link, refilled_each_ms, registry_enrolling,
    sealed, set_value, signer, state_at, stored, FlakyStore, ADMIN_SEED, REFERENCE_HLC,
    REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const STATE: &str = "/t1/c42/state/track/7f3a";
const OBS: &str = "/t1/c42/obs/track/7f3a";
const STRANGER_SEED: [u8; 32] = [0x44; 32];
const ORIGIN: LinkId = LinkId(7);
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const DELAY: u64 = 100;

fn engine_with(configure: impl FnOnce(&mut EngineConfig)) -> TestEngine {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.parents_retry_delay = Millis(DELAY);
    configure(&mut config);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link(&mut engine, ORIGIN);
    engine
}

fn node() -> TestEngine {
    engine_with(|_| {})
}

fn state(offset: u64, parents: Vec<OpId>) -> Operation {
    state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + offset,
        parents,
        vec![offset.to_le_bytes()[0]],
    )
}

fn form_0(op: &Operation, seed: [u8; 32]) -> Frame {
    encode_envelope_frame(&sealed(op, seed), 400).expect("tient")
}

fn form_3(op: &Operation) -> Frame {
    let unit = compress(&sealed(op, REFERENCE_SEED)).expect("compressible");
    encode_compressed_frame(&unit, 400).expect("tient")
}

fn short_form_3(op: &Operation) -> Frame {
    let unit = compress_short(&sealed(op, REFERENCE_SEED)).expect("compressible");
    encode_compressed_frame(&unit, 400).expect("tient")
}

fn deliver(engine: &mut TestEngine, frame: Frame) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: ORIGIN,
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

fn tick(engine: &mut TestEngine, at: u64) -> Output {
    engine
        .handle(Event::Tick {
            now: HostTime::new(UnixMillis(at), Millis(at)),
        })
        .expect("tic")
}

fn digest_of(frame: &Frame) -> mx_crypto::EnvelopeDigest {
    envelope_digest(frame.bytes.get(1..).expect("étiquette"))
}

fn missing_parents(parents: &[OpId]) -> MissingData {
    MissingData {
        names: Vec::new(),
        authors: Vec::new(),
        parents: parents.iter().map(OpId::prefix).collect(),
    }
}

fn parents_request(parents: &[OpId]) -> Frame {
    let prefixes = parents.iter().map(OpId::prefix).collect();
    let request = ParentsRequest::new(prefixes, Vec::new()).expect("références");
    encode_parents_request_frame(&request, 200).expect("tient")
}

fn publication(op: &Operation) -> Action {
    Action::Publish(EntityUpdate {
        entity: op.id().clone(),
        hlc: op.hlc(),
        value: match op.class() {
            mx_core::DataClass::Obs => op.payload().to_vec(),
            _ => set_value(op),
        },
    })
}

#[test]
fn a_compressed_op_with_a_missing_parent_waits_and_asks_the_origin_by_prefix() {
    let mut engine = node();
    let parent = state(0, Vec::new());
    let frame = form_3(&state(1, vec![op_id(&parent)]));
    let output = deliver(&mut engine, frame.clone());
    assert_eq!(
        output,
        Output {
            actions: vec![Action::Send {
                to: ORIGIN,
                frame: parents_request(&[op_id(&parent)]),
            }],
            ingestions: vec![Ingestion::AwaitingReferences {
                digest: digest_of(&frame),
                missing: missing_parents(&[op_id(&parent)]),
            }],
        }
    );
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn the_parent_arriving_resolves_the_waiting_frame_which_is_published_after_it() {
    let mut engine = node();
    let parent = state(0, Vec::new());
    let child = state(1, vec![op_id(&parent)]);
    deliver(&mut engine, form_3(&child));
    let output = deliver(&mut engine, form_0(&parent, REFERENCE_SEED));
    assert_eq!(
        output,
        Output {
            actions: vec![publication(&parent), publication(&child)],
            ingestions: vec![
                Ingestion::Inserted(op_id(&parent)),
                Ingestion::Inserted(op_id(&child)),
            ],
        }
    );
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn a_chain_of_waiting_frames_resolves_when_its_root_arrives() {
    let mut engine = node();
    let root = state(0, Vec::new());
    let middle = state(1, vec![op_id(&root)]);
    let leaf = state(2, vec![op_id(&middle)]);
    deliver(&mut engine, form_3(&leaf));
    deliver(&mut engine, form_3(&middle));
    let output = deliver(&mut engine, form_0(&root, REFERENCE_SEED));
    assert_eq!(
        output.ingestions,
        vec![
            Ingestion::Inserted(op_id(&root)),
            Ingestion::Inserted(op_id(&middle)),
            Ingestion::Inserted(op_id(&leaf)),
        ]
    );
}

#[test]
fn the_same_unresolved_frame_received_twice_takes_one_entry_and_one_request() {
    let mut engine = engine_with(|config| {
        config.unverified_wait_capacity = NonZeroUsize::new(2).expect("non nul");
    });
    let child = state(1, vec![OpId([1; 32])]);
    let frame = form_3(&child);
    let first = deliver(&mut engine, frame.clone());
    let second = deliver(&mut engine, frame);
    assert_eq!(second.ingestions, first.ingestions);
    assert!(second.actions.is_empty());
    deliver(&mut engine, form_3(&state(2, vec![OpId([2; 32])])));
    assert_eq!(engine.evicted(), 0);
}

#[test]
fn a_flood_of_unverified_frames_fills_its_buffer_without_evicting_a_verified_op() {
    let mut engine = engine_with(|config| {
        config.parents_wait_capacity = NonZeroUsize::MIN;
        config.unverified_wait_capacity = NonZeroUsize::new(2).expect("non nul");
    });
    let parent = state(0, Vec::new());
    let child = state(1, vec![op_id(&parent)]);
    deliver(&mut engine, form_0(&child, REFERENCE_SEED));
    for offset in 10u8..15 {
        deliver(
            &mut engine,
            form_3(&state(u64::from(offset), vec![OpId([offset; 32])])),
        );
    }
    assert_eq!(engine.evicted(), 3);
    let output = deliver(&mut engine, form_0(&parent, REFERENCE_SEED));
    assert_eq!(
        output.ingestions,
        vec![
            Ingestion::Inserted(op_id(&parent)),
            Ingestion::Inserted(op_id(&child)),
        ]
    );
}

#[test]
fn an_eviction_of_the_verified_buffer_is_counted_apart_from_the_abandonments() {
    let mut engine = engine_with(|config| config.parents_wait_capacity = NonZeroUsize::MIN);
    deliver(
        &mut engine,
        form_0(&state(1, vec![OpId([1; 32])]), REFERENCE_SEED),
    );
    assert_eq!(engine.evicted(), 0);
    deliver(
        &mut engine,
        form_0(&state(2, vec![OpId([2; 32])]), REFERENCE_SEED),
    );
    assert_eq!(engine.evicted(), 1);
    assert_eq!(engine.abandoned(), 0);
}

#[test]
fn an_abandonment_after_the_retries_is_not_an_eviction() {
    let mut engine = engine_with(|config| config.parents_retry_limit = RetryLimit(0));
    deliver(&mut engine, form_3(&state(1, vec![OpId([1; 32])])));
    tick(&mut engine, NOW.0 + 2 * DELAY);
    assert_eq!(engine.abandoned(), 1);
    assert_eq!(engine.evicted(), 0);
}

#[test]
fn a_resolved_entry_with_an_invalid_signature_is_refused_and_dropped() {
    let mut engine = node();
    let parent = state(0, Vec::new());
    let child = state(1, vec![op_id(&parent)]);
    let forged = mx_core::CompressedUnit::new(
        &child,
        mx_core::NameRef::Full(child.id().clone()),
        author_fingerprint(&signer(REFERENCE_SEED).public_key()),
        Signature([0x5a; 64]),
    );
    let frame = encode_compressed_frame(&forged, 400).expect("tient");
    let waiting = deliver(&mut engine, frame);
    assert!(matches!(
        waiting.ingestions.as_slice(),
        [Ingestion::AwaitingReferences { .. }]
    ));
    let output = deliver(&mut engine, form_0(&parent, REFERENCE_SEED));
    assert_eq!(
        output.ingestions,
        vec![
            Ingestion::Inserted(op_id(&parent)),
            Ingestion::Refused(Refusal::Resolve(ResolveError::InvalidSignature)),
        ]
    );
    assert_eq!(engine.next_deadline(), None);
    assert_eq!(engine.abandoned(), 0);
    assert_eq!(stored(engine.store()), 1);
}

fn stranger_obs() -> Operation {
    obs_at(STRANGER_SEED, OBS, REFERENCE_HLC, vec![1])
}

fn stranger_frames() -> [(&'static str, Frame); 2] {
    let canonical = form_0(&stranger_obs(), STRANGER_SEED);
    let unit = compress(&sealed(&stranger_obs(), STRANGER_SEED)).expect("compressible");
    let compressed = encode_compressed_frame(&unit, 400).expect("tient");
    [("canonique", canonical), ("compressée", compressed)]
}

fn stranger_key() -> mx_core::PublicKey {
    signer(STRANGER_SEED).public_key()
}

#[test]
fn an_unknown_author_waits_without_any_request_in_both_forms() {
    for (form, frame) in stranger_frames() {
        let mut engine = node();
        let output = deliver(&mut engine, frame.clone());
        assert_eq!(
            output,
            Output {
                actions: Vec::new(),
                ingestions: vec![Ingestion::AwaitingReferences {
                    digest: digest_of(&frame),
                    missing: MissingData {
                        names: Vec::new(),
                        authors: vec![author_fingerprint(&stranger_key())],
                        parents: Vec::new(),
                    },
                }],
            },
            "forme {form}"
        );
        assert_eq!(stored(engine.store()), 0, "forme {form}");
    }
}

#[test]
fn the_enrolment_received_afterwards_resolves_the_waiting_frame_in_both_forms() {
    for (form, frame) in stranger_frames() {
        let mut engine = node();
        deliver(&mut engine, frame);
        let enrolment = enrolment_op(&stranger_key(), 1_000);
        let output = deliver(&mut engine, form_0(&enrolment, ADMIN_SEED));
        assert_eq!(
            output,
            Output {
                actions: vec![publication(&stranger_obs())],
                ingestions: vec![
                    Ingestion::Inserted(op_id(&enrolment)),
                    Ingestion::Inserted(op_id(&stranger_obs())),
                ],
            },
            "forme {form}"
        );
        assert_eq!(engine.next_deadline(), None, "forme {form}");
    }
}

#[test]
fn without_enrolment_an_unknown_author_expires_after_the_total_delay_of_the_retries() {
    for (form, frame) in stranger_frames() {
        let mut engine = engine_with(|config| config.parents_retry_limit = RetryLimit(2));
        deliver(&mut engine, frame);
        for _ in 0..2 {
            let at = engine.next_deadline().expect("échéance").0;
            assert_eq!(tick(&mut engine, at), Output::default(), "forme {form}");
            assert_eq!(engine.abandoned(), 0, "forme {form}");
        }
        let last = engine.next_deadline().expect("échéance").0;
        assert_eq!(
            tick(&mut engine, last - 1),
            Output::default(),
            "forme {form}"
        );
        assert_eq!(engine.abandoned(), 0, "forme {form}");
        assert_eq!(tick(&mut engine, last), Output::default(), "forme {form}");
        assert_eq!(engine.abandoned(), 1, "forme {form}");
        assert_eq!(engine.next_deadline(), None, "forme {form}");
    }
}

#[test]
fn a_known_author_revoked_at_the_hlc_stays_refused_in_both_forms() {
    let enrolled = signer(STRANGER_SEED).public_key();
    for (form, frame) in stranger_frames() {
        let mut engine = Engine::with_access(
            MemStore::new(),
            signer([0x09; 32]),
            registry_enrolling(&[]),
            EngineConfig::default(),
            mx_custody::StaticPolicy::unsecured(),
            AllowAll,
        );
        deliver(
            &mut engine,
            form_0(&enrolment_op(&enrolled, 1_000), ADMIN_SEED),
        );
        let revocation = crate::support::revocation_op(
            &enrolled,
            0,
            2_000,
            vec![op_id(&enrolment_op(&enrolled, 1_000))],
        );
        deliver(&mut engine, form_0(&revocation, ADMIN_SEED));
        let output = deliver(&mut engine, frame);
        assert_eq!(
            output.ingestions,
            vec![Ingestion::Refused(Refusal::Unauthorized {
                author: enrolled,
                hlc: mx_core::Hlc::from_raw(REFERENCE_HLC),
            })],
            "forme {form}"
        );
    }
}

#[test]
fn a_batch_missing_more_references_than_a_request_holds_asks_for_the_first_eight() {
    let names: Vec<_> = (0..9)
        .map(|index| format!("/t1/c42/obs/track/{index:04x}"))
        .collect();
    let ops: Vec<Operation> = names
        .iter()
        .zip(0u64..)
        .map(|(name, offset)| obs_at(REFERENCE_SEED, name, REFERENCE_HLC + offset, vec![1]))
        .collect();
    let batch = seal_batch(&ops, &signer(REFERENCE_SEED)).expect("lot");
    let compressed = compress_batch_short(&batch).expect("compressible");
    let frame = Frame {
        bytes: [&[0x00][..], &compressed.encode()].concat(),
    };
    let mut engine = engine_with(|config| config.frame_budget = FrameBudget(1_000));
    let output = deliver(&mut engine, frame);
    let [Action::Send { frame: request, .. }] = output.actions.as_slice() else {
        panic!("une demande attendue, obtenu {output:?}");
    };
    let Ok(FrameBody::ParentsRequest(request)) = decode_frame(request) else {
        panic!("demande attendue");
    };
    assert_eq!(request.names().len(), mx_engine::MAX_REQUEST_REFS);
    let [Ingestion::AwaitingReferences { missing, .. }] = output.ingestions.as_slice() else {
        panic!("attente attendue, obtenu {output:?}");
    };
    assert_eq!(missing.names.len(), 9);
}

#[test]
fn a_short_name_unknown_is_asked_by_its_short_identifier() {
    let mut engine = node();
    let op = obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC, vec![1]);
    let output = deliver(&mut engine, short_form_3(&op));
    let short = name_short_id(op.id());
    let request = ParentsRequest::new(Vec::new(), vec![short]).expect("une référence");
    assert_eq!(
        output.actions,
        vec![Action::Send {
            to: ORIGIN,
            frame: encode_parents_request_frame(&request, 200).expect("tient"),
        }]
    );
}

fn holding(ops: &[Operation], frame_budget: usize) -> TestEngine {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(frame_budget);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer([0x0a; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link(&mut engine, LinkId(3));
    open_link(&mut engine, ORIGIN);
    for op in ops {
        deliver(&mut engine, form_0(op, REFERENCE_SEED));
    }
    engine
}

fn name_request(entity: &str) -> Frame {
    let short = name_short_id(&crate::support::name(entity));
    let request = ParentsRequest::new(Vec::new(), vec![short]).expect("une référence");
    encode_parents_request_frame(&request, 200).expect("tient")
}

fn asked(engine: &mut TestEngine, entity: &str) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(3),
            frame: name_request(entity),
            now: host(NOW),
        })
        .expect("demande")
}

fn root_of_size(offset: u64, size: usize) -> Operation {
    state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + offset,
        Vec::new(),
        vec![7; size],
    )
}

#[test]
fn a_name_request_is_answered_with_one_name_hint_whatever_the_operations_of_the_entity() {
    for (first_size, second_size) in [(1, 40), (40, 1)] {
        let first = root_of_size(0, first_size);
        let second = root_of_size(1, second_size);
        let child = state(2, vec![op_id(&second)]);
        let mut neighbour = holding(&[first, second, child], 400);
        let output = asked(&mut neighbour, STATE);
        let [Action::Send { to, frame }] = output.actions.as_slice() else {
            panic!("une réponse attendue, obtenu {output:?}");
        };
        assert_eq!(*to, LinkId(3));
        let hint = NameHint::new(
            name_short_id(&crate::support::name(STATE)),
            crate::support::name(STATE),
        )
        .expect("indice cohérent");
        assert_eq!(
            decode_frame(frame),
            Ok(FrameBody::NameHint(hint)),
            "tailles {first_size} et {second_size}"
        );
    }
}

#[test]
fn a_name_request_stays_unanswered_when_the_name_is_unknown() {
    let root = root_of_size(0, 1);
    let mut neighbour = holding(std::slice::from_ref(&root), 400);
    assert_eq!(
        asked(&mut neighbour, "/t1/c42/state/track/0000"),
        Output::default()
    );
}

#[test]
fn the_answer_to_a_name_request_unblocks_the_frame_that_carried_the_short_name() {
    let first = obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC, vec![1]);
    let second = obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC + 1, vec![2]);
    let mut neighbour = holding(std::slice::from_ref(&first), 400);
    let mut receiver = node();
    let waiting = deliver(&mut receiver, short_form_3(&second));
    assert!(matches!(
        waiting.ingestions.as_slice(),
        [Ingestion::AwaitingReferences { .. }]
    ));
    let [Action::Send { frame: request, .. }] = waiting.actions.as_slice() else {
        panic!("une demande attendue, obtenu {waiting:?}");
    };
    let reply = neighbour
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(3),
            frame: request.clone(),
            now: host(NOW),
        })
        .expect("demande");
    let [Action::Send { frame, .. }] = reply.actions.as_slice() else {
        panic!("une réponse attendue, obtenu {reply:?}");
    };
    let output = deliver(&mut receiver, frame.clone());
    assert_eq!(output.ingestions, vec![Ingestion::Inserted(op_id(&second))]);
    assert_eq!(stored(receiver.store()), 1);
}

#[test]
fn a_request_for_a_prefix_and_for_the_name_of_the_same_root_gets_one_reply() {
    let parent = state(0, Vec::new());
    let child = state(1, vec![op_id(&parent)]);
    let mut neighbour = holding(&[parent.clone(), child], 400);
    let request = ParentsRequest::new(
        vec![op_id(&parent).prefix()],
        vec![name_short_id(parent.id())],
    )
    .expect("deux références");
    let frame = encode_parents_request_frame(&request, 200).expect("tient");
    let output = deliver(&mut neighbour, frame);
    let [Action::Send { frame, .. }] = output.actions.as_slice() else {
        panic!("une trame attendue, obtenu {output:?}");
    };
    let Ok(FrameBody::Composite(items)) = decode_frame(frame) else {
        panic!("trame composite attendue");
    };
    let hints = items
        .iter()
        .filter(|item| matches!(item, FrameBody::NameHint(_)))
        .count();
    assert_eq!(items.len(), 2);
    assert_eq!(hints, 1);
}

#[test]
fn a_frame_that_inserts_nothing_does_not_reopen_the_waiting_frames() {
    let store = FlakyStore::new(Rc::new(Cell::new(false)));
    let scan_fails = Rc::clone(&store.fail_scan);
    let mut engine = Engine::with_access(
        store,
        signer([0x09; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let waiting = engine.handle(Event::FrameReceived {
        peer: mx_core::NodeId([0; 32]),
        from: ORIGIN,
        frame: form_3(&state(1, vec![OpId([1; 32])])),
        now: host(NOW),
    });
    assert!(waiting.is_ok());
    scan_fails.set(true);
    let order = obs_at(
        REFERENCE_SEED,
        "/t1/c42/order/track/7f3a",
        REFERENCE_HLC,
        vec![1],
    );
    let output = engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: ORIGIN,
            frame: form_0(&order, REFERENCE_SEED),
            now: host(NOW),
        })
        .expect("aucune relecture du journal");
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::UnsupportedClass(_))]
    ));
}

#[test]
fn an_administration_key_writing_outside_the_reserved_cell_is_refused_not_awaited() {
    let mut engine = node();
    let output = deliver(&mut engine, form_0(&admin_obs(), ADMIN_SEED));
    assert_eq!(
        output,
        Output {
            actions: Vec::new(),
            ingestions: vec![Ingestion::Refused(Refusal::Unauthorized {
                author: signer(ADMIN_SEED).public_key(),
                hlc: mx_core::Hlc::from_raw(REFERENCE_HLC),
            })],
        }
    );
    assert_eq!(engine.next_deadline(), None);
}

fn admin_obs() -> Operation {
    obs_at(ADMIN_SEED, OBS, REFERENCE_HLC, vec![1])
}

fn verifs(engine: &TestEngine) -> u64 {
    engine.metrics().energy().verify_strict
}

fn batch_frame(ops: &[Operation], seed: [u8; 32]) -> Frame {
    let envelope = seal_batch(ops, &signer(seed)).expect("lot d'un auteur");
    encode_envelope_frame(&envelope, 600).expect("tient")
}

fn proof_frame(ops: &[Operation], seed: [u8; 32]) -> Frame {
    let envelope = seal_batch_proof(ops, 0, &signer(seed)).expect("preuve du lot");
    encode_envelope_frame(&envelope, 600).expect("tient")
}

fn stranger_batch() -> [Operation; 2] {
    [
        stranger_obs(),
        obs_at(
            STRANGER_SEED,
            "/t1/c42/obs/track/0002",
            REFERENCE_HLC,
            vec![2],
        ),
    ]
}

#[test]
fn a_canonical_op_of_an_unknown_author_is_verified_only_once_it_is_enrolled() {
    let ops = stranger_batch();
    let cases = [
        ("unité", form_0(&stranger_obs(), STRANGER_SEED), 1),
        ("lot", batch_frame(&ops, STRANGER_SEED), 2),
        ("preuve", proof_frame(&ops, STRANGER_SEED), 1),
    ];
    for (form, frame, admitted) in cases {
        let mut engine = node();
        deliver(&mut engine, frame);
        for offset in 1..=3 {
            deliver(
                &mut engine,
                form_0(&state(offset, Vec::new()), REFERENCE_SEED),
            );
        }
        assert_eq!(verifs(&engine), 3, "forme {form}");

        let enrolment = enrolment_op(&stranger_key(), 1_000);
        let output = deliver(&mut engine, form_0(&enrolment, ADMIN_SEED));

        assert_eq!(verifs(&engine), 5, "forme {form}");
        let inserted = output
            .ingestions
            .iter()
            .filter(|ingestion| matches!(ingestion, Ingestion::Inserted(_)))
            .count();
        assert_eq!(inserted, 1 + admitted, "forme {form}");
    }
}

#[test]
fn a_batch_mixing_a_known_and_an_unknown_author_is_refused_at_once_without_verification() {
    let known = (
        obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC, vec![3]),
        signer(REFERENCE_SEED).public_key(),
    );
    let unknown = (stranger_obs(), stranger_key());
    for (first, other) in [(&known, &unknown), (&unknown, &known)] {
        let envelope = Envelope::Batch {
            ops: vec![first.0.clone(), other.0.clone()],
            root_signature: Signature([0; 64]),
        };
        let mut engine = node();

        let output = deliver(
            &mut engine,
            encode_envelope_frame(&envelope, 600).expect("tient"),
        );

        assert_eq!(
            output.ingestions,
            vec![Ingestion::Refused(Refusal::Unverified(
                OpenError::MixedAuthors {
                    first: first.1,
                    other: other.1,
                }
            ))]
        );
        assert_eq!(verifs(&engine), 0);
    }
}

#[test]
fn a_registry_op_of_an_unknown_key_is_still_verified_and_refused_on_arrival() {
    let mut engine = node();
    let registry_op = enrolment_op_by(STRANGER_SEED, &stranger_key(), 1_000);

    let output = deliver(&mut engine, form_0(&registry_op, STRANGER_SEED));

    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Refused(_)]
    ));
    assert_eq!(verifs(&engine), 1);
}

#[test]
fn a_forged_op_of_an_unknown_author_waits_unverified_and_is_refused_at_enrolment() {
    let mut engine = node();
    let envelope = Envelope::Unit {
        op: stranger_obs(),
        signature: Signature([0; 64]),
    };
    let frame = encode_envelope_frame(&envelope, 400).expect("tient");

    let waiting = deliver(&mut engine, frame);
    assert!(matches!(
        waiting.ingestions.as_slice(),
        [Ingestion::AwaitingReferences { .. }]
    ));
    assert_eq!(verifs(&engine), 0);

    let enrolment = enrolment_op(&stranger_key(), 1_000);
    let output = deliver(&mut engine, form_0(&enrolment, ADMIN_SEED));

    assert_eq!(
        output.ingestions,
        vec![
            Ingestion::Inserted(op_id(&enrolment)),
            Ingestion::Refused(Refusal::Unverified(OpenError::InvalidSignature)),
        ]
    );
    assert_eq!(stored(engine.store()), 1);
}

fn capped_at_one() -> TestEngine {
    engine_with(|config| config.admission.verif_budget = refilled_each_ms(1))
}

#[test]
fn an_op_of_an_unknown_author_waits_for_enrolment_even_with_the_budget_spent() {
    let mut engine = capped_at_one();
    deliver(&mut engine, form_0(&state(1, Vec::new()), REFERENCE_SEED));

    let output = deliver(&mut engine, form_0(&stranger_obs(), STRANGER_SEED));

    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::AwaitingReferences { .. }]
    ));
    assert_eq!(
        engine.next_deadline().map(|at| at.0 > NOW.0 + 1),
        Some(true)
    );
}

#[test]
fn an_enrolled_waiting_op_postponed_by_the_budget_asks_for_a_tick_at_the_next_token() {
    let mut engine = capped_at_one();
    deliver(&mut engine, form_0(&stranger_obs(), STRANGER_SEED));
    let enrolment = enrolment_op(&stranger_key(), 1_000);

    let output = deliver(&mut engine, form_0(&enrolment, ADMIN_SEED));
    assert_eq!(
        output.ingestions,
        vec![Ingestion::Inserted(op_id(&enrolment))]
    );
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 1)));

    let next = tick(&mut engine, NOW.0 + 1);
    assert_eq!(
        next.ingestions,
        vec![Ingestion::Inserted(op_id(&stranger_obs()))]
    );
    assert_eq!(verifs(&engine), 2);
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn a_tick_failing_on_a_blocked_reopening_keeps_the_others_to_reopen() {
    let fail = Rc::new(Cell::new(false));
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.admission.verif_budget = refilled_each_ms(1);
    let mut engine = Engine::with_access(
        FlakyStore::new(Rc::clone(&fail)),
        signer([0x09; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link(&mut engine, ORIGIN);
    let receive = |frame: Frame| Event::FrameReceived {
        peer: mx_core::NodeId([0; 32]),
        from: ORIGIN,
        frame,
        now: host(NOW),
    };
    let tick = |at: u64| Event::Tick {
        now: HostTime::new(UnixMillis(at), Millis(at)),
    };
    for op in stranger_batch() {
        engine
            .handle(receive(form_0(&op, STRANGER_SEED)))
            .expect("réception");
    }
    let enrolment = enrolment_op(&stranger_key(), 1_000);
    engine
        .handle(receive(form_0(&enrolment, ADMIN_SEED)))
        .expect("réception");

    fail.set(true);
    assert!(engine.handle(tick(NOW.0 + 1)).is_err());
    fail.set(false);

    let healthy = engine.handle(tick(NOW.0 + 2)).expect("tic");
    assert!(matches!(
        healthy.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
}

#[test]
fn a_flood_of_unknown_authors_costs_nothing_and_stays_in_the_bounded_buffer() {
    let mut engine = engine_with(|config| {
        config.unverified_wait_capacity = NonZeroUsize::new(4).expect("non nul");
    });
    for offset in 0..50 {
        let op = obs_at(STRANGER_SEED, OBS, REFERENCE_HLC + offset, vec![1]);
        deliver(&mut engine, form_0(&op, STRANGER_SEED));
    }

    assert_eq!(verifs(&engine), 0);
    assert_eq!(engine.evicted(), 46);
}

fn obs_named(entity: &str, offset: u64) -> Operation {
    obs_at(REFERENCE_SEED, entity, REFERENCE_HLC + offset, vec![1])
}

fn raw_envelope(body: &[u8]) -> Frame {
    Frame {
        bytes: [&[0x00][..], body].concat(),
    }
}

/// Forme 4 aux noms raccourcis d'un lot d'auteur de référence.
fn short_batch(ops: &[Operation]) -> Frame {
    let envelope = seal_batch(ops, &signer(REFERENCE_SEED)).expect("lot d'un auteur");
    let batch = compress_batch_short(&envelope).expect("compressible");
    raw_envelope(&batch.encode())
}

fn spend_the_budget(engine: &mut TestEngine) {
    let other = obs_named("/t1/c42/obs/track/other", 9);
    deliver(engine, form_0(&other, REFERENCE_SEED));
}

#[test]
fn a_compressed_frame_still_lacking_a_reference_asks_for_no_tick_at_the_next_token() {
    const UNHEARD: &str = "/t1/c42/obs/track/unheard";
    const TAUGHT: &str = "/t1/c42/obs/track/taught";
    let absent = state(1, Vec::new());
    let child = state(2, vec![op_id(&absent)]);
    let unheard = obs_named(UNHEARD, 1);
    let proof = seal_batch_proof(core::slice::from_ref(&unheard), 0, &signer(REFERENCE_SEED))
        .expect("preuve");
    let stranger = compress(&sealed(&stranger_obs(), STRANGER_SEED)).expect("compressible");
    let child_batch = seal_batch(core::slice::from_ref(&child), &signer(REFERENCE_SEED))
        .expect("lot d'un auteur");
    let cases = [
        ("unité, parent", form_3(&child)),
        ("unité, nom", short_form_3(&unheard)),
        (
            "unité, auteur",
            encode_compressed_frame(&stranger, 400).expect("tient"),
        ),
        (
            "preuve, nom",
            raw_envelope(&compress_proof_short(&proof).expect("compressible").encode()),
        ),
        (
            "lot, nom de la seconde entrée",
            short_batch(&[obs_named(TAUGHT, 2), unheard.clone()]),
        ),
        (
            "lot, parent de la première entrée",
            raw_envelope(&compress_batch(&child_batch).expect("compressible").encode()),
        ),
    ];
    for (case, frame) in cases {
        let mut engine = capped_at_one();
        deliver(&mut engine, form_0(&obs_named(TAUGHT, 1), REFERENCE_SEED));
        tick(&mut engine, NOW.0 + 1);
        let parked = deliver(&mut engine, frame);
        assert!(
            matches!(
                parked.ingestions.as_slice(),
                [Ingestion::AwaitingReferences { .. }]
            ),
            "{case}"
        );

        spend_the_budget(&mut engine);

        assert_eq!(
            // Un jeton serait annoncé à `NOW + 1` ; seule la relance des parents reste.
            engine.next_deadline().map(|at| at.0 > NOW.0 + 1),
            Some(true),
            "{case}"
        );
    }
}

#[test]
fn a_compressed_frame_made_openable_with_the_budget_spent_asks_for_a_tick_at_the_next_token() {
    let root = state(1, Vec::new());
    let child = state(2, vec![op_id(&root)]);
    let mut engine = capped_at_one();
    deliver(&mut engine, form_3(&child));

    deliver(&mut engine, form_0(&root, REFERENCE_SEED));

    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 1)));
    let next = tick(&mut engine, NOW.0 + 1);
    assert_eq!(next.ingestions, vec![Ingestion::Inserted(op_id(&child))]);
}

#[test]
fn a_batch_whose_missing_parent_is_an_earlier_entry_asks_for_a_tick_at_the_next_token() {
    let root = state(1, Vec::new());
    let child = state(2, vec![op_id(&root)]);
    let mut engine = capped_at_one();
    deliver(&mut engine, short_batch(&[root.clone(), child.clone()]));
    spend_the_budget(&mut engine);

    let name: mx_core::EntityName = STATE.parse().expect("nom conforme");
    let hint = NameHint::new(name_short_id(&name), name).expect("cohérent");
    deliver(
        &mut engine,
        encode_name_hint_frame(&hint, 200).expect("tient"),
    );

    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 1)));
    let next = tick(&mut engine, NOW.0 + 1);
    assert_eq!(
        next.ingestions,
        vec![
            Ingestion::Inserted(op_id(&root)),
            Ingestion::Inserted(op_id(&child)),
        ]
    );
}
