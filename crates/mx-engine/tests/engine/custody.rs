use std::cell::RefCell;
use std::rc::Rc;

use mx_core::{
    AuthorFingerprint, CustodyAck, Hlc, Millis, NodeId, OpId, OpMeta, Operation, ParentPrefix,
    Priority, PublicKey, Signature, UnixMillis,
};
use mx_crypto::{
    author_fingerprint, custody_ack_message, open, seal, sign_custody_ack, verify_custody_ack,
    Ed25519Signer,
};
use mx_custody::{GuardFactor, StaticPolicy};
use mx_engine::{
    decode_frame, encode_custody_ack_frame, encode_envelope_frame, encode_frame_body, Action,
    Engine, EngineConfig, Event, FrameBody, FrameError, Ingestion, LinkId, Output, VerifsPerTick,
};
use mx_ports::{CustodyPolicy, Frame, LocalWrite, Signer};
use mx_registry::Registry;
use mx_sched::LinkScheduler;
use mx_store_mem::MemStore;

use crate::support::{
    enrolment_op, name, obs_at, registry_enrolling, revocation_op, sealed, set, signer, state_at,
    ADMIN_SEED, REFERENCE_HLC,
};

#[derive(Debug)]
struct RecordingPolicy {
    calls: Rc<RefCell<Vec<(OpId, NodeId)>>>,
}

impl CustodyPolicy for RecordingPolicy {
    fn take_custody(&mut self, op: &OpMeta, from: &NodeId, _now: Millis) -> bool {
        self.calls.borrow_mut().push((op.id, *from));
        false
    }

    fn on_ack(&mut self, _op: &OpId, _by: &NodeId) {}

    fn is_secured(&self, _op: &OpId) -> bool {
        false
    }

    fn on_custody_ack(&mut self, _op: &OpId, _guardian: &NodeId, _hlc: Hlc) {}

    fn on_guardian_revoked(&mut self, _guardian: &NodeId, _horizon: Hlc) -> Vec<OpId> {
        Vec::new()
    }

    fn due_for_retransmit(&mut self, _now: Millis) -> Vec<OpId> {
        Vec::new()
    }
}

type TestEngine = Engine<MemStore, Ed25519Signer, LinkScheduler, StaticPolicy>;

const AUTHOR_SEED: [u8; 32] = [0x09; 32];
const G1_SEED: [u8; 32] = [0x11; 32];
const G2_SEED: [u8; 32] = [0x12; 32];
const G3_SEED: [u8; 32] = [0x13; 32];
const G4_SEED: [u8; 32] = [0x14; 32];
const STATE: &str = "/t1/c42/state/track/aaaa";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const LINK: LinkId = LinkId(1);

fn key(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn policy(local_seed: [u8; 32], guardian_seeds: &[[u8; 32]], k: u32) -> StaticPolicy {
    StaticPolicy::with_factor(
        key(local_seed),
        guardian_seeds.iter().map(|seed| key(*seed)),
        GuardFactor::new(k),
    )
    .expect("politique de garde valide")
}

fn registry_enrolling_seeds(seeds: &[[u8; 32]]) -> Registry {
    let keys: Vec<PublicKey> = seeds.iter().map(|seed| key(*seed)).collect();
    registry_enrolling(&keys)
}

fn registry_with_revoked(enrolled: &[[u8; 32]], revoked_seed: [u8; 32], horizon: u64) -> Registry {
    let mut registry = registry_enrolling_seeds(enrolled);
    let op = revocation_op(&key(revoked_seed), horizon, 2_000, Vec::new());
    let verified = open(seal(&op, &signer(ADMIN_SEED)).expect("scellée")).expect("ouverte");
    registry.admit(&verified).expect("révocation valide");
    registry
}

fn make_engine(local_seed: [u8; 32], policy: StaticPolicy, registry: Registry) -> TestEngine {
    make_engine_with_config(local_seed, policy, registry, EngineConfig::default())
}

fn make_engine_with_config(
    local_seed: [u8; 32],
    policy: StaticPolicy,
    registry: Registry,
    config: EngineConfig,
) -> TestEngine {
    Engine::new(
        MemStore::new(),
        signer(local_seed),
        registry,
        config,
        policy,
    )
}

fn write_state(engine: &mut TestEngine, entity: &str, value: u8) -> OpId {
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority: Priority::Routine,
                payload: set(&[value]),
            },
            now: NOW,
        })
        .expect("écriture locale");
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("insertion attendue, obtenu {other:?}"),
    }
}

