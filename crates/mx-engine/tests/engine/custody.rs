use mx_ports::AllowAll;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use mx_core::{
    AuthorFingerprint, CustodyAck, Hlc, Millis, NodeId, OpId, OpMeta, Operation, ParentPrefix,
    Priority, PublicKey, Signature, UnixMillis,
};
use mx_crypto::{
    author_fingerprint, compress, compress_short, custody_ack_message, open, seal,
    sign_custody_ack, verify_custody_ack, Ed25519Signer,
};
use mx_custody::{GuardFactor, RetransmitConfig, RetransmitSeed, StaticPolicy};
use mx_engine::{
    decode_frame, encode_custody_ack_frame, encode_envelope_frame, encode_frame_body,
    encode_registry_fingerprint_frame, Action, Engine, EngineConfig, Event, FrameBody, FrameBudget,
    FrameError, Ingestion, LinkId, Output, ReleasedBytes, RetransmitBudget,
};
use mx_ports::{CustodyPolicy, Frame, LocalWrite, Signer, Store};
use mx_registry::{Registry, RegistryFingerprint};
use mx_sched::LinkScheduler;
use mx_store_mem::MemStore;
use proptest::strategy::Strategy;

use crate::skewed_host::SkewedHost;
use crate::support::{
    enrolment_op, host, name, obs_at, open_link, open_link_at, read_sent_all, refilled_each_ms,
    registry_enrolling, registry_enrolling_with_expiry, revocation_op, sealed, set, signer,
    state_at, Observer, ADMIN_SEED, REFERENCE_HLC,
};

#[derive(Debug)]
struct RecordingPolicy {
    calls: Rc<RefCell<Vec<(OpId, NodeId)>>>,
    link_ups: Rc<RefCell<Vec<(NodeId, Millis)>>>,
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

    fn pending_guardians(&self, _op: &OpId) -> Vec<NodeId> {
        Vec::new()
    }

    fn on_link_up(&mut self, neighbor: &NodeId, now: Millis) {
        self.link_ups.borrow_mut().push((*neighbor, now));
    }
}

#[derive(Debug)]
struct ScriptedRetransmit {
    due: Rc<RefCell<Vec<OpId>>>,
    pending: Vec<NodeId>,
}

impl CustodyPolicy for ScriptedRetransmit {
    fn take_custody(&mut self, _op: &OpMeta, _from: &NodeId, _now: Millis) -> bool {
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
        core::mem::take(&mut *self.due.borrow_mut())
    }

    fn pending_guardians(&self, _op: &OpId) -> Vec<NodeId> {
        self.pending.clone()
    }

    fn on_link_up(&mut self, _neighbor: &NodeId, _now: Millis) {}
}

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll, LinkScheduler, StaticPolicy>;

const AUTHOR_SEED: [u8; 32] = [0x09; 32];
const G1_SEED: [u8; 32] = [0x11; 32];
const G2_SEED: [u8; 32] = [0x12; 32];
const G3_SEED: [u8; 32] = [0x13; 32];
const G4_SEED: [u8; 32] = [0x14; 32];
const STATE: &str = "/t1/c42/state/track/aaaa";
const OTHER_STATE: &str = "/t1/c42/state/track/bbbb";
const THIRD_STATE: &str = "/t1/c42/state/track/cccc";
const OBS_ENTITY: &str = "/t1/c42/obs/track/aaaa";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const LINK: LinkId = LinkId(1);
const LINK2: LinkId = LinkId(2);
const LINK3: LinkId = LinkId(3);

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

fn policy_with_retransmit(
    local_seed: [u8; 32],
    guardian_seeds: &[[u8; 32]],
    k: u32,
    after: u64,
    max_backoff: u64,
    seed: u64,
) -> StaticPolicy {
    StaticPolicy::with_retransmit(
        key(local_seed),
        guardian_seeds.iter().map(|seed| key(*seed)),
        GuardFactor::new(k),
        RetransmitConfig::new(Millis(after), Millis(max_backoff), RetransmitSeed(seed)),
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
    Engine::with_access(
        MemStore::new(),
        signer(local_seed),
        registry,
        config,
        policy,
        AllowAll,
    )
}

fn write_state(engine: &mut TestEngine, entity: &str, value: u8) -> OpId {
    write_state_with_priority(engine, entity, value, Priority::Routine)
}

fn write_state_with_priority(
    engine: &mut TestEngine,
    entity: &str,
    value: u8,
    priority: Priority,
) -> OpId {
    write_state_bytes(engine, entity, vec![value], priority)
}

fn write_state_bytes(
    engine: &mut TestEngine,
    entity: &str,
    payload: Vec<u8>,
    priority: Priority,
) -> OpId {
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority,
                payload: set(&payload),
            },
            now: host(NOW),
        })
        .expect("écriture locale");
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("insertion attendue, obtenu {other:?}"),
    }
}

fn ack(seed: [u8; 32], prefixes: Vec<ParentPrefix>) -> CustodyAck {
    ack_at(seed, REFERENCE_HLC, prefixes)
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
    feed_ack_from(engine, LINK, [0; 32], ack)
}

fn feed_ack_from(
    engine: &mut TestEngine,
    link: LinkId,
    peer_seed: [u8; 32],
    ack: &CustodyAck,
) -> Output {
    let peer = if peer_seed == [0; 32] {
        NodeId([0; 32])
    } else {
        NodeId(key(peer_seed).0)
    };
    engine
        .handle(Event::FrameReceived {
            peer,
            from: link,
            frame: ack_frame(ack),
            now: host(NOW),
        })
        .expect("réception d'accusé")
}

fn register_peer(engine: &mut TestEngine, link: LinkId, peer_seed: [u8; 32]) {
    register_peer_at(engine, link, peer_seed, NOW);
}

fn register_peer_at(engine: &mut TestEngine, link: LinkId, peer_seed: [u8; 32], at: UnixMillis) {
    let unknown = ack(peer_seed, vec![ParentPrefix([0xee; 16])]);
    let _ = engine
        .handle(Event::FrameReceived {
            peer: NodeId(key(peer_seed).0),
            from: link,
            frame: ack_frame(&unknown),
            now: host(at),
        })
        .expect("enregistrement du voisin");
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
            now: host(now),
        })
        .expect("réception d'opération")
}

fn tick(engine: &mut TestEngine) -> Output {
    engine.handle(Event::Tick { now: host(NOW) }).expect("Tick")
}

fn tick_at(engine: &mut TestEngine, at: UnixMillis) -> Output {
    engine.handle(Event::Tick { now: host(at) }).expect("Tick")
}

/// Attente d'accusé que posent les tests du regroupement.
const ACK_DELAY: Millis = Millis(1_000);
/// Instant où un accusé mis en attente à `NOW` est dû avec cette attente.
const ACK_DUE: UnixMillis = UnixMillis(NOW.0 + ACK_DELAY.0);

fn grouping_config() -> EngineConfig {
    let mut config = EngineConfig::default();
    config.custody_ack_delay = ACK_DELAY;
    config
}

fn sent_acks(output: &Output) -> Vec<CustodyAck> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame),
            _ => None,
        })
        .flat_map(|frame| match decode_frame(frame) {
            Ok(FrameBody::Composite(items)) => items,
            Ok(body) => vec![body],
            other => panic!("trame valide attendue, obtenu {other:?}"),
        })
        .filter_map(|body| match body {
            FrameBody::CustodyAck(ack) => Some(ack),
            FrameBody::Sync(_) | FrameBody::RegistryFingerprint(_) => None,
            other => panic!("accusé de garde attendu, obtenu {other:?}"),
        })
        .collect()
}

fn guardian_engine(seed: [u8; 32], policy: StaticPolicy) -> TestEngine {
    let mut engine = make_engine_with_config(
        seed,
        policy,
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED, G3_SEED]),
        grouping_config(),
    );
    open_link(&mut engine, LINK);
    engine
}

fn sends_by_link(output: &Output) -> Vec<(LinkId, Frame)> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { to, frame } => Some((*to, frame.clone())),
            _ => None,
        })
        .filter(|(_, frame)| {
            !matches!(
                decode_frame(frame),
                Ok(FrameBody::Sync(_) | FrameBody::RegistryFingerprint(_))
            )
        })
        .collect()
}

fn frame_operations(
    engine: &TestEngine,
    frame: &Frame,
    entities: &[&str],
) -> Vec<(OpId, Priority)> {
    let observer = Observer {
        keys: vec![
            key(AUTHOR_SEED),
            key(G1_SEED),
            key(G2_SEED),
            key(G3_SEED),
            key(G4_SEED),
            key(ADMIN_SEED),
        ],
        names: entities.iter().map(|entity| name(entity)).collect(),
        store: engine.store(),
    };
    read_sent_all(frame, &observer)
        .into_iter()
        .map(|sent| (mx_crypto::op_id(sent.op()), sent.op().priority()))
        .collect()
}

fn sent_operations(
    engine: &TestEngine,
    output: &Output,
    entities: &[&str],
) -> Vec<(LinkId, OpId, Priority)> {
    sends_by_link(output)
        .into_iter()
        .flat_map(|(link, frame)| {
            frame_operations(engine, &frame, entities)
                .into_iter()
                .map(move |(id, priority)| (link, id, priority))
        })
        .collect()
}

fn retransmit_body_len(engine: &TestEngine, id: &OpId) -> usize {
    let verified = engine
        .store()
        .get(id)
        .expect("lecture")
        .expect("opération stockée");
    let envelope = verified.to_envelope();
    let full = compress(&envelope).expect("compressible").encode().len();
    if full < mx_engine::DEFAULT_FRAME_BUDGET.0 {
        return full;
    }
    compress_short(&envelope)
        .expect("compressible")
        .encode()
        .len()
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
fn a_custody_ack_beyond_the_guardian_expiry_does_not_count() {
    let mut engine = make_engine(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[G1_SEED], 1),
        registry_enrolling_with_expiry(&[key(AUTHOR_SEED), key(G1_SEED)], REFERENCE_HLC),
    );
    let id = write_state(&mut engine, STATE, 1);
    let prefixes = vec![id.prefix()];

    let beyond = feed_ack(
        &mut engine,
        &ack_at(G1_SEED, REFERENCE_HLC + 1, prefixes.clone()),
    );
    assert!(
        secured(&beyond).is_empty(),
        "accusé au-delà de l'expiration"
    );
    assert!(!engine.is_secured(&id));

    let at_expiry = feed_ack(&mut engine, &ack_at(G1_SEED, REFERENCE_HLC, prefixes));
    assert_eq!(secured(&at_expiry), vec![id]);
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
    let ids: BTreeSet<OpId> = secured(&output).into_iter().collect();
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
    let output = tick_at(&mut guardian, ACK_DUE);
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
    receive_op(&mut guardian, &obs, AUTHOR_SEED, ACK_DUE);
    let later = UnixMillis(ACK_DUE.0 + 1_000);
    assert!(
        sent_acks(&tick_at(&mut guardian, later)).is_empty(),
        "aucun accusé pour une obs"
    );

    let target = key(G4_SEED);
    let registry_op = enrolment_op(&target, 1_000);
    let registered = receive_op(&mut guardian, &registry_op, ADMIN_SEED, later);
    assert!(matches!(
        registered.ingestions.first(),
        Some(Ingestion::Inserted(_))
    ));
    // Une opération `_mx` est `Flash` : son accusé part avec la réception.
    let acks = sent_acks(&registered);
    let [ack] = acks.as_slice() else {
        panic!("un accusé attendu pour l'opération _mx");
    };
    assert_eq!(ack.prefixes(), &[mx_crypto::op_id(&registry_op).prefix()]);
    assert_eq!(verify_custody_ack(&key(G1_SEED), ack), Ok(()));
}

