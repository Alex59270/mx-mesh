//! Seuil d'administration `k_admin` à la couture du moteur : recalcul différé, garde des
//! gardiens et filtre de relais après franchissement du seuil.

use mx_core::{Hlc, Millis, NodeId, OpId, Operation, Priority, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_custody::{GuardFactor, RetransmitConfig, RetransmitSeed, StaticPolicy};
use mx_engine::{
    encode_envelope_frame, encode_parents_request_frame, Action, Engine, EngineConfig, Event,
    Ingestion, LinkId, Output, ParentsRequest,
};
use mx_ports::{Frame, LocalWrite, Signer};
use mx_registry::Registry;
use mx_store_mem::MemStore;

use crate::support::{
    acl_grant_op_by, enrolment_op_by, name, obs_at, open_link, open_link_at, revocation_op_by,
    sealed, set, signer, state_at, verified, ADMIN_SEED, REFERENCE_HLC,
};

type TestEngine = Engine<MemStore, Ed25519Signer>;

const SECOND_ADMIN_SEED: [u8; 32] = [0xa2; 32];
const THIRD_ADMIN_SEED: [u8; 32] = [0xa3; 32];
const AUTHOR_SEED: [u8; 32] = [0x0b; 32];
const GUARDIAN_SEED: [u8; 32] = [0x11; 32];
const SECOND_GUARDIAN_SEED: [u8; 32] = [0x12; 32];
const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const OTHER_SEED: [u8; 32] = [0x02; 32];
const THIRD_NODE_SEED: [u8; 32] = [0x03; 32];
const STATE_A: &str = "/t1/c42/state/track/aaaa";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const BASE: u64 = REFERENCE_HLC;
const FROM: LinkId = LinkId(7);
const ADMIN_LINK: LinkId = LinkId(9);
const HOUR_MS: u64 = 3_600_000;
const WINDOW_MS: u64 = 10 * HOUR_MS;

fn raw_ms(ms: u64) -> u64 {
    ms << 16
}

fn author() -> PublicKey {
    signer(AUTHOR_SEED).public_key()
}

fn guardian() -> PublicKey {
    signer(GUARDIAN_SEED).public_key()
}

fn admin1() -> PublicKey {
    signer(ADMIN_SEED).public_key()
}

fn admin_registry() -> Registry {
    Registry::new(
        "t1",
        [
            signer(ADMIN_SEED).public_key(),
            signer(SECOND_ADMIN_SEED).public_key(),
            signer(THIRD_ADMIN_SEED).public_key(),
        ],
    )
    .expect("théâtre valide")
}

fn admitted(registry: &mut Registry, op: &Operation, seed: [u8; 32]) {
    registry
        .admit(&verified(op, seed))
        .expect("opération de registre valide");
}

fn enrolment_with_expiry_by(
    seed: [u8; 32],
    target: &PublicKey,
    hlc: u64,
    expires_at: u64,
) -> Operation {
    let (entity, payload) =
        mx_registry::enrolment_with_expiry("t1", target, Hlc::from_raw(expires_at))
            .expect("enrôlement expirant");
    Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(hlc),
        signer(seed).public_key(),
        Priority::Flash,
        payload,
    )
    .expect("state sans parent")
}

fn registry_with_author_and_guardian(admin_seed: [u8; 32]) -> Registry {
    let mut registry = admin_registry();
    admitted(
        &mut registry,
        &enrolment_op_by(admin_seed, &author(), 1_000),
        admin_seed,
    );
    admitted(
        &mut registry,
        &enrolment_op_by(admin_seed, &guardian(), 1_000),
        admin_seed,
    );
    admitted(
        &mut registry,
        &acl_grant_op_by(admin_seed, &author(), "c42/state", 1_000),
        admin_seed,
    );
    registry
}

fn receive_as<
    S: mx_ports::Store,
    A: mx_ports::AccessPolicy,
    Q: mx_ports::Scheduler + Clone,
    C: mx_ports::CustodyPolicy,
>(
    engine: &mut Engine<S, Ed25519Signer, A, Q, C>,
    link: LinkId,
    peer: NodeId,
    op: &Operation,
    seed: [u8; 32],
) -> Output {
    let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer,
            from: link,
            frame,
            now: NOW,
        })
        .expect("réception")
}