fn ack(seed: [u8; 32], prefixes: Vec<ParentPrefix>) -> CustodyAck {
    sign_custody_ack(Hlc::from_raw(REFERENCE_HLC), prefixes, &signer(seed)).expect("accusé")
}

fn wrong_context(seed: [u8; 32], prefixes: Vec<ParentPrefix>) -> CustodyAck {
    let mut prefixes = prefixes;
    prefixes.sort_unstable();
    prefixes.dedup();
    let hlc = Hlc::from_raw(REFERENCE_HLC);
    let fp = author_fingerprint(&key(seed));
    let message = custody_ack_message(fp, hlc, &prefixes);
    let data = &message[b"mx/v1/sig-custody".len()..];
    let signature = signer(seed).sign(&[b"mx/v1/sig-op".as_slice(), data].concat());
    CustodyAck::new(fp, hlc, prefixes, signature).expect("accusé")
}

fn ack_frame(ack: &CustodyAck) -> Frame {
    encode_custody_ack_frame(ack, 400).expect("tient")
}

fn feed_ack(engine: &mut TestEngine, ack: &CustodyAck) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: LINK,
            frame: ack_frame(ack),
            now: NOW,
        })
        .expect("réception d'accusé")
}

fn secured(output: &Output) -> Vec<OpId> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Secured(id) => Some(*id),
            _ => None,
        })
        .collect()
}

fn receive_op(
    engine: &mut TestEngine,
    op: &Operation,
    author_seed: [u8; 32],
    now: UnixMillis,
) -> Output {
    let frame = encode_envelope_frame(&sealed(op, author_seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: LINK,
            frame,
            now,
        })
        .expect("réception d'opération")
}

fn tick(engine: &mut TestEngine) -> Output {
    engine.handle(Event::Tick { now: NOW }).expect("Tick")
}

fn sent_acks(output: &Output) -> Vec<CustodyAck> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => match decode_frame(frame) {
                Ok(FrameBody::CustodyAck(ack)) => Some(ack),
                other => panic!("accusé de garde attendu, obtenu {other:?}"),
            },
            _ => None,
        })
        .collect()
}

fn guardian_engine(seed: [u8; 32], policy: StaticPolicy) -> TestEngine {
    let mut engine = make_engine(
        seed,
        policy,
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED, G3_SEED]),
    );
    engine.handle(Event::LinkUp { link: LINK }).expect("LinkUp");
    engine
}

#[test]
fn an_ack_with_invalid_signature_another_context_or_from_unauthorized_guardian_does_not_count() {
    let mut engine = make_engine(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[G1_SEED, G2_SEED, G3_SEED], 2),
        registry_with_revoked(&[AUTHOR_SEED, G1_SEED, G2_SEED, G3_SEED], G3_SEED, 1_000),
    );
    let id = write_state(&mut engine, STATE, 1);
    let prefixes = vec![id.prefix()];

    let first = feed_ack(&mut engine, &ack(G1_SEED, prefixes.clone()));
    assert!(secured(&first).is_empty());
    assert!(!engine.is_secured(&id));

    let valid_g2 = ack(G2_SEED, prefixes.clone());
    let mut bad_signature = *valid_g2.signature();
    bad_signature.0[0] ^= 0x01;
    let invalid = CustodyAck::new(
        valid_g2.guardian(),
        valid_g2.hlc(),
        valid_g2.prefixes().to_vec(),
        bad_signature,
    )
    .expect("accusé");
    let output = feed_ack(&mut engine, &invalid);
    assert!(secured(&output).is_empty());
    assert!(!engine.is_secured(&id));

    let output = feed_ack(&mut engine, &wrong_context(G2_SEED, prefixes.clone()));
    assert!(secured(&output).is_empty());
    assert!(!engine.is_secured(&id));

    let output = feed_ack(&mut engine, &ack(G3_SEED, prefixes.clone()));
    assert!(secured(&output).is_empty(), "gardien révoqué");
    assert!(!engine.is_secured(&id));

    let output = feed_ack(&mut engine, &ack(G4_SEED, prefixes.clone()));
    assert!(secured(&output).is_empty(), "gardien inconnu");
    assert!(!engine.is_secured(&id));

    let output = feed_ack(&mut engine, &valid_g2);
    assert_eq!(secured(&output), vec![id]);
    assert!(engine.is_secured(&id));
}