#[test]
fn an_ack_is_never_dated_before_the_guardian_time_of_reception_even_after_a_restart() {
    let state = state_at(AUTHOR_SEED, STATE, REFERENCE_HLC, Vec::new(), vec![1; 8]);
    for restarts in 0..2_u64 {
        let received_at = UnixMillis(NOW.0 + 3_600_000 * restarts);
        let mut guardian =
            guardian_engine(G1_SEED, policy(G1_SEED, &[G1_SEED, G2_SEED, G3_SEED], 2));
        receive_op(&mut guardian, &state, AUTHOR_SEED, received_at);
        let acks = sent_acks(&tick_at(&mut guardian, UnixMillis(received_at.0 + 60_000)));
        assert!(!acks.is_empty(), "redémarrage {restarts}");
        for ack in acks {
            assert!(
                ack.hlc().to_raw() >> 16 >= received_at.0,
                "redémarrage {restarts}"
            );
        }
    }
}

#[test]
fn a_non_guardian_emits_no_custody_ack() {
    let mut plain = guardian_engine(G3_SEED, policy(G3_SEED, &[G1_SEED, G2_SEED], 2));
    let state = state_at(AUTHOR_SEED, STATE, REFERENCE_HLC, Vec::new(), vec![1; 8]);
    receive_op(&mut plain, &state, AUTHOR_SEED, NOW);
    assert!(sent_acks(&tick_at(&mut plain, ACK_DUE)).is_empty());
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
    assert_eq!(
        acks.len(),
        1,
        "le lot plein part sans attendre son échéance"
    );
    let output = tick_at(&mut guardian, ACK_DUE);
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
    admission.verif_budget = refilled_each_ms(1);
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
    let output = tick_at(&mut engine, UnixMillis(NOW.0 + 1));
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
    assert!(sent_acks(&tick_at(&mut engine, ACK_DUE)).is_empty());
}

#[test]
fn take_custody_receives_the_real_neighbor_and_the_local_node_for_a_local_write() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let policy = RecordingPolicy {
        calls: Rc::clone(&calls),
        link_ups: Rc::new(RefCell::new(Vec::new())),
    };
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED]),
        EngineConfig::default(),
        policy,
        AllowAll,
    );
    let local = key(AUTHOR_SEED);
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE),
                priority: Priority::Routine,
                payload: set(&[1]),
            },
            now: host(NOW),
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
            now: host(NOW),
        })
        .expect("réception");
    assert_eq!(
        calls.borrow().as_slice(),
        &[(mx_crypto::op_id(&received), NodeId(peer.0))]
    );
}

#[test]
fn retransmission_keeps_the_operations_own_priority() {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 1_000, 4_000, 7),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
        config,
    );
    open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), UnixMillis(0));
    open_link_at(&mut engine, LINK2, NodeId(key(G2_SEED).0), UnixMillis(0));
    register_peer(&mut engine, LINK, G1_SEED);
    register_peer(&mut engine, LINK2, G2_SEED);
    let routine = write_state_with_priority(&mut engine, STATE, 1, Priority::Routine);
    let flash_out = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(OTHER_STATE),
                priority: Priority::Flash,
                payload: set(&[2]),
            },
            now: host(NOW),
        })
        .expect("écriture Flash");
    let flash = match flash_out.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("Inserted attendu, obtenu {other:?}"),
    };
    assert!(
        !sends_by_link(&flash_out).is_empty(),
        "émission initiale attendue"
    );

    let at = UnixMillis(NOW.0 + 2_000);
    let output = tick_at(&mut engine, at);
    let sends = sends_by_link(&output);
    assert!(!sends.is_empty(), "réémission attendue");
    let mut seen = BTreeSet::new();
    for (_, frame) in &sends {
        let ops = frame_operations(&engine, frame, &[STATE, OTHER_STATE]);
        let priorities: Vec<Priority> = ops.iter().map(|(_, priority)| *priority).collect();
        assert_eq!(
            priorities,
            vec![Priority::Flash, Priority::Routine],
            "Flash avant Routine"
        );
        assert_eq!(ops[0].0, flash);
        assert_eq!(ops[1].0, routine);
        seen.extend(ops.into_iter().map(|(id, _)| id));
    }
    assert_eq!(seen, [routine, flash].into_iter().collect());
}

#[test]
fn retransmission_is_suspended_without_an_open_link_and_resumes_an_overdue_one_on_link_up() {
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED], 1, 1_000, 4_000, 7),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED]),
        EngineConfig::default(),
    );
    open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), UnixMillis(0));
    register_peer(&mut engine, LINK, G1_SEED);
    let id = write_state(&mut engine, STATE, 1);
    let initial = tick_at(&mut engine, NOW);
    assert!(!sends_by_link(&initial).is_empty());

    engine
        .handle(Event::LinkDown { link: LINK })
        .expect("LinkDown");
    let down = UnixMillis(NOW.0 + 5_000);
    let suspended = tick_at(&mut engine, down);
    assert!(
        sends_by_link(&suspended).is_empty(),
        "sans lien ouvert vers le gardien, rien n'est réémis"
    );

    let reopen = UnixMillis(down.0 + 5_000);
    open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), reopen);
    let just_up = tick_at(&mut engine, reopen);
    assert_eq!(
        sent_operations(&engine, &just_up, &[STATE]),
        vec![(LINK, id, Priority::Routine)],
        "l'échéance passée n'est pas repoussée par le lien"
    );
    let before_due = tick_at(&mut engine, UnixMillis(reopen.0 + 999));
    assert!(sends_by_link(&before_due).is_empty());
    let due = tick_at(&mut engine, UnixMillis(reopen.0 + 3_000));
    let sent = sent_operations(&engine, &due, &[STATE]);
    assert_eq!(
        sent,
        vec![(LINK, id, Priority::Routine)],
        "l'attente est repartie du minimum"
    );
}

#[test]
fn retransmission_only_targets_open_links_toward_pending_guardians() {
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 1_000, 4_000, 7),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED, G3_SEED]),
        EngineConfig::default(),
    );
    open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), UnixMillis(0));
    open_link_at(&mut engine, LINK2, NodeId(key(G3_SEED).0), UnixMillis(0));
    register_peer(&mut engine, LINK, G1_SEED);
    register_peer(&mut engine, LINK2, G3_SEED);
    let id = write_state(&mut engine, STATE, 1);
    let _ = tick_at(&mut engine, NOW);
    let _ = feed_ack_from(&mut engine, LINK, G1_SEED, &ack(G1_SEED, vec![id.prefix()]));

    let at = UnixMillis(NOW.0 + 2_000);
    let blocked = tick_at(&mut engine, at);
    assert!(
        sends_by_link(&blocked).is_empty(),
        "G1 a accusé et aucun lien n'ouvre vers G2"
    );

    register_peer_at(&mut engine, LINK3, G2_SEED, at);
    open_link_at(&mut engine, LINK3, NodeId(key(G2_SEED).0), at);
    let _ = tick_at(&mut engine, at);
    let before = tick_at(&mut engine, UnixMillis(at.0 + 999));
    assert!(sends_by_link(&before).is_empty());
    let due = tick_at(&mut engine, UnixMillis(at.0 + 1_500));
    let sent = sent_operations(&engine, &due, &[STATE]);
    assert_eq!(sent, vec![(LINK3, id, Priority::Routine)]);
}

#[test]
fn retransmissions_beyond_the_tick_window_budget_wait_for_the_next_window() {
    let policy = || policy_with_retransmit(AUTHOR_SEED, &[G1_SEED], 1, 1_000, 4_000, 7);
    let mut measure = make_engine_with_config(
        AUTHOR_SEED,
        policy(),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED]),
        EngineConfig::default(),
    );
    let routine = write_state_with_priority(&mut measure, STATE, 1, Priority::Routine);
    let immediate = write_state_with_priority(&mut measure, OTHER_STATE, 2, Priority::Immediate);
    let flash = write_state_with_priority(&mut measure, THIRD_STATE, 3, Priority::Flash);
    let len_routine = retransmit_body_len(&measure, &routine);
    let len_immediate = retransmit_body_len(&measure, &immediate);
    let len_flash = retransmit_body_len(&measure, &flash);
    assert_eq!(len_routine, len_immediate);
    assert_eq!(len_routine, len_flash);
    let budget = len_routine;
    assert!(budget > 0);

    let mut config = EngineConfig::default();
    config.custody_retransmit_budget = Some(RetransmitBudget(budget));
    config.link_credit_frames = None;
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy(),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED]),
        config,
    );
    open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), UnixMillis(0));
    register_peer(&mut engine, LINK, G1_SEED);
    let routine = write_state_with_priority(&mut engine, STATE, 1, Priority::Routine);
    let immediate = write_state_with_priority(&mut engine, OTHER_STATE, 2, Priority::Immediate);
    let flash = write_state_with_priority(&mut engine, THIRD_STATE, 3, Priority::Flash);
    let _ = tick_at(&mut engine, NOW);

    let at = UnixMillis(NOW.0 + 2_000);
    let first_window = tick_at(&mut engine, at);
    let sent_first = sent_operations(&engine, &first_window, &[STATE, OTHER_STATE, THIRD_STATE]);
    assert_eq!(sent_first.len(), 1);
    assert_eq!(sent_first, vec![(LINK, flash, Priority::Flash)]);

    let second_window = tick_at(&mut engine, UnixMillis(at.0 + 1));
    let sent_second = sent_operations(&engine, &second_window, &[STATE, OTHER_STATE, THIRD_STATE]);
    assert_eq!(sent_second, vec![(LINK, immediate, Priority::Immediate)]);

    let third_window = tick_at(&mut engine, UnixMillis(at.0 + 2));
    let sent_third = sent_operations(&engine, &third_window, &[STATE, OTHER_STATE, THIRD_STATE]);
    assert_eq!(sent_third, vec![(LINK, routine, Priority::Routine)]);

    let after = tick_at(&mut engine, UnixMillis(at.0 + 3));
    assert!(sends_by_link(&after).is_empty());
}