fn receive(engine: &mut TestEngine, op: &Operation, seed: [u8; 32]) -> Output {
    receive_as(engine, FROM, NodeId([0; 32]), op, seed)
}

fn inserted_id(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("une insertion attendue, obtenu {other:?}"),
    }
}

fn secured_engine(registry: Registry, config: EngineConfig) -> (TestEngine, OpId) {
    let author_key = author();
    let guardian_key = guardian();
    let author_policy = StaticPolicy::with_factor(author_key, [guardian_key], GuardFactor::new(1))
        .expect("politique de l'auteur");
    let mut engine = Engine::new(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry.clone(),
        config,
        author_policy,
    );
    let written = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE_A),
                priority: Priority::Routine,
                payload: set(b"v"),
            },
            now: NOW,
        })
        .expect("écriture locale sous le préfixe accordé");
    let id = inserted_id(&written);

    let guardian_policy = StaticPolicy::with_factor(
        guardian_key,
        [guardian_key, signer(SECOND_GUARDIAN_SEED).public_key()],
        GuardFactor::new(1),
    )
    .expect("politique du gardien");
    let mut guardian_engine = Engine::new(
        MemStore::new(),
        signer(GUARDIAN_SEED),
        registry,
        crate::support::quiet_config(),
        guardian_policy,
    );
    open_link(&mut guardian_engine, FROM);
    let op = state_at(AUTHOR_SEED, STATE_A, BASE, Vec::new(), b"v".to_vec());
    let received = receive(&mut guardian_engine, &op, AUTHOR_SEED);
    assert!(matches!(
        received.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    let tick = guardian_engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: Millis(NOW.0),
        })
        .expect("tick du gardien");
    let ack_frame = tick
        .actions
        .iter()
        .find_map(|action| match action {
            Action::Send { frame, .. } => Some(frame.clone()),
            _ => None,
        })
        .expect("accusé de garde émis");
    let secured = engine
        .handle(Event::FrameReceived {
            peer: NodeId(guardian_key.0),
            from: FROM,
            frame: ack_frame,
            now: NOW,
        })
        .expect("accusé reçu par l'auteur");
    assert!(secured.actions.contains(&Action::Secured(id)));
    assert!(engine.is_secured(&id));
    (engine, id)
}