#[test]
fn the_authors_own_ack_does_not_count_toward_k() {
    let mut engine = make_engine(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[AUTHOR_SEED, G1_SEED, G2_SEED], 2),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
    );
    let id = write_state(&mut engine, STATE, 1);
    let prefixes = vec![id.prefix()];

    let output = feed_ack(&mut engine, &ack(AUTHOR_SEED, prefixes.clone()));
    assert!(secured(&output).is_empty(), "accusé de l'auteur ignoré");
    assert!(!engine.is_secured(&id));

    let output = feed_ack(&mut engine, &ack(G1_SEED, prefixes.clone()));
    assert!(secured(&output).is_empty());
    assert!(!engine.is_secured(&id));

    let output = feed_ack(&mut engine, &ack(G2_SEED, prefixes));
    assert_eq!(secured(&output), vec![id]);
    assert!(engine.is_secured(&id));
}

#[test]
fn action_secured_arrives_once_at_the_kth_distinct_ack_and_is_secured_reflects_it() {
    let mut engine = make_engine(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[G1_SEED, G2_SEED, G3_SEED], 2),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED, G3_SEED]),
    );
    let id = write_state(&mut engine, STATE, 1);
    let prefixes = vec![id.prefix()];
    assert!(!engine.is_secured(&id));

    let mut all = Vec::new();
    all.extend(feed_ack(&mut engine, &ack(G1_SEED, prefixes.clone())).actions);
    assert!(!engine.is_secured(&id), "1 gardien sur 2 ne suffit pas");
    all.extend(feed_ack(&mut engine, &ack(G1_SEED, prefixes.clone())).actions);
    assert!(!engine.is_secured(&id), "un doublon ne compte pas");
    let kth = feed_ack(&mut engine, &ack(G2_SEED, prefixes.clone()));
    assert_eq!(secured(&kth), vec![id]);
    assert!(engine.is_secured(&id));
    all.extend(kth.actions);
    all.extend(feed_ack(&mut engine, &ack(G2_SEED, prefixes.clone())).actions);
    all.extend(feed_ack(&mut engine, &ack(G1_SEED, prefixes.clone())).actions);
    all.extend(feed_ack(&mut engine, &ack(G3_SEED, prefixes)).actions);
    let secured_total = all
        .iter()
        .filter(|action| matches!(action, Action::Secured(op) if *op == id))
        .count();
    assert_eq!(secured_total, 1, "Secured une seule fois");
    assert!(engine.is_secured(&id));
}

#[test]
fn an_ack_grouping_several_prefixes_secures_each_listed_operation() {
    let mut engine = make_engine(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
    );
    let first = write_state(&mut engine, "/t1/c42/state/track/aaaa", 1);
    let second = write_state(&mut engine, "/t1/c42/state/track/bbbb", 2);
    let prefixes = vec![first.prefix(), second.prefix()];
    let output = feed_ack(&mut engine, &ack(G1_SEED, prefixes.clone()));
    assert!(secured(&output).is_empty());
    let output = feed_ack(&mut engine, &ack(G2_SEED, prefixes));
    let ids: std::collections::BTreeSet<OpId> = secured(&output).into_iter().collect();
    assert_eq!(ids, [first, second].into_iter().collect());
    assert!(engine.is_secured(&first));
    assert!(engine.is_secured(&second));
}

#[test]
fn an_explicit_factor_one_secures_on_the_first_ack_and_zero_emits_nothing() {
    let mut engine = make_engine(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[G1_SEED], 1),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED]),
    );
    let id = write_state(&mut engine, STATE, 1);
    let output = feed_ack(&mut engine, &ack(G1_SEED, vec![id.prefix()]));
    assert_eq!(secured(&output), vec![id]);
    assert!(engine.is_secured(&id));

    let mut zero = make_engine(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[], 0),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED]),
    );
    let id = write_state(&mut zero, STATE, 1);
    let output = feed_ack(&mut zero, &ack(G1_SEED, vec![id.prefix()]));
    assert!(secured(&output).is_empty());
    assert!(!zero.is_secured(&id));
}