#[test]
fn the_class_0_profile_sets_a_low_retransmit_budget() {
    assert_eq!(EngineConfig::default().custody_retransmit_budget, None);
    let budget = EngineConfig::class_0()
        .custody_retransmit_budget
        .expect("budget de classe 0");
    assert!(budget.0 > 0);
    assert!(budget.0 <= 200);
}

#[test]
fn a_guardian_never_retransmits_operations_it_guards() {
    let mut guardian = make_engine(
        G1_SEED,
        policy_with_retransmit(G1_SEED, &[G1_SEED, G2_SEED, G3_SEED], 2, 1_000, 4_000, 7),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED, G3_SEED]),
    );
    open_link_at(
        &mut guardian,
        LINK,
        NodeId(key(AUTHOR_SEED).0),
        UnixMillis(0),
    );
    open_link_at(&mut guardian, LINK2, NodeId(key(G2_SEED).0), UnixMillis(0));
    register_peer(&mut guardian, LINK2, G2_SEED);
    let state = state_at(AUTHOR_SEED, STATE, REFERENCE_HLC, Vec::new(), vec![1; 8]);
    let received = guardian
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(key(AUTHOR_SEED).0),
            frame: encode_envelope_frame(&sealed(&state, AUTHOR_SEED), 400).expect("tient"),
            now: host(NOW),
        })
        .expect("réception");
    assert!(matches!(
        received.ingestions.first(),
        Some(Ingestion::Inserted(_))
    ));
    let acks = sent_acks(&tick_at(&mut guardian, ACK_DUE));
    assert_eq!(acks.len(), 1, "le gardien accuse la réception");
    for delta in [1_500_u64, 3_000, 10_000, 60_000] {
        let output = tick_at(&mut guardian, UnixMillis(NOW.0 + delta));
        assert!(
            sends_by_link(&output).is_empty(),
            "un gardien ne réémet pas la garde d'autrui"
        );
    }
}

#[test]
fn retransmission_never_emits_an_operation_authored_by_another_node() {
    let due = Rc::new(RefCell::new(Vec::new()));
    let policy = ScriptedRetransmit {
        due: Rc::clone(&due),
        pending: vec![NodeId(key(G2_SEED).0)],
    };
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(G1_SEED),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
        EngineConfig::default(),
        policy,
        AllowAll,
    );
    open_link_at(&mut engine, LINK, NodeId(key(G2_SEED).0), UnixMillis(0));
    let state = state_at(AUTHOR_SEED, STATE, REFERENCE_HLC, Vec::new(), vec![1; 8]);
    let id = mx_crypto::op_id(&state);
    let received = engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(key(G2_SEED).0),
            frame: encode_envelope_frame(&sealed(&state, AUTHOR_SEED), 400).expect("tient"),
            now: host(NOW),
        })
        .expect("réception");
    assert!(matches!(
        received.ingestions.first(),
        Some(Ingestion::Inserted(_))
    ));
    due.borrow_mut().push(id);
    let output = engine.handle(Event::Tick { now: host(NOW) }).expect("Tick");
    assert!(
        sends_by_link(&output).is_empty(),
        "seul l'auteur réémet une opération"
    );
}

#[test]
fn a_flash_retransmission_during_bootstrap_is_sent_after_mx() {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED], 1, 1_000, 4_000, 7),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED]),
        config,
    );
    let state_id = write_state_with_priority(&mut engine, STATE, 1, Priority::Flash);

    let enrolment = enrolment_op(&key(G4_SEED), 1_000);
    let enrolment_id = mx_crypto::op_id(&enrolment);
    let fed = engine
        .handle(Event::FrameReceived {
            from: LinkId(9),
            peer: NodeId([0; 32]),
            frame: encode_envelope_frame(&sealed(&enrolment, ADMIN_SEED), 400).expect("tient"),
            now: host(NOW),
        })
        .expect("réception de l'enrôlement");
    assert!(matches!(
        fed.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    let _ = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    register_peer(&mut engine, LINK, G1_SEED);
    let at = UnixMillis(NOW.0 + 2_000);
    let advanced = tick_at(&mut engine, at);
    assert!(
        sends_by_link(&advanced).is_empty(),
        "lien en amorçage : rien n'est émis"
    );

    let peer_fingerprint = RegistryFingerprint::new([0xab; 32]);
    let fingerprint_frame =
        encode_registry_fingerprint_frame(&peer_fingerprint, 400).expect("tient");
    let released = engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(key(G1_SEED).0),
            frame: fingerprint_frame,
            now: host(at),
        })
        .expect("empreinte du voisin");
    let mx_entity = mx_registry::key_entity_name("t1", &key(G4_SEED)).expect("nom");
    let sent = sent_operations(&engine, &released, &[STATE, mx_entity.as_str()]);
    assert_eq!(sent.len(), 2, "enrôlement _mx puis état");
    assert_eq!(sent[0].0, LINK);
    assert_eq!(sent[0].1, enrolment_id);
    assert_eq!(sent[0].2, Priority::Flash);
    assert_eq!(sent[1].1, state_id);
    assert_eq!(sent[1].2, Priority::Flash);
}

#[test]
fn class_0_budget_sends_to_both_guardians_in_two_windows() {
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 1_000, 4_000, 7),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
        EngineConfig::class_0(),
    );
    open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), NOW);
    open_link_at(&mut engine, LINK2, NodeId(key(G2_SEED).0), NOW);
    register_peer(&mut engine, LINK, G1_SEED);
    register_peer(&mut engine, LINK2, G2_SEED);
    let id = write_state_bytes(&mut engine, STATE, vec![0x5a; 69], Priority::Routine);
    let body_len = retransmit_body_len(&engine, &id);
    assert!((183..=191).contains(&body_len), "corps de {body_len} o");
    assert!(
        body_len.saturating_mul(2) > 200,
        "deux envois dépassent le budget de classe 0"
    );
    let _ = tick_at(&mut engine, NOW);

    let at = UnixMillis(NOW.0 + 2_000);
    let first = tick_at(&mut engine, at);
    let sent_first = sent_operations(&engine, &first, &[STATE]);
    assert_eq!(sent_first.len(), 1, "première fenêtre : un seul envoi");
    assert_eq!(sent_first[0].1, id);
    assert_eq!(sent_first[0].2, Priority::Routine);
    assert_eq!(
        engine.next_deadline(),
        Some(at),
        "la cible restante réveille le moteur à la fenêtre suivante"
    );

    let second = tick_at(&mut engine, at);
    let sent_second = sent_operations(&engine, &second, &[STATE]);
    assert_eq!(sent_second.len(), 1, "deuxième fenêtre : la cible restante");
    assert_eq!(sent_second[0].1, id);
    assert_eq!(sent_second[0].2, Priority::Routine);
    let first_link = sent_first[0].0;
    let second_link = sent_second[0].0;
    assert_ne!(first_link, second_link);
    assert_eq!(first_link.min(second_link), LINK);
    assert_eq!(first_link.max(second_link), LINK2);
    assert_ne!(
        engine.next_deadline(),
        Some(at),
        "sans envoi différé, pas de réveil immédiat"
    );
}

#[test]
fn a_budget_window_can_admit_several_sends_that_fit() {
    let body_len = {
        let mut measure = make_engine_with_config(
            AUTHOR_SEED,
            policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 1_000, 4_000, 7),
            registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
            EngineConfig::default(),
        );
        let id = write_state_bytes(&mut measure, STATE, vec![0x5a; 69], Priority::Routine);
        retransmit_body_len(&measure, &id)
    };
    let mut config = EngineConfig::default();
    config.custody_retransmit_budget = Some(RetransmitBudget(body_len.saturating_mul(2)));
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 1_000, 4_000, 7),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
        config,
    );
    open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), NOW);
    open_link_at(&mut engine, LINK2, NodeId(key(G2_SEED).0), NOW);
    register_peer(&mut engine, LINK, G1_SEED);
    register_peer(&mut engine, LINK2, G2_SEED);
    let id = write_state_bytes(&mut engine, STATE, vec![0x5a; 69], Priority::Routine);
    let _ = tick_at(&mut engine, NOW);
    let at = UnixMillis(NOW.0 + 2_000);
    let output = tick_at(&mut engine, at);
    let mut links: Vec<LinkId> = sent_operations(&engine, &output, &[STATE])
        .into_iter()
        .filter(|(_, op, _)| *op == id)
        .map(|(link, _, _)| link)
        .collect();
    links.sort_unstable();
    assert_eq!(links, vec![LINK, LINK2]);
}

#[test]
fn a_tiny_budget_never_starves_both_guardians() {
    let mut config = EngineConfig::default();
    config.custody_retransmit_budget = Some(RetransmitBudget(10));
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 1_000, 4_000, 7),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
        config,
    );
    open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), NOW);
    open_link_at(&mut engine, LINK2, NodeId(key(G2_SEED).0), NOW);
    register_peer(&mut engine, LINK, G1_SEED);
    register_peer(&mut engine, LINK2, G2_SEED);
    let id = write_state_bytes(&mut engine, STATE, vec![0x5a; 69], Priority::Routine);
    let _ = tick_at(&mut engine, NOW);
    let at = UnixMillis(NOW.0 + 2_000);
    let first_output = tick_at(&mut engine, at);
    let first = sent_operations(&engine, &first_output, &[STATE]);
    assert_eq!(first.len(), 1, "un envoi garanti par fenêtre");
    assert_eq!(first[0].1, id);
    let second_output = tick_at(&mut engine, at);
    let second = sent_operations(&engine, &second_output, &[STATE]);
    assert_eq!(second.len(), 1);
    assert_ne!(first[0].0, second[0].0);
}

#[test]
fn a_host_waking_only_at_next_deadline_retransmits() {
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED], 1, 1_000, 4_000, 7),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED]),
        EngineConfig::default(),
    );
    open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), NOW);
    register_peer(&mut engine, LINK, G1_SEED);
    let id = write_state(&mut engine, STATE, 1);
    let initial = tick_at(&mut engine, NOW);
    assert!(sent_operations(&engine, &initial, &[STATE])
        .iter()
        .any(|(_, op, _)| *op == id));

    let mut retransmitted = false;
    for _ in 0..4 {
        let Some(deadline) = engine.next_deadline() else {
            break;
        };
        let output = tick_at(&mut engine, deadline);
        if sent_operations(&engine, &output, &[STATE])
            .iter()
            .any(|(_, op, _)| *op == id)
        {
            retransmitted = true;
            break;
        }
    }
    assert!(
        retransmitted,
        "un hôte réveillé seulement par next_deadline doit réémettre"
    );
}

fn guarded_author() -> TestEngine {
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED], 1, 1_000, 4_000, 7),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED]),
        EngineConfig::default(),
    );
    open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), NOW);
    register_peer(&mut engine, LINK, G1_SEED);
    engine
}