#[test]
fn the_k_admin_th_revocation_of_an_admin_defers_recalc_and_unsecures_the_guardian() {
    let (mut engine, id) = secured_engine(
        registry_with_author_and_guardian(ADMIN_SEED),
        EngineConfig::class_0(),
    );

    let first = receive(
        &mut engine,
        &revocation_op_by(SECOND_ADMIN_SEED, &admin1(), 0, 2_000, Vec::new()),
        SECOND_ADMIN_SEED,
    );
    assert!(first.actions.is_empty());
    assert!(matches!(
        first.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert!(engine.is_secured(&id));
    assert_eq!(engine.awaiting_recalc(), 0);

    let second = receive(
        &mut engine,
        &revocation_op_by(THIRD_ADMIN_SEED, &admin1(), 0, 2_001, Vec::new()),
        THIRD_ADMIN_SEED,
    );
    assert!(matches!(
        second.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert_eq!(second.actions, vec![Action::Unsecured(id)]);
    assert!(!engine.is_secured(&id));
    assert_eq!(engine.awaiting_recalc(), 1);

    let tick = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: Millis(NOW.0),
        })
        .expect("tick");
    assert_eq!(tick.actions, vec![Action::Retract(name(STATE_A))]);
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn a_guardian_revoked_at_a_deep_horizon_falls_only_at_the_k_admin_th_vote() {
    let (mut engine, id) = secured_engine(
        registry_with_author_and_guardian(SECOND_ADMIN_SEED),
        crate::support::quiet_config(),
    );
    let first = receive(
        &mut engine,
        &revocation_op_by(ADMIN_SEED, &guardian(), 0, 2_000, Vec::new()),
        ADMIN_SEED,
    );
    assert!(first.actions.is_empty());
    assert!(engine.is_secured(&id));

    let second = receive(
        &mut engine,
        &revocation_op_by(THIRD_ADMIN_SEED, &guardian(), 0, 2_001, Vec::new()),
        THIRD_ADMIN_SEED,
    );
    assert!(second.actions.contains(&Action::Unsecured(id)));
    assert!(!engine.is_secured(&id));
}

#[test]
fn a_guardian_revoked_beyond_the_solo_quota_falls_only_at_the_k_admin_th_vote() {
    let mut registry = registry_with_author_and_guardian(SECOND_ADMIN_SEED);
    for (index, seed) in [OTHER_SEED, THIRD_NODE_SEED, [0x04; 32]]
        .into_iter()
        .enumerate()
    {
        let offset = u64::try_from(index).expect("index court").saturating_add(1) * 1_000;
        let target = signer(seed).public_key();
        admitted(
            &mut registry,
            &revocation_op_by(
                ADMIN_SEED,
                &target,
                raw_ms(WINDOW_MS + offset - 500),
                raw_ms(WINDOW_MS + offset),
                Vec::new(),
            ),
            ADMIN_SEED,
        );
    }
    let (mut engine, id) = secured_engine(registry, crate::support::quiet_config());
    let first = receive(
        &mut engine,
        &revocation_op_by(
            ADMIN_SEED,
            &guardian(),
            raw_ms(WINDOW_MS + 4_000),
            raw_ms(WINDOW_MS + 5_000),
            Vec::new(),
        ),
        ADMIN_SEED,
    );
    assert!(first.actions.is_empty());
    assert!(engine.is_secured(&id));

    let second = receive(
        &mut engine,
        &revocation_op_by(
            THIRD_ADMIN_SEED,
            &guardian(),
            raw_ms(WINDOW_MS + 4_500),
            raw_ms(WINDOW_MS + 6_000),
            Vec::new(),
        ),
        THIRD_ADMIN_SEED,
    );
    assert!(second.actions.contains(&Action::Unsecured(id)));
    assert!(!engine.is_secured(&id));
}

fn ask<
    S: mx_ports::Store,
    A: mx_ports::AccessPolicy,
    Q: mx_ports::Scheduler + Clone,
    C: mx_ports::CustodyPolicy,
>(
    engine: &mut Engine<S, Ed25519Signer, A, Q, C>,
    request: &ParentsRequest,
) -> Vec<Frame> {
    let frame = encode_parents_request_frame(request, 200).expect("tient");
    let output = engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: FROM,
            frame,
            now: NOW,
        })
        .expect("réception");
    let mut actions = output.actions;
    let mut turns = 0;
    while engine.next_deadline() == Some(NOW) {
        let tick = engine
            .handle(Event::Tick {
                now: NOW,
                monotonic: Millis(NOW.0),
            })
            .expect("tick");
        actions.extend(tick.actions);
        turns += 1;
        assert!(turns < 8, "les réponses attendues ne se vident pas");
    }
    actions
        .into_iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame),
            _ => None,
        })
        .collect()
}