#[test]
fn a_declared_guardian_acks_a_received_state_and_registry_op_but_not_an_obs() {
    let mut guardian = guardian_engine(G1_SEED, policy(G1_SEED, &[G1_SEED, G2_SEED, G3_SEED], 2));
    let state = state_at(AUTHOR_SEED, STATE, REFERENCE_HLC, Vec::new(), vec![1; 8]);
    let received = receive_op(&mut guardian, &state, AUTHOR_SEED, NOW);
    assert!(matches!(
        received.ingestions.first(),
        Some(Ingestion::Inserted(_))
    ));
    assert!(sent_acks(&received).is_empty());
    let output = tick(&mut guardian);
    let acks = sent_acks(&output);
    let [ack] = acks.as_slice() else {
        panic!("un accusé attendu, obtenu {}", acks.len());
    };
    assert_eq!(ack.guardian(), author_fingerprint(&key(G1_SEED)));
    assert_eq!(ack.prefixes(), &[mx_crypto::op_id(&state).prefix()]);
    assert!(ack.hlc() > Hlc::from_raw(REFERENCE_HLC));
    assert_eq!(verify_custody_ack(&key(G1_SEED), ack), Ok(()));

    let obs = obs_at(
        AUTHOR_SEED,
        "/t1/c42/obs/track/aaaa",
        REFERENCE_HLC,
        vec![0x22; 32],
    );
    receive_op(&mut guardian, &obs, AUTHOR_SEED, NOW);
    assert!(
        sent_acks(&tick(&mut guardian)).is_empty(),
        "aucun accusé pour une obs"
    );

    let target = key(G4_SEED);
    let registry_op = enrolment_op(&target, 1_000);
    let registered = receive_op(&mut guardian, &registry_op, ADMIN_SEED, NOW);
    assert!(matches!(
        registered.ingestions.first(),
        Some(Ingestion::Inserted(_))
    ));
    let acks = sent_acks(&tick(&mut guardian));
    let [ack] = acks.as_slice() else {
        panic!("un accusé attendu pour l'opération _mx");
    };
    assert_eq!(ack.prefixes(), &[mx_crypto::op_id(&registry_op).prefix()]);
    assert_eq!(verify_custody_ack(&key(G1_SEED), ack), Ok(()));
}

#[test]
fn a_non_guardian_emits_no_custody_ack() {
    let mut plain = guardian_engine(G3_SEED, policy(G3_SEED, &[G1_SEED, G2_SEED], 2));
    let state = state_at(AUTHOR_SEED, STATE, REFERENCE_HLC, Vec::new(), vec![1; 8]);
    receive_op(&mut plain, &state, AUTHOR_SEED, NOW);
    assert!(sent_acks(&tick(&mut plain)).is_empty());
}

#[test]
fn a_guardian_batches_up_to_five_prefixes_in_one_ack() {
    let mut guardian = guardian_engine(G1_SEED, policy(G1_SEED, &[G1_SEED, G2_SEED, G3_SEED], 2));
    let mut prefixes = Vec::new();
    let mut acks = Vec::new();
    let mut frames = Vec::new();
    for index in 0..6_u8 {
        let entity = format!("/t1/c42/state/track/00{index}0");
        let op = state_at(
            AUTHOR_SEED,
            &entity,
            REFERENCE_HLC + u64::from(index),
            Vec::new(),
            vec![index; 4],
        );
        prefixes.push(mx_crypto::op_id(&op).prefix());
        let output = receive_op(&mut guardian, &op, AUTHOR_SEED, NOW);
        acks.extend(sent_acks(&output));
        for action in &output.actions {
            if let Action::Send { frame, .. } = action {
                frames.push(frame.clone());
            }
        }
    }
    let output = tick(&mut guardian);
    acks.extend(sent_acks(&output));
    for action in &output.actions {
        if let Action::Send { frame, .. } = action {
            frames.push(frame.clone());
        }
    }
    let [grouped, alone] = acks.as_slice() else {
        panic!("deux accusés attendus, obtenu {}", acks.len());
    };
    let mut first_batch = prefixes[..5].to_vec();
    first_batch.sort_unstable();
    assert_eq!(grouped.prefixes(), first_batch.as_slice());
    assert_eq!(alone.prefixes(), &[prefixes[5]]);
    assert_eq!(frames.len(), 2);
    assert!(frames.iter().all(|frame| frame.bytes.len() <= 200));
}