/// Temps monotone et nombre de `Tick` auxquels la première réémission de garde part, quand
/// l'horloge murale saute de `delta` après l'écriture puis qu'un `Tick` le constate.
fn first_custody_retransmit(delta: i64) -> Option<(u64, usize)> {
    let mut engine = guarded_author();
    let id = write_state(&mut engine, STATE, 1);
    let mut host = SkewedHost::starting_at(NOW.0);
    host.tick(&mut engine);
    host.jump(delta);
    host.tick(&mut engine);
    let mono = host.serve(&mut engine, 6, |engine, output| {
        sent_operations(engine, output, &[STATE])
            .iter()
            .any(|(_, op, _)| *op == id)
    })?;
    Some((mono, host.ticks))
}

#[test]
fn a_custody_retransmit_is_served_at_the_same_monotonic_time_after_a_jump_either_way() {
    let reference = first_custody_retransmit(0).expect("réémission sans saut");
    for delta in [3_600_000, -3_600_000] {
        assert_eq!(first_custody_retransmit(delta), Some(reference), "{delta}");
    }
}

/// Comme `first_custody_retransmit`, mais l'hôte confirme l'heure corrigée (`confirm_wall_clock`),
/// avec ou sans `Tick` qui constate le saut avant.
fn first_custody_retransmit_after_confirm(
    delta: i64,
    tick_after_jump: bool,
) -> Option<(u64, usize)> {
    let mut engine = guarded_author();
    let id = write_state(&mut engine, STATE, 1);
    let mut host = SkewedHost::starting_at(NOW.0);
    host.tick(&mut engine);
    host.jump(delta);
    if tick_after_jump {
        host.tick(&mut engine);
    }
    engine.confirm_wall_clock(host.now());
    let mono = host.serve(&mut engine, 6, |engine, output| {
        sent_operations(engine, output, &[STATE])
            .iter()
            .any(|(_, op, _)| *op == id)
    })?;
    Some((mono, host.ticks - usize::from(tick_after_jump)))
}

#[test]
fn a_custody_retransmit_armed_before_a_confirmed_correction_is_served_at_the_same_monotonic_time() {
    let reference = first_custody_retransmit_after_confirm(0, false).expect("sans correction");
    for delta in [3_600_000, -3_600_000, 86_400_000, -86_400_000] {
        for tick_after_jump in [false, true] {
            assert_eq!(
                first_custody_retransmit_after_confirm(delta, tick_after_jump),
                Some(reference),
                "{delta} {tick_after_jump}"
            );
        }
    }
}

#[test]
fn a_deferred_retransmit_is_not_pushed_into_the_future_by_a_confirmed_correction() {
    for delta in [3_600_000, -3_600_000] {
        for tick_after_jump in [false, true] {
            let mut engine = make_engine_with_config(
                AUTHOR_SEED,
                policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 1_000, 4_000, 7),
                registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
                EngineConfig::class_0(),
            );
            open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), NOW);
            open_link_at(&mut engine, LINK2, NodeId(key(G2_SEED).0), NOW);
            register_peer(&mut engine, LINK, G1_SEED);
            register_peer(&mut engine, LINK2, G2_SEED);
            write_state_bytes(&mut engine, STATE, vec![0x5a; 69], Priority::Routine);
            let mut host = SkewedHost::starting_at(NOW.0);
            host.tick(&mut engine);
            host.sleep_until(UnixMillis(NOW.0 + 2_000));
            host.jump(delta);
            if tick_after_jump {
                host.tick(&mut engine);
            }
            engine.confirm_wall_clock(host.now());
            let due = engine.next_deadline().expect("une réémission attend");
            assert!(due <= host.wall(), "{delta} {tick_after_jump} : {due:?}");
        }
    }
}

#[test]
fn a_deferred_retransmit_stays_due_now_in_the_host_clock_after_a_jump_either_way() {
    for delta in [3_600_000, -3_600_000, i64::MAX / 2, i64::MIN / 2] {
        let mut engine = make_engine_with_config(
            AUTHOR_SEED,
            policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 1_000, 4_000, 7),
            registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
            EngineConfig::class_0(),
        );
        open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), NOW);
        open_link_at(&mut engine, LINK2, NodeId(key(G2_SEED).0), NOW);
        register_peer(&mut engine, LINK, G1_SEED);
        register_peer(&mut engine, LINK2, G2_SEED);
        write_state_bytes(&mut engine, STATE, vec![0x5a; 69], Priority::Routine);
        let mut host = SkewedHost::starting_at(NOW.0);
        host.tick(&mut engine);
        host.sleep_until(UnixMillis(NOW.0 + 2_000));
        host.jump(delta);
        host.tick(&mut engine);
        assert!(engine.in_holdover(), "{delta}");
        assert_eq!(engine.next_deadline(), Some(host.wall()), "{delta}");
    }
}

#[test]
fn link_up_ignores_an_unknown_neighbor_and_uses_the_event_time() {
    let link_ups = Rc::new(RefCell::new(Vec::new()));
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED]),
        EngineConfig::default(),
        RecordingPolicy {
            calls: Rc::new(RefCell::new(Vec::new())),
            link_ups: Rc::clone(&link_ups),
        },
        AllowAll,
    );
    engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(UnixMillis(123)),
        })
        .expect("LinkUp");
    assert!(
        link_ups.borrow().is_empty(),
        "un voisin inconnu n'appelle pas on_link_up"
    );

    let unknown = ack(G1_SEED, vec![ParentPrefix([0xee; 16])]);
    engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(key(G1_SEED).0),
            frame: ack_frame(&unknown),
            now: host(NOW),
        })
        .expect("réception");
    engine
        .handle(Event::LinkDown { link: LINK })
        .expect("LinkDown");
    let when = UnixMillis(NOW.0 + 456);
    engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(when),
        })
        .expect("LinkUp");
    assert_eq!(
        link_ups.borrow().as_slice(),
        &[(NodeId(key(G1_SEED).0), Millis(when.0))]
    );
}

fn ack_at(seed: [u8; 32], hlc: u64, prefixes: Vec<ParentPrefix>) -> CustodyAck {
    sign_custody_ack(Hlc::from_raw(hlc), prefixes, &signer(seed)).expect("accusé")
}

fn unsecured(output: &Output) -> Vec<OpId> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Unsecured(id) => Some(*id),
            _ => None,
        })
        .collect()
}

fn feed_revocation(
    engine: &mut TestEngine,
    target_seed: [u8; 32],
    horizon: u64,
    op_hlc: u64,
) -> Output {
    let op = revocation_op(&key(target_seed), horizon, op_hlc, Vec::new());
    receive_op(engine, &op, ADMIN_SEED, NOW)
}

#[test]
fn revoking_a_guardian_after_horizon_emits_unsecured_and_retransmits_to_remaining_guardians() {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(
            AUTHOR_SEED,
            &[G1_SEED, G2_SEED, G3_SEED],
            2,
            1_000,
            4_000,
            7,
        ),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED, G3_SEED]),
        config,
    );
    for (link, seed) in [(LINK, G1_SEED), (LINK2, G2_SEED), (LINK3, G3_SEED)] {
        open_link_at(&mut engine, link, NodeId(key(seed).0), NOW);
        register_peer(&mut engine, link, seed);
    }

    let id = write_state(&mut engine, STATE, 1);
    let _ = tick_at(&mut engine, NOW);

    let _ = feed_ack(
        &mut engine,
        &ack_at(G1_SEED, REFERENCE_HLC + 200, vec![id.prefix()]),
    );
    let secured_out = feed_ack(
        &mut engine,
        &ack_at(G2_SEED, REFERENCE_HLC + 200, vec![id.prefix()]),
    );
    assert_eq!(secured(&secured_out), vec![id]);
    assert!(engine.is_secured(&id));
    assert!(!engine.is_k_unreachable());

    // Révocation de G1 à un horizon antérieur à son accusé.
    let revoked = feed_revocation(&mut engine, G1_SEED, REFERENCE_HLC + 100, 2_000);
    assert_eq!(unsecured(&revoked), vec![id]);
    assert!(!engine.is_secured(&id));
    assert!(!engine.is_k_unreachable(), "G2 et G3 restent valides");

    // Au prochain Tick, l'auteur réémet uniquement vers G3 (ni G1 révoqué, ni G2 déjà accusé).
    let after = tick_at(&mut engine, UnixMillis(NOW.0 + 10));
    let sent: Vec<(LinkId, OpId)> = sent_operations(&engine, &after, &[STATE])
        .into_iter()
        .map(|(link, op, _)| (link, op))
        .collect();
    assert_eq!(sent, vec![(LINK3, id)]);

    // G3 accuse : l'opération redevient sécurisée et Action::Secured est réémise.
    let resecured = feed_ack(
        &mut engine,
        &ack_at(G3_SEED, REFERENCE_HLC + 300, vec![id.prefix()]),
    );
    assert_eq!(secured(&resecured), vec![id]);
    assert!(engine.is_secured(&id));
}

#[test]
fn an_ack_at_or_before_revocation_horizon_keeps_the_operation_secured() {
    let mut engine = make_engine(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[G1_SEED, G2_SEED, G3_SEED], 2),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED, G3_SEED]),
    );
    let id = write_state(&mut engine, STATE, 1);
    let _ = feed_ack(
        &mut engine,
        &ack_at(G1_SEED, REFERENCE_HLC + 100, vec![id.prefix()]),
    );
    let _ = feed_ack(
        &mut engine,
        &ack_at(G2_SEED, REFERENCE_HLC + 100, vec![id.prefix()]),
    );
    assert!(engine.is_secured(&id));

    // Horizon égal à l'HLC de l'accusé : l'accusé compte toujours.
    let revoked = feed_revocation(&mut engine, G1_SEED, REFERENCE_HLC + 100, 2_000);
    assert!(unsecured(&revoked).is_empty());
    assert!(engine.is_secured(&id));

    // Horizon supérieur à l'HLC de l'accusé de G2 : l'accusé compte toujours.
    let revoked_g2 = feed_revocation(&mut engine, G2_SEED, REFERENCE_HLC + 500, 2_001);
    assert!(unsecured(&revoked_g2).is_empty());
    assert!(engine.is_secured(&id));
    assert!(engine.is_k_unreachable(), "seul G3 reste valide pour k = 2");
}