#[test]
fn the_relay_filter_reflects_the_threshold_revocation_immediately() {
    let mut registry = admin_registry();
    admitted(
        &mut registry,
        &enrolment_op_by(SECOND_ADMIN_SEED, &author(), 1_000),
        SECOND_ADMIN_SEED,
    );
    admitted(
        &mut registry,
        &acl_grant_op_by(SECOND_ADMIN_SEED, &author(), "c42/state", 1_000),
        SECOND_ADMIN_SEED,
    );
    let mut engine = Engine::new(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry,
        crate::support::quiet_config(),
        StaticPolicy::unsecured(),
    );
    open_link(&mut engine, FROM);
    let op = state_at(AUTHOR_SEED, STATE_A, BASE + 100, Vec::new(), b"v".to_vec());
    let written = receive(&mut engine, &op, AUTHOR_SEED);
    let id = inserted_id(&written);
    let request = ParentsRequest::new(vec![id.prefix()], Vec::new()).expect("demande valide");
    assert!(!ask(&mut engine, &request).is_empty());

    let first = receive(
        &mut engine,
        &revocation_op_by(ADMIN_SEED, &author(), 0, 2_000, Vec::new()),
        ADMIN_SEED,
    );
    assert!(matches!(
        first.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert!(!ask(&mut engine, &request).is_empty());

    let second = receive(
        &mut engine,
        &revocation_op_by(THIRD_ADMIN_SEED, &author(), 0, 2_001, Vec::new()),
        THIRD_ADMIN_SEED,
    );
    assert!(matches!(
        second.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert!(ask(&mut engine, &request).is_empty());
}

#[test]
fn a_threshold_revocation_stops_custody_retransmission() {
    let mut registry = admin_registry();
    admitted(
        &mut registry,
        &enrolment_op_by(SECOND_ADMIN_SEED, &author(), 1_000),
        SECOND_ADMIN_SEED,
    );
    admitted(
        &mut registry,
        &acl_grant_op_by(SECOND_ADMIN_SEED, &author(), "c42/state", 1_000),
        SECOND_ADMIN_SEED,
    );
    let policy = StaticPolicy::with_retransmit(
        author(),
        [guardian()],
        GuardFactor::new(1),
        RetransmitConfig::new(Millis(1_000), Millis(4_000), RetransmitSeed(7)),
    )
    .expect("politique de garde valide");
    let mut engine = Engine::new(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry,
        crate::support::quiet_config(),
        policy,
    );
    open_link_at(&mut engine, FROM, NodeId(guardian().0), NOW);
    let written = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE_A),
                priority: Priority::Routine,
                payload: set(b"v"),
            },
            now: NOW,
        })
        .expect("écriture locale");
    let _ = inserted_id(&written);
    let initial = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: Millis(NOW.0),
        })
        .expect("tick initial");
    assert!(
        initial
            .actions
            .iter()
            .any(|action| matches!(action, Action::Send { .. })),
        "l'écriture initiale part vers le gardien"
    );

    for (seed, hlc) in [(ADMIN_SEED, 2_000), (THIRD_ADMIN_SEED, 2_001)] {
        let revocation = revocation_op_by(seed, &author(), 0, hlc, Vec::new());
        let output = receive_as(&mut engine, ADMIN_LINK, NodeId([0; 32]), &revocation, seed);
        assert!(matches!(
            output.ingestions.as_slice(),
            [Ingestion::Inserted(_)]
        ));
    }

    let at = UnixMillis(NOW.0.saturating_add(2_000));
    let output = engine
        .handle(Event::Tick {
            now: at,
            monotonic: Millis(at.0),
        })
        .expect("tick de réémission");
    let sent: Vec<Frame> = output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame.clone()),
            _ => None,
        })
        .collect();
    assert!(
        sent.is_empty(),
        "aucune réémission attendue, {} trame(s)",
        sent.len()
    );
}

#[test]
fn an_unrelated_observation_op_cannot_be_written_after_the_deep_revocation_threshold() {
    let mut registry = admin_registry();
    admitted(
        &mut registry,
        &enrolment_op_by(SECOND_ADMIN_SEED, &author(), 1_000),
        SECOND_ADMIN_SEED,
    );
    admitted(
        &mut registry,
        &acl_grant_op_by(SECOND_ADMIN_SEED, &author(), "c42/obs", 1_000),
        SECOND_ADMIN_SEED,
    );
    let mut engine = Engine::new(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry,
        crate::support::quiet_config(),
        StaticPolicy::unsecured(),
    );
    let obs = obs_at(AUTHOR_SEED, "/t1/c42/obs/track/aaaa", BASE + 100, vec![1]);
    assert!(matches!(
        receive(&mut engine, &obs, AUTHOR_SEED)
            .ingestions
            .as_slice(),
        [Ingestion::Inserted(_)]
    ));
    for (seed, hlc) in [(ADMIN_SEED, 2_000), (THIRD_ADMIN_SEED, 2_001)] {
        let revocation = revocation_op_by(seed, &author(), 0, hlc, Vec::new());
        assert!(matches!(
            receive(&mut engine, &revocation, seed)
                .ingestions
                .as_slice(),
            [Ingestion::Inserted(_)]
        ));
    }
    let later = obs_at(AUTHOR_SEED, "/t1/c42/obs/track/aaaa", BASE + 101, vec![2]);
    let refused = receive(&mut engine, &later, AUTHOR_SEED);
    assert!(matches!(
        refused.ingestions.as_slice(),
        [Ingestion::Refused(mx_engine::Refusal::Unauthorized { .. })]
    ));
}