#[test]
fn a_custody_ack_frame_round_trips_and_five_prefixes_fit_the_tier_one_frame() {
    let prefixes: Vec<ParentPrefix> = (1..=5_u8).map(|byte| ParentPrefix([byte; 16])).collect();
    let ack = CustodyAck::new(
        AuthorFingerprint([0xaa; 4]),
        Hlc::from_raw(REFERENCE_HLC),
        prefixes,
        Signature([0x55; 64]),
    )
    .expect("accusé");
    let frame = encode_custody_ack_frame(&ack, 200).expect("tient au palier 1");
    assert_eq!(frame.bytes.first(), Some(&0x03));
    assert_eq!(frame.bytes.len(), 168);
    assert_eq!(decode_frame(&frame), Ok(FrameBody::CustodyAck(ack.clone())));
    assert_eq!(
        encode_frame_body(&FrameBody::CustodyAck(ack.clone()), 200).expect("tient"),
        frame
    );
    let body_len = u16::try_from(frame.bytes.len() - 1).expect("longueur courte");
    let mut composite = vec![0x02, 0x03];
    composite.extend_from_slice(&body_len.to_be_bytes());
    composite.extend_from_slice(&frame.bytes[1..]);
    assert_eq!(
        decode_frame(&Frame { bytes: composite }),
        Ok(FrameBody::Composite(vec![FrameBody::CustodyAck(
            ack.clone()
        )]))
    );
    assert!(matches!(
        encode_custody_ack_frame(&ack, 100),
        Err(FrameError::TooLarge { .. })
    ));
    assert!(matches!(
        decode_frame(&Frame { bytes: vec![0x03] }),
        Err(FrameError::CustodyAck(_))
    ));
}

#[test]
fn ack_verification_counts_against_the_tick_budget_and_defers_the_rest() {
    let mut config = EngineConfig::default();
    let mut admission = config.admission;
    admission.max_verifs_per_tick = VerifsPerTick::new(1);
    config.admission = admission;
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
        config,
    );
    let id = write_state(&mut engine, STATE, 1);
    let prefixes = vec![id.prefix()];
    let output = feed_ack(&mut engine, &ack(G1_SEED, prefixes.clone()));
    assert!(secured(&output).is_empty());
    let deferred = feed_ack(&mut engine, &ack(G2_SEED, prefixes));
    assert!(secured(&deferred).is_empty());
    assert!(matches!(
        deferred.ingestions.first(),
        Some(Ingestion::Deferred)
    ));
    assert!(!engine.is_secured(&id));
    let output = tick(&mut engine);
    assert_eq!(secured(&output), vec![id]);
    assert!(engine.is_secured(&id));
}

#[test]
fn an_author_receiving_its_own_operation_back_emits_no_ack() {
    let mut engine = guardian_engine(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[AUTHOR_SEED, G1_SEED, G2_SEED], 2),
    );
    let op = state_at(AUTHOR_SEED, STATE, REFERENCE_HLC, Vec::new(), vec![1; 8]);
    let received = receive_op(&mut engine, &op, AUTHOR_SEED, NOW);
    assert!(matches!(
        received.ingestions.first(),
        Some(Ingestion::Inserted(_))
    ));
    assert!(sent_acks(&tick(&mut engine)).is_empty());
}

#[test]
fn take_custody_receives_the_real_neighbor_and_the_local_node_for_a_local_write() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let policy = RecordingPolicy {
        calls: Rc::clone(&calls),
    };
    let mut engine = Engine::new(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED]),
        EngineConfig::default(),
        policy,
    );
    let local = key(AUTHOR_SEED);
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE),
                priority: Priority::Routine,
                payload: set(&[1]),
            },
            now: NOW,
        })
        .expect("écriture locale");
    let Some(Ingestion::Inserted(id)) = output.ingestions.first() else {
        panic!("insertion attendue");
    };
    assert_eq!(calls.borrow().as_slice(), &[(*id, NodeId(local.0))]);
    calls.borrow_mut().clear();

    let peer = key(G1_SEED);
    let received = state_at(
        G1_SEED,
        "/t1/c42/state/track/bbbb",
        REFERENCE_HLC,
        Vec::new(),
        vec![2; 8],
    );
    let frame = encode_envelope_frame(&sealed(&received, G1_SEED), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(peer.0),
            frame,
            now: NOW,
        })
        .expect("réception");
    assert_eq!(
        calls.borrow().as_slice(),
        &[(mx_crypto::op_id(&received), NodeId(peer.0))]
    );
}