#[test]
fn fewer_than_k_valid_guardians_exposes_k_unreachable_while_node_continues() {
    let mut engine = make_engine(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
    );
    assert!(!engine.is_k_unreachable());

    let id1 = write_state(&mut engine, STATE, 1);
    let _ = feed_ack(
        &mut engine,
        &ack_at(G1_SEED, REFERENCE_HLC + 200, vec![id1.prefix()]),
    );
    let _ = feed_ack(
        &mut engine,
        &ack_at(G2_SEED, REFERENCE_HLC + 200, vec![id1.prefix()]),
    );
    assert!(engine.is_secured(&id1));

    let revoked = feed_revocation(&mut engine, G1_SEED, REFERENCE_HLC + 100, 2_000);
    assert_eq!(unsecured(&revoked), vec![id1]);
    assert!(engine.is_k_unreachable());

    // Le nœud continue : écriture locale, Tick, réception d'accusé fonctionnent sans erreur.
    let id2 = write_state(&mut engine, OTHER_STATE, 2);
    let _ = tick_at(&mut engine, UnixMillis(NOW.0 + 1_000));
    let _ = feed_ack(
        &mut engine,
        &ack_at(G2_SEED, REFERENCE_HLC + 300, vec![id2.prefix()]),
    );
    assert!(!engine.is_secured(&id2));
    assert!(engine.is_k_unreachable());

    // Un moteur construit avec un registre contenant déjà la révocation expose aussi l'état.
    let pre_revoked = make_engine(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2),
        registry_with_revoked(&[AUTHOR_SEED, G1_SEED, G2_SEED], G1_SEED, 1_000),
    );
    assert!(pre_revoked.is_k_unreachable());
}

proptest::proptest! {
    #[test]
    fn ack_and_revocation_arrival_order_never_changes_final_custody_state(
        ack_g1_offset in 0u64..100,
        ack_g2_offset in 0u64..100,
        horizon_g1 in proptest::prop_oneof![
            proptest::strategy::Just(0u64),
            (0u64..100).prop_map(|offset| REFERENCE_HLC + offset),
        ],
        revoke_g2 in proptest::bool::ANY,
        horizon_g2 in proptest::prop_oneof![
            proptest::strategy::Just(0u64),
            (0u64..100).prop_map(|offset| REFERENCE_HLC + offset),
        ],
        perm in proptest::sample::select(vec![
            [0usize, 1, 2, 3],
            [0, 2, 1, 3],
            [2, 0, 1, 3],
            [2, 3, 0, 1],
            [3, 1, 2, 0],
            [1, 3, 0, 2],
        ]),
    ) {
        let run = |order: [usize; 4]| -> (bool, bool) {
            let mut engine = make_engine(
                AUTHOR_SEED,
                policy(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2),
                registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED]),
            );
            let id = write_state(&mut engine, STATE, 1);
            let a1 = ack_at(G1_SEED, REFERENCE_HLC + ack_g1_offset, vec![id.prefix()]);
            let a2 = ack_at(G2_SEED, REFERENCE_HLC + ack_g2_offset, vec![id.prefix()]);
            for step in order {
                match step {
                    0 => {
                        let _ = feed_ack(&mut engine, &a1);
                    }
                    1 => {
                        let _ = feed_ack(&mut engine, &a2);
                    }
                    2 => {
                        let _ = feed_revocation(&mut engine, G1_SEED, horizon_g1, 2_000);
                    }
                    3 => {
                        if revoke_g2 {
                            let _ = feed_revocation(&mut engine, G2_SEED, horizon_g2, 2_001);
                        }
                    }
                    _ => unreachable!(),
                }
            }
            (engine.is_secured(&id), engine.is_k_unreachable())
        };

        let baseline = run([0, 1, 2, 3]);
        let permuted = run(perm);
        proptest::prop_assert_eq!(permuted, baseline);
    }
}

#[test]
fn next_deadline_is_some_while_pending_custody_acks_wait_for_tick() {
    let mut engine = guardian_engine(G1_SEED, policy(G1_SEED, &[G1_SEED, G2_SEED, G3_SEED], 2));
    // Draine l'éventuelle réconciliation initiale pour isoler custody.pending.
    for _ in 0..8 {
        if engine.next_deadline() != Some(NOW) {
            break;
        }
        tick(&mut engine);
    }
    assert_ne!(engine.next_deadline(), Some(NOW));
    let op = state_at(AUTHOR_SEED, STATE, REFERENCE_HLC + 1, Vec::new(), vec![1]);
    let output = receive_op(&mut engine, &op, AUTHOR_SEED, NOW);
    assert!(
        sent_acks(&output).is_empty(),
        "un seul préfixe attend son échéance ou 5 préfixes"
    );
    assert_eq!(engine.next_deadline(), Some(ACK_DUE));

    let flushed = tick_at(&mut engine, ACK_DUE);
    assert_eq!(sent_acks(&flushed).len(), 1);
    assert_ne!(engine.next_deadline(), Some(ACK_DUE));
}

#[test]
fn expired_guardian_is_excluded_from_retransmissions_and_updates_k_unreachable() {
    let expiry_ms = NOW.0 + 10_000;
    let expiry_hlc = expiry_ms << 16;
    let mut registry = registry_enrolling_seeds(&[AUTHOR_SEED, G2_SEED]);
    let admin = signer(ADMIN_SEED);
    let g1_enrol = crate::support::enrolment_op_with_expiry(&key(G1_SEED), 1_000, expiry_hlc);
    registry
        .admit(&open(seal(&g1_enrol, &admin).expect("scellée")).expect("ouverte"))
        .expect("enrôlement expirant admis");

    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 1_000, 4_000, 7),
        registry,
        config,
    );
    for (link, seed) in [(LINK, G1_SEED), (LINK2, G2_SEED)] {
        open_link_at(&mut engine, link, NodeId(key(seed).0), NOW);
        register_peer(&mut engine, link, seed);
    }

    assert!(
        !engine.is_k_unreachable(),
        "avant expiration : G1 et G2 valides"
    );
    let id = write_state(&mut engine, STATE, 1);
    let _ = tick_at(&mut engine, NOW);

    // Avant expiration : les deux gardiens reçoivent la réémission.
    let before = tick_at(&mut engine, UnixMillis(NOW.0 + 2_000));
    let links_before: Vec<LinkId> = sent_operations(&engine, &before, &[STATE])
        .into_iter()
        .map(|(link, _, _)| link)
        .collect();
    assert!(
        links_before.contains(&LINK),
        "G1 encore valide avant expiration"
    );
    assert!(links_before.contains(&LINK2), "G2 valide");
    assert!(!engine.is_k_unreachable());

    // Après expiration de G1 : G1 exclu des réémissions et k = 2 devient inatteignable.
    let after = tick_at(&mut engine, UnixMillis(expiry_ms + 5_000));
    assert!(
        engine.is_k_unreachable(),
        "G1 expiré : il ne reste que G2 pour k = 2"
    );
    let links_after: Vec<LinkId> = sent_operations(&engine, &after, &[STATE])
        .into_iter()
        .map(|(link, _, _)| link)
        .collect();
    assert!(
        !links_after.contains(&LINK),
        "G1 expiré ne doit plus recevoir de réémissions"
    );
    assert!(
        !links_after.contains(&LINK2),
        "k inatteignable : G2 n'est plus relancé non plus"
    );
    assert_eq!(engine.next_deadline(), None, "aucune échéance de garde");

    // Renouvellement de G1 sans expiration : k redevient atteignable et G1 est réinclus.
    let renew = enrolment_op(&key(G1_SEED), (expiry_ms + 5_001) << 16);
    let renew_frame = encode_envelope_frame(&sealed(&renew, ADMIN_SEED), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(key(G1_SEED).0),
            frame: renew_frame,
            now: host(UnixMillis(expiry_ms + 5_001)),
        })
        .expect("réception renouvellement");
    assert!(
        !engine.is_k_unreachable(),
        "après renouvellement de G1, k = 2 est de nouveau atteignable"
    );
    let resumed = tick_at(&mut engine, UnixMillis(expiry_ms + 10_000));
    let links_resumed: Vec<LinkId> = sent_operations(&engine, &resumed, &[STATE])
        .into_iter()
        .map(|(link, _, _)| link)
        .collect();
    assert!(
        links_resumed.contains(&LINK),
        "G1 renouvelé reçoit de nouveau les réémissions"
    );
    assert!(links_resumed.contains(&LINK2));
    assert!(!engine.is_secured(&id));
}

/// Deux gardiens dont l'empreinte de 4 octets est la même, le premier dans l'ordre des clés en
/// tête : l'accusé du second essaie d'abord la clé du premier.
fn colliding_guardians() -> ([u8; 32], [u8; 32]) {
    let seed = |counter: u32| {
        let mut seed = [0; 32];
        seed[..4].copy_from_slice(&counter.to_le_bytes());
        seed[31] = 0xee;
        seed
    };
    let (first, second) = (seed(19_191), seed(45_846));
    assert_eq!(
        author_fingerprint(&key(first)),
        author_fingerprint(&key(second))
    );
    if key(first) < key(second) {
        (first, second)
    } else {
        (second, first)
    }
}

fn colliding_engine(budget: u32) -> (TestEngine, OpId) {
    let (first, second) = colliding_guardians();
    let mut config = EngineConfig::default();
    config.admission.verif_budget = refilled_each_ms(budget);
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy(AUTHOR_SEED, &[first, second], 1),
        registry_enrolling_seeds(&[AUTHOR_SEED, first, second]),
        config,
    );
    let id = write_state(&mut engine, STATE, 1);
    (engine, id)
}

fn verifs(engine: &TestEngine) -> u64 {
    engine.metrics().energy().verify_strict
}

#[test]
fn an_ack_with_more_candidate_keys_than_the_budget_resumes_on_the_next_tick() {
    let (_, second) = colliding_guardians();
    let (mut engine, id) = colliding_engine(1);

    let received = feed_ack(&mut engine, &ack(second, vec![id.prefix()]));
    assert_eq!(verifs(&engine), 1);
    assert_eq!(received.ingestions, vec![Ingestion::Deferred]);
    assert!(!engine.is_secured(&id));
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 1)));

    let next = tick_at(&mut engine, UnixMillis(NOW.0 + 1));
    assert_eq!(verifs(&engine), 2);
    assert_eq!(secured(&next), vec![id]);
    assert!(next.ingestions.is_empty());
}

#[test]
fn a_forged_ack_stops_after_the_last_candidate_key() {
    let (_, second) = colliding_guardians();
    let (mut engine, id) = colliding_engine(1);
    let forged = wrong_context(second, vec![id.prefix()]);

    feed_ack(&mut engine, &forged);
    let next = tick_at(&mut engine, UnixMillis(NOW.0 + 1));
    let after = tick_at(&mut engine, UnixMillis(NOW.0 + 2));

    assert_eq!(verifs(&engine), 2);
    assert!(next.ingestions.is_empty());
    assert!(after.ingestions.is_empty());
    assert!(!engine.is_secured(&id));
}

#[test]
fn a_budget_covering_every_candidate_key_checks_the_ack_at_once() {
    let (_, second) = colliding_guardians();
    let (mut engine, id) = colliding_engine(2);

    let received = feed_ack(&mut engine, &ack(second, vec![id.prefix()]));

    assert_eq!(secured(&received), vec![id]);
    assert!(received.ingestions.is_empty());
}