#[test]
fn an_engine_started_with_a_revoked_admin_treats_its_enrolled_guardian_as_revoked() {
    let mut registry = admin_registry();
    admitted(
        &mut registry,
        &enrolment_op_by(ADMIN_SEED, &guardian(), 1_000),
        ADMIN_SEED,
    );
    for (seed, hlc) in [(SECOND_ADMIN_SEED, 2_000), (THIRD_ADMIN_SEED, 2_001)] {
        admitted(
            &mut registry,
            &revocation_op_by(seed, &admin1(), 0, hlc, Vec::new()),
            seed,
        );
    }
    let policy = StaticPolicy::with_factor(author(), [guardian()], GuardFactor::new(1))
        .expect("politique de garde valide");
    let engine = Engine::new(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry,
        crate::support::quiet_config(),
        policy,
    );
    assert!(engine.is_k_unreachable());
}

#[test]
fn an_acl_only_target_is_not_marked_revoked_at_startup() {
    let mut registry = admin_registry();
    admitted(
        &mut registry,
        &acl_grant_op_by(ADMIN_SEED, &guardian(), "c42/state", 1_000),
        ADMIN_SEED,
    );
    for (seed, hlc) in [(SECOND_ADMIN_SEED, 2_000), (THIRD_ADMIN_SEED, 2_001)] {
        admitted(
            &mut registry,
            &revocation_op_by(seed, &admin1(), 0, hlc, Vec::new()),
            seed,
        );
    }
    let policy = StaticPolicy::with_factor(author(), [guardian()], GuardFactor::new(1))
        .expect("politique de garde valide");
    let engine = Engine::new(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry,
        crate::support::quiet_config(),
        policy,
    );
    assert!(!engine.is_k_unreachable());
}

#[test]
fn a_threshold_admin_revocation_recalculates_writes_past_the_remaining_expiry() {
    let mut registry = admin_registry();
    let expiry = BASE + 500;
    admitted(
        &mut registry,
        &enrolment_with_expiry_by(SECOND_ADMIN_SEED, &author(), 50, expiry),
        SECOND_ADMIN_SEED,
    );
    admitted(
        &mut registry,
        &enrolment_op_by(ADMIN_SEED, &author(), 200),
        ADMIN_SEED,
    );
    admitted(
        &mut registry,
        &acl_grant_op_by(SECOND_ADMIN_SEED, &author(), "c42/state", 100),
        SECOND_ADMIN_SEED,
    );
    let mut engine = Engine::new(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry,
        crate::support::quiet_config(),
        StaticPolicy::unsecured(),
    );
    let old = state_at(
        AUTHOR_SEED,
        STATE_A,
        BASE + 100,
        Vec::new(),
        b"old".to_vec(),
    );
    let old_id = inserted_id(&receive(&mut engine, &old, AUTHOR_SEED));
    let new = state_at(
        AUTHOR_SEED,
        STATE_A,
        BASE + 700,
        vec![old_id],
        b"new".to_vec(),
    );
    let written = receive(&mut engine, &new, AUTHOR_SEED);
    assert!(written
        .actions
        .iter()
        .any(|action| matches!(action, Action::Publish(update) if update.value == b"new")));

    let first = receive(
        &mut engine,
        &revocation_op_by(SECOND_ADMIN_SEED, &admin1(), 0, 2_000, Vec::new()),
        SECOND_ADMIN_SEED,
    );
    assert!(first.actions.is_empty());
    let second = receive(
        &mut engine,
        &revocation_op_by(THIRD_ADMIN_SEED, &admin1(), 0, 2_001, Vec::new()),
        THIRD_ADMIN_SEED,
    );
    assert!(
        second.actions.iter().any(|action| matches!(
            action,
            Action::Publish(update) if update.hlc == Hlc::from_raw(BASE + 100)
                && update.value == b"old"
        )),
        "recalcul attendu vers « old », obtenu {:?}",
        second.actions
    );
}