#[test]
fn a_composite_cut_inside_an_ack_resumes_at_the_next_key_without_redoing_the_first_items() {
    for (budget, ticks) in [(1, 2), (2, 1)] {
        let (_, second) = colliding_guardians();
        let (mut engine, id) = colliding_engine(budget);
        let op = obs_at(AUTHOR_SEED, OBS_ENTITY, REFERENCE_HLC, vec![1]);
        let envelope = encode_envelope_frame(&sealed(&op, AUTHOR_SEED), 400).expect("tient");
        let frames = [envelope, ack_frame(&ack(second, vec![id.prefix()]))];
        let mut bytes = vec![0x02];
        for frame in &frames {
            let (tag, body) = frame.bytes.split_first().expect("trame non vide");
            bytes.push(*tag);
            bytes.extend(u16::try_from(body.len()).expect("courte").to_be_bytes());
            bytes.extend(body);
        }

        let received = engine
            .handle(Event::FrameReceived {
                peer: NodeId([0; 32]),
                from: LINK,
                frame: Frame { bytes },
                now: host(NOW),
            })
            .expect("réception");
        let mut ingestions = received.ingestions;
        let mut reached = secured(&Output {
            actions: received.actions,
            ingestions: Vec::new(),
        });
        for step in 1..=ticks {
            assert!(reached.is_empty(), "budget {budget}");
            let next = tick_at(&mut engine, UnixMillis(NOW.0 + step));
            reached.extend(secured(&next));
            ingestions.extend(next.ingestions);
        }

        assert_eq!(reached, vec![id], "budget {budget}");
        assert_eq!(verifs(&engine), 3, "budget {budget}");
        let inserted = ingestions
            .iter()
            .filter(|ingestion| !matches!(ingestion, Ingestion::Deferred))
            .count();
        assert_eq!(inserted, 1, "budget {budget}");
    }
}

/// Opération `state` de `AUTHOR_SEED` sur une entité propre à `index`.
fn nth_state(index: u8, priority: Priority, parents: Vec<OpId>) -> Operation {
    Operation::new(
        name(&format!("/t1/c42/state/track/n{index:03}")),
        parents,
        Hlc::from_raw(REFERENCE_HLC + u64::from(index)),
        key(AUTHOR_SEED),
        priority,
        set(&[index; 4]),
    )
    .expect("state d'au plus 3 parents")
}

fn receive_on(engine: &mut TestEngine, link: LinkId, op: &Operation, now: UnixMillis) -> Output {
    let frame = encode_envelope_frame(&sealed(op, AUTHOR_SEED), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: link,
            frame,
            now: host(now),
        })
        .expect("réception d'opération")
}

/// Préfixes des accusés émis sur `link`, un lot par accusé.
fn acked_on(output: &Output, link: LinkId) -> Vec<Vec<ParentPrefix>> {
    sends_by_link(output)
        .into_iter()
        .filter(|(to, _)| *to == link)
        .flat_map(|(_, frame)| match decode_frame(&frame) {
            Ok(FrameBody::Composite(items)) => items,
            Ok(body) => vec![body],
            other => panic!("trame valide attendue, obtenu {other:?}"),
        })
        .filter_map(|body| match body {
            FrameBody::CustodyAck(ack) => Some(ack.prefixes().to_vec()),
            _ => None,
        })
        .collect()
}

fn prefixes_of(ops: &[Operation]) -> Vec<ParentPrefix> {
    let mut prefixes: Vec<ParentPrefix> =
        ops.iter().map(|op| mx_crypto::op_id(op).prefix()).collect();
    prefixes.sort_unstable();
    prefixes
}

fn custody_guardian() -> TestEngine {
    guardian_engine(G1_SEED, policy(G1_SEED, &[G1_SEED, G2_SEED, G3_SEED], 2))
}

#[test]
fn five_operations_within_a_second_give_one_ack_despite_the_ticks_between_them() {
    let mut guardian = custody_guardian();
    let ops: Vec<Operation> = (0..5)
        .map(|index| nth_state(index, Priority::Routine, Vec::new()))
        .collect();
    let mut acks = Vec::new();
    for (op, step) in ops.iter().zip(0_u64..) {
        let at = UnixMillis(NOW.0 + 150 * step);
        acks.extend(acked_on(&receive_on(&mut guardian, LINK, op, at), LINK));
        acks.extend(acked_on(
            &tick_at(&mut guardian, UnixMillis(at.0 + 50)),
            LINK,
        ));
    }
    assert_eq!(acks, vec![prefixes_of(&ops)]);
}

#[test]
fn an_ack_batch_is_due_one_second_after_its_first_prefix() {
    let mut guardian = custody_guardian();
    let ops = [
        nth_state(0, Priority::Routine, Vec::new()),
        nth_state(1, Priority::Routine, Vec::new()),
    ];
    assert!(acked_on(&receive_on(&mut guardian, LINK, &ops[0], NOW), LINK).is_empty());
    let later = UnixMillis(NOW.0 + 400);
    assert!(acked_on(&receive_on(&mut guardian, LINK, &ops[1], later), LINK).is_empty());
    assert_eq!(guardian.next_deadline(), Some(ACK_DUE));

    let early = tick_at(&mut guardian, UnixMillis(ACK_DUE.0 - 1));
    assert!(acked_on(&early, LINK).is_empty());
    assert_eq!(guardian.next_deadline(), Some(ACK_DUE));

    let due = tick_at(&mut guardian, ACK_DUE);
    assert_eq!(acked_on(&due, LINK), vec![prefixes_of(&ops)]);
    assert!(guardian.next_deadline().is_none_or(|next| next > ACK_DUE));
}

#[test]
fn a_flash_ack_leaves_at_once_with_the_batch_of_its_link() {
    let mut guardian = custody_guardian();
    let alone = nth_state(0, Priority::Flash, Vec::new());
    let output = receive_on(&mut guardian, LINK, &alone, NOW);
    assert_eq!(
        acked_on(&output, LINK),
        vec![prefixes_of(std::slice::from_ref(&alone))]
    );

    let ops = [
        nth_state(1, Priority::Routine, Vec::new()),
        nth_state(2, Priority::Routine, Vec::new()),
        nth_state(3, Priority::Flash, Vec::new()),
    ];
    assert!(acked_on(&receive_on(&mut guardian, LINK, &ops[0], NOW), LINK).is_empty());
    assert!(acked_on(&receive_on(&mut guardian, LINK, &ops[1], NOW), LINK).is_empty());
    let output = receive_on(&mut guardian, LINK, &ops[2], NOW);
    assert_eq!(acked_on(&output, LINK), vec![prefixes_of(&ops)]);
}

#[test]
fn a_flash_ack_of_an_operation_released_by_another_link_leaves_on_its_own_link() {
    let mut guardian = custody_guardian();
    open_link(&mut guardian, LINK2);
    let parent = nth_state(0, Priority::Routine, Vec::new());
    let child = Operation::new(
        name("/t1/c42/state/track/n000"),
        vec![mx_crypto::op_id(&parent)],
        Hlc::from_raw(REFERENCE_HLC + 10),
        key(AUTHOR_SEED),
        Priority::Flash,
        set(&[9; 4]),
    )
    .expect("un parent");

    let waiting = receive_on(&mut guardian, LINK, &child, NOW);
    assert!(acked_on(&waiting, LINK).is_empty(), "le parent manque");

    let released = receive_on(&mut guardian, LINK2, &parent, NOW);
    assert_eq!(
        acked_on(&released, LINK),
        vec![prefixes_of(std::slice::from_ref(&child))]
    );
}

#[test]
fn an_ack_batch_lost_with_its_link_is_acked_again_when_the_operation_comes_back() {
    let mut guardian = custody_guardian();
    let op = nth_state(0, Priority::Routine, Vec::new());
    receive_on(&mut guardian, LINK, &op, NOW);
    guardian
        .handle(Event::LinkDown { link: LINK })
        .expect("LinkDown");
    assert!(guardian.next_deadline().is_none_or(|next| next != ACK_DUE));
    open_link_at(&mut guardian, LINK, NodeId([0; 32]), NOW);
    assert!(acked_on(&tick_at(&mut guardian, ACK_DUE), LINK).is_empty());

    let again = UnixMillis(NOW.0 + 2_000);
    receive_on(&mut guardian, LINK, &op, again);
    let due = tick_at(&mut guardian, UnixMillis(again.0 + 1_000));
    assert_eq!(
        acked_on(&due, LINK),
        vec![prefixes_of(std::slice::from_ref(&op))]
    );
}

#[test]
fn a_due_ack_batch_is_taken_even_while_its_link_is_still_bootstrapping() {
    let mut guardian = make_engine_with_config(
        G1_SEED,
        policy(G1_SEED, &[G1_SEED, G2_SEED, G3_SEED], 2),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED, G3_SEED]),
        grouping_config(),
    );
    guardian
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let op = nth_state(0, Priority::Routine, Vec::new());
    receive_on(&mut guardian, LINK, &op, NOW);

    tick_at(&mut guardian, ACK_DUE);

    assert!(guardian.next_deadline().is_none_or(|next| next > ACK_DUE));
}

/// Temps monotone auquel l'accusé part, quand l'horloge murale saute de `delta` pendant son
/// attente.
fn ack_served_at(delta: i64) -> Option<u64> {
    let mut guardian = custody_guardian();
    receive_on(
        &mut guardian,
        LINK,
        &nth_state(0, Priority::Routine, Vec::new()),
        NOW,
    );
    let mut host = SkewedHost::starting_at(NOW.0);
    host.tick(&mut guardian);
    host.jump(delta);
    host.tick(&mut guardian);
    host.serve(&mut guardian, 4, |_, output| {
        !acked_on(output, LINK).is_empty()
    })
}

#[test]
fn an_ack_batch_is_served_at_the_same_monotonic_time_after_a_jump_either_way() {
    for delta in [0, 3_600_000, -3_600_000] {
        assert_eq!(ack_served_at(delta), Some(NOW.0 + 1_000), "{delta}");
    }
}

#[test]
fn the_ack_delay_is_zero_by_default_in_both_profiles() {
    assert_eq!(EngineConfig::default().custody_ack_delay, Millis(0));
    assert_eq!(EngineConfig::class_0().custody_ack_delay, Millis(0));
}

#[test]
fn by_default_an_ack_leaves_at_the_next_tick_and_no_date_stays_in_the_past() {
    let mut guardian = make_engine(
        G1_SEED,
        policy(G1_SEED, &[G1_SEED, G2_SEED, G3_SEED], 2),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED, G3_SEED]),
    );
    open_link(&mut guardian, LINK);
    let op = nth_state(0, Priority::Routine, Vec::new());
    receive_on(&mut guardian, LINK, &op, NOW);
    assert_eq!(guardian.next_deadline(), Some(NOW), "dû sans attendre");

    let output = tick_at(&mut guardian, NOW);
    assert_eq!(
        acked_on(&output, LINK),
        vec![prefixes_of(std::slice::from_ref(&op))]
    );
    assert!(guardian.next_deadline().is_none_or(|next| next > NOW));
}

#[test]
fn the_ack_delay_is_the_configured_one() {
    for delay in [0_u64, 250, 5_000] {
        let mut config = EngineConfig::default();
        config.custody_ack_delay = Millis(delay);
        let mut guardian = make_engine_with_config(
            G1_SEED,
            policy(G1_SEED, &[G1_SEED, G2_SEED, G3_SEED], 2),
            registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED, G2_SEED, G3_SEED]),
            config,
        );
        open_link(&mut guardian, LINK);
        let op = nth_state(0, Priority::Routine, Vec::new());
        receive_on(&mut guardian, LINK, &op, NOW);
        let due = UnixMillis(NOW.0 + delay);
        assert_eq!(guardian.next_deadline(), Some(due), "{delay}");
        assert_eq!(
            acked_on(&tick_at(&mut guardian, due), LINK).len(),
            1,
            "{delay}"
        );
    }
}

#[test]
fn deferred_retransmissions_wait_while_k_is_unreachable_and_leave_at_the_renewal() {
    let expiry_ms = NOW.0 + 10_000;
    let mut registry = registry_enrolling_seeds(&[AUTHOR_SEED, G2_SEED]);
    let g1_enrol = crate::support::enrolment_op_with_expiry(&key(G1_SEED), 1_000, expiry_ms << 16);
    registry
        .admit(&open(seal(&g1_enrol, &signer(ADMIN_SEED)).expect("scellée")).expect("ouverte"))
        .expect("enrôlement expirant admis");
    let mut config = EngineConfig::default();
    config.custody_retransmit_budget = Some(RetransmitBudget(1));
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 1_000, 60_000, 7),
        registry,
        config,
    );
    for (link, seed) in [(LINK, G1_SEED), (LINK2, G2_SEED)] {
        open_link_at(&mut engine, link, NodeId(key(seed).0), NOW);
        register_peer(&mut engine, link, seed);
    }
    write_state(&mut engine, STATE, 1);
    let _ = tick_at(&mut engine, NOW);
    let first = tick_at(&mut engine, UnixMillis(NOW.0 + 2_000));
    assert_eq!(
        sent_operations(&engine, &first, &[STATE]).len(),
        1,
        "budget : un envoi part, l'autre est différé"
    );

    let after = tick_at(&mut engine, UnixMillis(expiry_ms + 1));
    assert!(sent_operations(&engine, &after, &[STATE]).is_empty());
    assert_eq!(engine.next_deadline(), None);

    let renewed = UnixMillis(expiry_ms + 2);
    let renew = enrolment_op(&key(G1_SEED), renewed.0 << 16);
    engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(key(G1_SEED).0),
            frame: encode_envelope_frame(&sealed(&renew, ADMIN_SEED), 400).expect("tient"),
            now: host(renewed),
        })
        .expect("renouvellement");
    assert!(engine.next_deadline().is_some_and(|at| at <= renewed));
    let resumed = tick_at(&mut engine, renewed);
    assert_eq!(sent_operations(&engine, &resumed, &[STATE]).len(), 1);
}

/// `k = 2`, G1 a tout accusé puis expire à 10 s ; le lien de G2, coupé avant le premier `Tick`,
/// revient à 60 s. Budget de réémission de 200 o, réémission 5 s / 300 s, un `Tick` par seconde,
/// l'hôte rend le crédit de chaque trame. Si `g2_acks`, G2 accuse aussitôt ce qu'il reçoit, et le
/// banc s'arrête à la seconde, rendue, où les `count` opérations sont sécurisées (900 s au plus) ;
/// sinon il court 3 600 s. Rend aussi le nombre d'opérations envoyées à G2 après la 60e seconde.
/// Aucune date passée n'est annoncée en chemin.
fn postponed_sends_case(count: usize, g2_acks: bool) -> (Option<u64>, usize) {
    let expiry_ms = NOW.0 + 10_000;
    let mut registry = registry_enrolling_seeds(&[AUTHOR_SEED, G2_SEED]);
    let g1_enrol = crate::support::enrolment_op_with_expiry(&key(G1_SEED), 1_000, expiry_ms << 16);
    registry
        .admit(&open(seal(&g1_enrol, &signer(ADMIN_SEED)).expect("scellée")).expect("ouverte"))
        .expect("enrôlement expirant admis");
    let mut config = EngineConfig::default();
    config.custody_retransmit_budget = Some(RetransmitBudget(200));
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 5_000, 300_000, 7),
        registry,
        config,
    );
    for (link, seed) in [(LINK, G1_SEED), (LINK2, G2_SEED)] {
        open_link_at(&mut engine, link, NodeId(key(seed).0), NOW);
        register_peer(&mut engine, link, seed);
    }
    engine
        .handle(Event::LinkDown { link: LINK2 })
        .expect("LinkDown");
    let entities: Vec<String> = (0..count)
        .map(|index| format!("/t1/c42/state/track/{index:04}"))
        .collect();
    let names: Vec<&str> = entities.iter().map(String::as_str).collect();
    let ids: Vec<OpId> = names
        .iter()
        .map(|entity| write_state(&mut engine, entity, 1))
        .collect();
    let _ = tick_at(&mut engine, NOW);
    for id in &ids {
        let _ = feed_ack_from(&mut engine, LINK, G1_SEED, &ack(G1_SEED, vec![id.prefix()]));
    }

    let mut sends = 0;
    for second in 1..=if g2_acks { 900_u64 } else { 3_600 } {
        let at = UnixMillis(NOW.0 + 1_000 * second);
        if second == 60 {
            open_link_at(&mut engine, LINK2, NodeId(key(G2_SEED).0), at);
        }
        let out = tick_at(&mut engine, at);
        assert!(
            engine.next_deadline().is_none_or(|next| next >= at),
            "date passée à la seconde {second}"
        );
        for action in &out.actions {
            let Action::Send { to, frame } = action else {
                continue;
            };
            engine
                .handle(Event::LinkReady {
                    link: *to,
                    bytes: ReleasedBytes(frame.bytes.len()),
                    now: host(at),
                })
                .expect("LinkReady");
        }
        for (link, id, _) in sent_operations(&engine, &out, &names) {
            sends += usize::from(link == LINK2 && second > 60);
            if link == LINK2 && g2_acks {
                let _ = engine
                    .handle(Event::FrameReceived {
                        from: LINK2,
                        peer: NodeId(key(G2_SEED).0),
                        frame: ack_frame(&ack(G2_SEED, vec![id.prefix()])),
                        now: host(at),
                    })
                    .expect("accusé de G2");
            }
        }
        if ids.iter().all(|id| engine.is_secured(id)) {
            return (Some(second), sends);
        }
    }
    (None, sends)
}

#[test]
#[ignore = "mesure : --ignored --nocapture"]
fn measure_postponed_sends() {
    for count in [20, 60] {
        let (secured_at, _) = postponed_sends_case(count, true);
        let (_, sends) = postponed_sends_case(count, false);
        println!("{count} opérations : sécurisées à {secured_at:?} s, {sends} envois à G2 muet");
    }
}
// Fin du banc des envois reportés.

/// Les bornes sont les valeurs mesurées sur la base de `#490`, sans arrêt par opération.
#[test]
fn a_reachable_operation_postponed_by_the_budget_leaves_at_the_next_window() {
    for (count, base_second) in [(20, 85), (60, 125)] {
        let (secured_at, _) = postponed_sends_case(count, true);
        assert!(
            secured_at.is_some_and(|second| second <= base_second),
            "{count} opérations : {secured_at:?}"
        );
    }
}

#[test]
fn a_stopped_operation_emits_nothing_and_keeps_its_postponed_send() {
    let expiry_ms = NOW.0 + 100_000;
    let mut registry = registry_enrolling_seeds(&[AUTHOR_SEED, G2_SEED]);
    let g1_enrol = crate::support::enrolment_op_with_expiry(&key(G1_SEED), 1_000, expiry_ms << 16);
    registry
        .admit(&open(seal(&g1_enrol, &signer(ADMIN_SEED)).expect("scellée")).expect("ouverte"))
        .expect("enrôlement expirant admis");
    let mut config = EngineConfig::default();
    config.custody_retransmit_budget = Some(RetransmitBudget(1));
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 60_000, 300_000, 7),
        registry,
        config,
    );
    for (link, seed) in [(LINK, G1_SEED), (LINK2, G2_SEED)] {
        open_link_at(&mut engine, link, NodeId(key(seed).0), NOW);
        register_peer(&mut engine, link, seed);
        engine.set_link_credit_frames(link, None);
    }
    let reachable = write_state_with_priority(&mut engine, STATE, 1, Priority::Flash);
    let stopped = write_state(&mut engine, OTHER_STATE, 2);
    let _ = tick_at(&mut engine, NOW);
    let _ = feed_ack_from(
        &mut engine,
        LINK,
        G1_SEED,
        &ack(G1_SEED, vec![reachable.prefix()]),
    );
    let ops = |engine: &TestEngine, out: &Output| -> Vec<(LinkId, OpId)> {
        sent_operations(engine, out, &[STATE, OTHER_STATE])
            .into_iter()
            .map(|(link, id, _)| (link, id))
            .collect()
    };
    let first = tick_at(&mut engine, UnixMillis(NOW.0 + 90_000));
    assert_eq!(ops(&engine, &first), vec![(LINK2, reachable)]);

    // G1 expiré : la seconde opération ne peut plus atteindre `k`.
    let at = UnixMillis(expiry_ms + 1_000);
    let expired = tick_at(&mut engine, at);
    assert!(ops(&engine, &expired).is_empty());
    assert!(
        engine.next_deadline().is_some_and(|next| next > at),
        "seule reste la date de réémission de l'opération encore atteignable"
    );
    let _ = feed_ack_from(
        &mut engine,
        LINK2,
        G2_SEED,
        &ack(G2_SEED, vec![reachable.prefix()]),
    );
    assert!(engine.is_secured(&reachable));
    assert_eq!(engine.next_deadline(), None);

    let renewed = UnixMillis(expiry_ms + 2_000);
    renew_g1(&mut engine, renewed);
    assert_eq!(engine.next_deadline(), Some(renewed));
    let resumed = tick_at(&mut engine, renewed);
    assert_eq!(ops(&engine, &resumed), vec![(LINK2, stopped)]);
}

#[test]
fn a_link_flapping_every_two_seconds_still_lets_the_retransmission_leave() {
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED], 1, 5_000, 60_000, 7),
        registry_enrolling_seeds(&[AUTHOR_SEED, G1_SEED]),
        EngineConfig::default(),
    );
    open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), NOW);
    register_peer(&mut engine, LINK, G1_SEED);
    let id = write_state(&mut engine, STATE, 1);
    let _ = tick_at(&mut engine, NOW);

    let mut sent_after = None;
    for step in 1..=200_u64 {
        let at = UnixMillis(NOW.0 + 100 * step);
        if step % 20 == 0 {
            engine
                .handle(Event::LinkDown { link: LINK })
                .expect("LinkDown");
            open_link_at(&mut engine, LINK, NodeId(key(G1_SEED).0), at);
        }
        let output = tick_at(&mut engine, at);
        if sent_operations(&engine, &output, &[STATE])
            .iter()
            .any(|(_, op, _)| *op == id)
        {
            sent_after = Some(100 * step);
            break;
        }
    }
    assert!(sent_after.is_some_and(|ms| ms <= 7_600), "{sent_after:?}");
}

#[test]
fn a_link_ready_dates_the_engine_like_the_other_events() {
    let (mut engine, expiry_ms) = engine_with_expiring_g1(EngineConfig::default());
    write_state(&mut engine, STATE, 1);
    let _ = tick_at(&mut engine, NOW);
    let ready = |engine: &mut TestEngine, at| {
        engine
            .handle(Event::LinkReady {
                link: LINK,
                bytes: ReleasedBytes(1),
                now: host(at),
            })
            .expect("LinkReady");
    };
    let later = UnixMillis(expiry_ms - 2_000);
    assert!(engine.next_deadline().is_some_and(|at| at < later));
    ready(&mut engine, later);
    assert_eq!(engine.next_deadline(), Some(later));
    // G1 expiré, `k` n'est plus à portée : plus d'échéance.
    ready(&mut engine, UnixMillis(expiry_ms + 1));
    assert_eq!(engine.next_deadline(), None);
}

/// Engin auteur avec `k = 2`, G1 qui expire à `NOW + 10 s` et G2, tous deux reliés.
fn engine_with_expiring_g1(config: EngineConfig) -> (TestEngine, u64) {
    let expiry_ms = NOW.0 + 10_000;
    let mut registry = registry_enrolling_seeds(&[AUTHOR_SEED, G2_SEED]);
    let g1_enrol = crate::support::enrolment_op_with_expiry(&key(G1_SEED), 1_000, expiry_ms << 16);
    registry
        .admit(&open(seal(&g1_enrol, &signer(ADMIN_SEED)).expect("scellée")).expect("ouverte"))
        .expect("enrôlement expirant admis");
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(AUTHOR_SEED, &[G1_SEED, G2_SEED], 2, 5_000, 60_000, 7),
        registry,
        config,
    );
    for (link, seed) in [(LINK, G1_SEED), (LINK2, G2_SEED)] {
        open_link_at(&mut engine, link, NodeId(key(seed).0), NOW);
        register_peer(&mut engine, link, seed);
    }
    (engine, expiry_ms)
}

fn revoke_at(engine: &mut TestEngine, target: [u8; 32], horizon: u64, at: UnixMillis) {
    let op = revocation_op(&key(target), horizon, at.0 << 16, Vec::new());
    engine
        .handle(Event::FrameReceived {
            from: LINK2,
            peer: NodeId(key(G2_SEED).0),
            frame: encode_envelope_frame(&sealed(&op, ADMIN_SEED), 400).expect("tient"),
            now: host(at),
        })
        .expect("révocation");
}

fn renew_g1(engine: &mut TestEngine, at: UnixMillis) {
    let renew = enrolment_op(&key(G1_SEED), at.0 << 16);
    engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(key(G1_SEED).0),
            frame: encode_envelope_frame(&sealed(&renew, ADMIN_SEED), 400).expect("tient"),
            now: host(at),
        })
        .expect("renouvellement");
}

/// Envois de `id` par lien, sur un `Tick` par seconde de `from` à `from + 600 s`.
fn retransmissions_of(engine: &mut TestEngine, id: OpId, from: u64) -> Vec<LinkId> {
    let mut links = Vec::new();
    for second in 1..=600_u64 {
        let out = tick_at(engine, UnixMillis(from + 1_000 * second));
        links.extend(
            sent_operations(engine, &out, &[STATE])
                .into_iter()
                .filter(|(_, op, _)| *op == id)
                .map(|(link, _, _)| link),
        );
    }
    links
}

#[test]
fn an_ack_counted_before_the_guardian_expired_or_was_revoked_keeps_the_other_one_relaunched() {
    for revoke in [false, true] {
        let (mut engine, expiry_ms) = engine_with_expiring_g1(EngineConfig::default());
        let id = write_state(&mut engine, STATE, 1);
        let _ = tick_at(&mut engine, NOW);
        let _ = feed_ack_from(&mut engine, LINK, G1_SEED, &ack(G1_SEED, vec![id.prefix()]));
        if revoke {
            revoke_at(&mut engine, G1_SEED, expiry_ms << 16, NOW);
        }

        let links = retransmissions_of(&mut engine, id, expiry_ms);
        assert!(engine.is_k_unreachable(), "revoke={revoke}");
        assert!(links.contains(&LINK2), "revoke={revoke} : {links:?}");
        assert!(!links.contains(&LINK), "revoke={revoke} : {links:?}");

        let out = feed_ack_from(
            &mut engine,
            LINK2,
            G2_SEED,
            &ack(G2_SEED, vec![id.prefix()]),
        );
        assert_eq!(secured(&out), vec![id], "revoke={revoke}");
        assert_eq!(engine.next_deadline(), None, "revoke={revoke}");
    }
}

#[test]
fn an_ack_dropped_by_the_revocation_horizon_stops_the_retransmission_and_its_date() {
    let (mut engine, _) = engine_with_expiring_g1(EngineConfig::default());
    let id = write_state(&mut engine, STATE, 1);
    let _ = tick_at(&mut engine, NOW);
    let _ = feed_ack_from(&mut engine, LINK, G1_SEED, &ack(G1_SEED, vec![id.prefix()]));
    revoke_at(&mut engine, G1_SEED, 1, NOW);

    assert!(retransmissions_of(&mut engine, id, NOW.0).is_empty());
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn only_the_operation_that_can_still_reach_k_is_relaunched() {
    let (mut engine, expiry_ms) = engine_with_expiring_g1(EngineConfig::default());
    let acked = write_state(&mut engine, STATE, 1);
    let unacked = write_state(&mut engine, OTHER_STATE, 2);
    let _ = tick_at(&mut engine, NOW);
    let _ = feed_ack_from(
        &mut engine,
        LINK,
        G1_SEED,
        &ack(G1_SEED, vec![acked.prefix()]),
    );

    let mut sent = BTreeSet::new();
    for second in 1..=600_u64 {
        let out = tick_at(&mut engine, UnixMillis(expiry_ms + 1_000 * second));
        sent.extend(
            sent_operations(&engine, &out, &[STATE, OTHER_STATE])
                .into_iter()
                .map(|(link, op, _)| (link, op)),
        );
    }
    assert!(sent.contains(&(LINK2, acked)), "{sent:?}");
    assert!(sent.iter().all(|&(_, op)| op != unacked), "{sent:?}");
}

#[test]
fn the_retransmission_resumes_at_the_renewal_without_announcing_a_past_date() {
    let (mut engine, expiry_ms) = engine_with_expiring_g1(EngineConfig::default());
    let id = write_state(&mut engine, STATE, 1);
    let _ = tick_at(&mut engine, NOW);
    let _ = tick_at(&mut engine, UnixMillis(expiry_ms + 1));
    assert_eq!(engine.next_deadline(), None);

    let renewed = UnixMillis(expiry_ms + 100_000);
    renew_g1(&mut engine, renewed);
    assert_eq!(engine.next_deadline(), Some(renewed));
    let resumed = tick_at(&mut engine, renewed);
    let mut links: Vec<LinkId> = sent_operations(&engine, &resumed, &[STATE])
        .into_iter()
        .filter(|(_, op, _)| *op == id)
        .map(|(link, _, _)| link)
        .collect();
    links.sort();
    assert_eq!(links, vec![LINK, LINK2]);
    assert!(engine.next_deadline().is_some_and(|at| at > renewed));
}

#[test]
fn under_k_unreachable_a_postponed_send_of_a_reachable_operation_leaves_at_the_next_tick() {
    let expiry_ms = NOW.0 + 10_000;
    let mut registry = registry_enrolling_seeds(&[AUTHOR_SEED, G2_SEED, G3_SEED]);
    let g1_enrol = crate::support::enrolment_op_with_expiry(&key(G1_SEED), 1_000, expiry_ms << 16);
    registry
        .admit(&open(seal(&g1_enrol, &signer(ADMIN_SEED)).expect("scellée")).expect("ouverte"))
        .expect("enrôlement expirant admis");
    let mut config = EngineConfig::default();
    config.custody_retransmit_budget = Some(RetransmitBudget(1));
    let mut engine = make_engine_with_config(
        AUTHOR_SEED,
        policy_with_retransmit(
            AUTHOR_SEED,
            &[G1_SEED, G2_SEED, G3_SEED],
            3,
            5_000,
            5_000,
            7,
        ),
        registry,
        config,
    );
    for (link, seed) in [(LINK, G1_SEED), (LINK2, G2_SEED), (LINK3, G3_SEED)] {
        open_link_at(&mut engine, link, NodeId(key(seed).0), NOW);
        register_peer(&mut engine, link, seed);
        engine.set_link_credit_frames(link, None);
    }
    let id = write_state(&mut engine, STATE, 1);
    let _ = tick_at(&mut engine, NOW);
    let _ = feed_ack_from(&mut engine, LINK, G1_SEED, &ack(G1_SEED, vec![id.prefix()]));

    let mut sent = Vec::new();
    for second in 1..=50_u64 {
        let at = UnixMillis(expiry_ms + 1_000 * second);
        let out = tick_at(&mut engine, at);
        for (link, _, _) in sent_operations(&engine, &out, &[STATE]) {
            // Le premier envoi d'une paire en laisse un reporté, annoncé tout de suite.
            if sent.len() % 2 == 0 {
                assert_eq!(engine.next_deadline(), Some(at), "seconde {second}");
            } else {
                assert!(engine.next_deadline().is_some_and(|next| next > at));
            }
            sent.push((second, link));
        }
    }
    assert!(engine.is_k_unreachable());
    assert_eq!(sent.len(), 20, "dix paires : {sent:?}");
    for pair in sent.chunks(2) {
        assert_eq!((pair[0].1, pair[1].1), (LINK2, LINK3), "{sent:?}");
        assert_eq!(pair[1].0, pair[0].0 + 1, "{sent:?}");
    }
    assert!(
        sent.windows(3).all(|three| three[2].0 >= three[0].0 + 5),
        "{sent:?}"
    );
}
