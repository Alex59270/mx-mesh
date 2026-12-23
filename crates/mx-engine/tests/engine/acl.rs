//! Contrôle d'accès par préfixe à la couture du moteur : politique *fail-closed* par défaut,
//! écriture locale, réception, relais, garde et recalcul CRDT sur retrait ACL.

use std::num::NonZeroUsize;

use mx_core::{EntityName, Hlc, Millis, NodeId, OpId, Operation, Priority, PublicKey, UnixMillis};
use mx_crypto::{name_short_id, Ed25519Signer};
use mx_custody::{GuardFactor, RetransmitConfig, RetransmitSeed, StaticPolicy};
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_parents_request_frame, Action, Engine,
    EngineConfig, EngineError, Event, FrameBody, Ingestion, LinkId, Output, ParentsRequest,
    Refusal,
};
use mx_ports::{
    AccessPolicy, CustodyPolicy, EntityUpdate, Frame, LocalWrite, Scheduler, Signer,
    StaticAccessPolicy, Store,
};
use mx_registry::Registry;
use mx_store_mem::MemStore;

use crate::support::{
    acl_grant_op, acl_grant_op_by, acl_prefix, acl_retraction_op, enrolment_op_by, name, obs_at,
    open_link, open_link_at, read_sent_all, registry_enrolling, registry_with_grants,
    revocation_op_by, sealed, set, signer, state_at, stored, verified, Observer, ADMIN_SEED,
    REFERENCE_HLC,
};

type RegistryEngine = Engine<MemStore, Ed25519Signer>;

const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const AUTHOR_SEED: [u8; 32] = [0x0b; 32];
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const GUARDIAN_SEED: [u8; 32] = [0x11; 32];
const SECOND_GUARDIAN_SEED: [u8; 32] = [0x12; 32];
const SECOND_ADMIN_SEED: [u8; 32] = [0xa2; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const FROM: LinkId = LinkId(7);
const ADMIN_LINK: LinkId = LinkId(9);
const BASE: u64 = REFERENCE_HLC;
const STATE_A: &str = "/t1/c42/state/track/aaaa";
const STATE_C7: &str = "/t1/c7/state/track/bbbb";
const OBS_A: &str = "/t1/c42/obs/track/aaaa";
const OBS_OTHER: &str = "/t1/c42/obs/track/bbbb";

fn author() -> PublicKey {
    signer(AUTHOR_SEED).public_key()
}

fn other() -> PublicKey {
    signer(OTHER_SEED).public_key()
}

fn guardian_key() -> PublicKey {
    signer(GUARDIAN_SEED).public_key()
}

fn registry_engine(grants: &[(PublicKey, &str)]) -> RegistryEngine {
    Engine::new(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_with_grants(&[author(), other()], grants),
        crate::support::quiet_config(),
        StaticPolicy::unsecured(),
    )
}

fn receive<S: Store, A: AccessPolicy, Q: Scheduler + Clone, C: CustodyPolicy>(
    engine: &mut Engine<S, Ed25519Signer, A, Q, C>,
    op: &Operation,
    seed: [u8; 32],
) -> Output {
    receive_as(engine, FROM, NodeId([0; 32]), op, seed, NOW)
}

fn receive_as<S: Store, A: AccessPolicy, Q: Scheduler + Clone, C: CustodyPolicy>(
    engine: &mut Engine<S, Ed25519Signer, A, Q, C>,
    link: LinkId,
    peer: NodeId,
    op: &Operation,
    seed: [u8; 32],
    now: UnixMillis,
) -> Output {
    let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer,
            from: link,
            frame,
            now,
        })
        .expect("réception")
}

fn inserted_id(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("une insertion attendue, obtenu {other:?}"),
    }
}

fn update(entity: &str, hlc: u64, value: &[u8]) -> Action {
    Action::Publish(EntityUpdate {
        entity: name(entity),
        hlc: Hlc::from_raw(hlc),
        value: value.to_vec(),
    })
}

fn write_state(
    engine: &mut RegistryEngine,
    entity: &str,
    hlc: u64,
    parents: Vec<OpId>,
    value: &[u8],
) -> OpId {
    let op = state_at(AUTHOR_SEED, entity, hlc, parents, value.to_vec());
    inserted_id(&receive(engine, &op, AUTHOR_SEED))
}

fn write_chain(engine: &mut RegistryEngine, entity: &str, old_hlc: u64, new_hlc: u64) -> OpId {
    let old_id = write_state(engine, entity, old_hlc, Vec::new(), b"old");
    write_state(engine, entity, new_hlc, vec![old_id], b"new");
    old_id
}

#[test]
fn a_local_write_without_a_grant_is_denied_by_default_and_nothing_is_stored() {
    let mut engine = Engine::new(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry_with_grants(&[author()], &[]),
        crate::support::quiet_config(),
        StaticPolicy::unsecured(),
    );
    let entity: EntityName = name(STATE_A);
    let result = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: entity.clone(),
            priority: Priority::Routine,
            payload: set(b"value"),
        },
        now: NOW,
    });
    assert_eq!(
        result,
        Err(EngineError::AccessDenied {
            author: author(),
            entity,
            hlc: Hlc::from_raw(BASE),
        })
    );
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn a_local_write_under_a_granted_prefix_is_admitted_and_others_are_denied() {
    let mut engine = Engine::new(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry_with_grants(&[author()], &[(author(), "c42/state")]),
        crate::support::quiet_config(),
        StaticPolicy::unsecured(),
    );
    let admitted = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE_A),
                priority: Priority::Routine,
                payload: set(b"value"),
            },
            now: NOW,
        })
        .expect("écriture sous préfixe accordé");
    assert!(matches!(
        admitted.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert!(matches!(admitted.actions.as_slice(), [Action::Publish(_)]));

    for denied in [
        OBS_A,
        "/t1/c420/state/track/aaaa",
        "/t1/c4/state/track/aaaa",
        STATE_C7,
    ] {
        let payload = if denied.contains("/obs/") {
            vec![1]
        } else {
            set(b"x")
        };
        let result = engine.handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(denied),
                priority: Priority::Routine,
                payload,
            },
            now: NOW,
        });
        assert!(
            matches!(result, Err(EngineError::AccessDenied { .. })),
            "{denied} : {result:?}"
        );
    }
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn a_received_write_without_a_grant_is_refused_with_access_denied() {
    let mut engine = registry_engine(&[]);
    let obs = obs_at(AUTHOR_SEED, OBS_A, BASE + 100, vec![1]);
    let output = receive(&mut engine, &obs, AUTHOR_SEED);
    assert_eq!(
        output,
        Output {
            actions: Vec::new(),
            ingestions: vec![Ingestion::Refused(Refusal::AccessDenied {
                author: author(),
                entity: name(OBS_A),
                hlc: Hlc::from_raw(BASE + 100),
            })],
        }
    );
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn a_received_write_under_a_granted_prefix_is_admitted_and_another_prefix_is_refused() {
    let mut engine = registry_engine(&[(author(), "c42/state")]);
    let state = state_at(AUTHOR_SEED, STATE_A, BASE + 100, Vec::new(), b"v".to_vec());
    let admitted = receive(&mut engine, &state, AUTHOR_SEED);
    assert!(matches!(
        admitted.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    let obs = obs_at(AUTHOR_SEED, OBS_A, BASE + 110, vec![1]);
    let refused = receive(&mut engine, &obs, AUTHOR_SEED);
    assert_eq!(
        refused.ingestions,
        vec![Ingestion::Refused(Refusal::AccessDenied {
            author: author(),
            entity: name(OBS_A),
            hlc: Hlc::from_raw(BASE + 110),
        })]
    );
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn an_acl_grant_received_in_mx_authorizes_later_writes() {
    let mut engine = registry_engine(&[]);
    let obs = obs_at(AUTHOR_SEED, OBS_A, BASE + 100, vec![1]);
    let before = receive(&mut engine, &obs, AUTHOR_SEED);
    assert!(matches!(
        before.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::AccessDenied { .. })]
    ));

    let grant = acl_grant_op(&author(), "c42/obs", 1_000);
    let granted = receive(&mut engine, &grant, ADMIN_SEED);
    assert!(matches!(
        granted.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    let admitted = receive(&mut engine, &obs, AUTHOR_SEED);
    assert!(matches!(
        admitted.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    let retraction = acl_retraction_op(&author(), "c42/obs", BASE + 100, 2_000);
    let retracted = receive(&mut engine, &retraction, ADMIN_SEED);
    assert!(matches!(
        retracted.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    let later = obs_at(AUTHOR_SEED, OBS_A, BASE + 101, vec![2]);
    let denied = receive(&mut engine, &later, AUTHOR_SEED);
    assert!(matches!(
        denied.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::AccessDenied { .. })]
    ));
}

#[test]
fn an_explicit_static_access_policy_is_injected_through_with_access() {
    let policy = StaticAccessPolicy::from_rules([(author(), acl_prefix("c42/state"))]);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry_enrolling(&[author()]),
        crate::support::quiet_config(),
        StaticPolicy::unsecured(),
        policy,
    );
    let admitted = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE_A),
                priority: Priority::Routine,
                payload: set(b"value"),
            },
            now: NOW,
        })
        .expect("politique statique accordée");
    assert!(matches!(
        admitted.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    let denied = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: name(OBS_A),
            priority: Priority::Routine,
            payload: vec![1],
        },
        now: NOW,
    });
    assert!(matches!(denied, Err(EngineError::AccessDenied { .. })));
}

#[test]
fn a_guardian_without_write_right_can_ack_custody_and_be_secured() {
    let guardian = guardian_key();
    let registry = registry_with_grants(&[author(), guardian], &[(author(), "c42/state")]);
    assert!(!registry.can_write(&guardian, &name(STATE_A), Hlc::from_raw(BASE + 100)));

    let author_policy = StaticPolicy::with_factor(author(), [guardian], GuardFactor::new(1))
        .expect("politique de l'auteur");
    let mut author_engine = Engine::new(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry.clone(),
        crate::support::quiet_config(),
        author_policy,
    );
    let written = author_engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE_A),
                priority: Priority::Routine,
                payload: set(&[1]),
            },
            now: NOW,
        })
        .expect("écriture de l'auteur sous son préfixe accordé");
    let id = inserted_id(&written);

    let guardian_policy = StaticPolicy::with_factor(
        guardian,
        [guardian, signer(SECOND_GUARDIAN_SEED).public_key()],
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
    let op = state_at(AUTHOR_SEED, STATE_A, BASE, Vec::new(), vec![1]);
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
    assert!(matches!(
        decode_frame(&ack_frame),
        Ok(FrameBody::CustodyAck(_))
    ));

    let secured_output = author_engine
        .handle(Event::FrameReceived {
            peer: NodeId(guardian.0),
            from: FROM,
            frame: ack_frame,
            now: NOW,
        })
        .expect("accusé reçu par l'auteur");
    assert_eq!(
        secured_output
            .actions
            .iter()
            .filter_map(|action| match action {
                Action::Secured(secured) => Some(*secured),
                _ => None,
            })
            .collect::<Vec<_>>(),
        vec![id]
    );
    assert!(author_engine.is_secured(&id));
}

#[test]
fn an_acl_retraction_recomputes_the_target_entities_in_the_same_event() {
    let mut engine = registry_engine(&[(author(), "c42/state")]);
    write_chain(&mut engine, STATE_A, BASE + 100, BASE + 500);
    let retraction = acl_retraction_op(&author(), "c42/state", BASE + 200, 2_000);
    let output = receive(&mut engine, &retraction, ADMIN_SEED);
    assert_eq!(output.actions, vec![update(STATE_A, BASE + 100, b"old")]);
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn an_acl_retraction_retracts_an_obs_without_remaining_value() {
    let mut engine = registry_engine(&[(author(), "c42/obs")]);
    let obs = obs_at(AUTHOR_SEED, OBS_A, BASE + 100, vec![1]);
    assert!(matches!(
        receive(&mut engine, &obs, AUTHOR_SEED)
            .ingestions
            .as_slice(),
        [Ingestion::Inserted(_)]
    ));
    let retraction = acl_retraction_op(&author(), "c42/obs", BASE + 50, 2_000);
    let output = receive(&mut engine, &retraction, ADMIN_SEED);
    assert_eq!(output.actions, vec![Action::Retract(name(OBS_A))]);
}

#[test]
fn an_acl_retraction_leaves_entities_of_another_granted_prefix_untouched() {
    let mut engine = registry_engine(&[(author(), "c42/state"), (author(), "c7")]);
    write_chain(&mut engine, STATE_A, BASE + 100, BASE + 500);
    write_chain(&mut engine, STATE_C7, BASE + 100, BASE + 500);
    let retraction = acl_retraction_op(&author(), "c42/state", BASE + 200, 2_000);
    let output = receive(&mut engine, &retraction, ADMIN_SEED);
    assert_eq!(output.actions, vec![update(STATE_A, BASE + 100, b"old")]);
}

#[test]
fn an_acl_retraction_only_recomputes_when_its_horizon_appears_or_lowers() {
    let mut engine = registry_engine(&[(author(), "c42/state")]);
    write_chain(&mut engine, STATE_A, BASE + 100, BASE + 500);
    let first = acl_retraction_op(&author(), "c42/state", BASE + 200, 2_000);
    assert_eq!(
        receive(&mut engine, &first, ADMIN_SEED).actions,
        vec![update(STATE_A, BASE + 100, b"old")]
    );
    let higher = acl_retraction_op(&author(), "c42/state", BASE + 400, 2_001);
    assert!(receive(&mut engine, &higher, ADMIN_SEED).actions.is_empty());
    let lower = acl_retraction_op(&author(), "c42/state", BASE + 50, 2_002);
    assert_eq!(
        receive(&mut engine, &lower, ADMIN_SEED).actions,
        vec![Action::Retract(name(STATE_A))]
    );
}

#[test]
fn an_older_honest_obs_becomes_the_value_when_the_latest_obs_was_acl_retracted() {
    let mut engine = registry_engine(&[(author(), "c42/obs"), (other(), "c42/obs")]);
    let latest = obs_at(AUTHOR_SEED, OBS_A, BASE + 200, vec![1]);
    assert!(matches!(
        receive(&mut engine, &latest, AUTHOR_SEED)
            .ingestions
            .as_slice(),
        [Ingestion::Inserted(_)]
    ));
    let retraction = acl_retraction_op(&author(), "c42/obs", BASE + 150, 2_000);
    let retracted = receive(&mut engine, &retraction, ADMIN_SEED);
    assert_eq!(retracted.actions, vec![Action::Retract(name(OBS_A))]);

    let older = obs_at(OTHER_SEED, OBS_A, BASE + 100, vec![2]);
    let applied = receive(&mut engine, &older, OTHER_SEED);
    assert_eq!(applied.actions, vec![update(OBS_A, BASE + 100, &[2])]);
    assert!(matches!(
        applied.ingestions.as_slice(),
        [Ingestion::AppliedNotStored(_)]
    ));
}

#[test]
fn an_acl_retraction_is_spread_over_ticks_with_the_class_0_budget() {
    let config = EngineConfig::class_0();
    let budget = config
        .max_recalc_per_tick
        .expect("budget de classe 0")
        .get();
    let mut engine = Engine::new(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_with_grants(&[author(), other()], &[(author(), "c42/state")]),
        config,
        StaticPolicy::unsecured(),
    );
    let entities = [
        "/t1/c42/state/track/0001",
        "/t1/c42/state/track/0002",
        "/t1/c42/state/track/0003",
        "/t1/c42/state/track/0004",
        "/t1/c42/state/track/0005",
        "/t1/c42/state/track/0006",
        "/t1/c42/state/track/0007",
        "/t1/c42/state/track/0008",
        "/t1/c42/state/track/0009",
    ];
    for entity in entities {
        let _ = engine
            .handle(Event::Tick {
                now: NOW,
                monotonic: Millis(NOW.0),
            })
            .expect("tick");
        write_chain(&mut engine, entity, BASE + 100, BASE + 500);
    }
    let _ = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: Millis(NOW.0),
        })
        .expect("tick");
    let retraction = acl_retraction_op(&author(), "c42/state", BASE + 200, 2_000);
    let retracted = receive(&mut engine, &retraction, ADMIN_SEED);
    assert!(retracted.actions.is_empty(), "recalcul différé attendu");
    assert_eq!(engine.awaiting_recalc(), entities.len());

    let first = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: Millis(NOW.0),
        })
        .expect("premier tick");
    assert_eq!(first.actions.len(), budget);
    assert!(first.actions.iter().all(|action| {
        matches!(action, Action::Publish(update) if update.hlc == Hlc::from_raw(BASE + 100) && update.value == b"old")
    }));
    assert_eq!(engine.awaiting_recalc(), entities.len() - budget);

    let mut published: Vec<EntityName> = first
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Publish(update) => Some(update.entity.clone()),
            _ => None,
        })
        .collect();
    let mut turns = 0;
    while engine.awaiting_recalc() > 0 {
        let next = engine
            .handle(Event::Tick {
                now: NOW,
                monotonic: Millis(NOW.0),
            })
            .expect("tick suivant");
        for action in &next.actions {
            if let Action::Publish(update) = action {
                published.push(update.entity.clone());
            }
        }
        turns += 1;
        assert!(turns <= 2, "le recalcul ne se termine pas");
    }
    published.sort();
    let mut expected: Vec<EntityName> = entities.iter().map(|entity| name(entity)).collect();
    expected.sort();
    assert_eq!(published, expected);
    assert_eq!(engine.awaiting_recalc(), 0);
}

fn ask<S: Store, A: AccessPolicy, Q: Scheduler + Clone, C: CustodyPolicy>(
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
            .expect("tic");
        actions.extend(tick.actions);
        turns += 1;
        assert!(turns < 8, "les réponses attendues ne se vident pas");
    }
    actions
        .into_iter()
        .map(|action| match action {
            Action::Send { to, frame } => {
                assert_eq!(to, FROM);
                frame
            }
            other => panic!("réponse attendue, obtenu {other:?}"),
        })
        .collect()
}

fn served<A: AccessPolicy, Q: Scheduler + Clone, C: CustodyPolicy>(
    engine: &Engine<MemStore, Ed25519Signer, A, Q, C>,
    frames: &[Frame],
    entity: &str,
) -> Vec<Operation> {
    let observer = Observer {
        keys: vec![author(), other(), signer(ADMIN_SEED).public_key()],
        names: vec![name(entity)],
        store: engine.store(),
    };
    frames
        .iter()
        .flat_map(|frame| read_sent_all(frame, &observer))
        .map(|sent| sent.op().clone())
        .collect()
}

#[test]
fn the_relay_filter_no_longer_serves_writes_revoked_by_an_acl_retraction() {
    let mut engine = registry_engine(&[(author(), "c42/state")]);
    open_link(&mut engine, FROM);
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
        BASE + 500,
        vec![old_id],
        b"new".to_vec(),
    );
    let new_id = inserted_id(&receive(&mut engine, &new, AUTHOR_SEED));
    let retraction = acl_retraction_op(&author(), "c42/state", BASE + 200, 2_000);
    assert!(matches!(
        receive(&mut engine, &retraction, ADMIN_SEED)
            .ingestions
            .as_slice(),
        [Ingestion::Inserted(_)]
    ));

    let request = ParentsRequest::new(vec![old_id.prefix(), new_id.prefix()], Vec::new())
        .expect("demande valide");
    let frames = ask(&mut engine, &request);
    assert_eq!(served(&engine, &frames, STATE_A), vec![old]);
}

#[test]
fn a_name_request_does_not_serve_a_write_revoked_by_an_acl_retraction() {
    let mut engine = registry_engine(&[(author(), "c42/state")]);
    open_link(&mut engine, FROM);
    let op = state_at(
        AUTHOR_SEED,
        STATE_A,
        BASE + 500,
        Vec::new(),
        b"new".to_vec(),
    );
    assert!(matches!(
        receive(&mut engine, &op, AUTHOR_SEED).ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    let request = ParentsRequest::new(Vec::new(), vec![name_short_id(&name(STATE_A))])
        .expect("demande valide");
    let frames = ask(&mut engine, &request);
    let [frame] = frames.as_slice() else {
        panic!("un indice attendu, obtenu {frames:?}");
    };
    assert!(matches!(decode_frame(frame), Ok(FrameBody::NameHint(_))));

    let retraction = acl_retraction_op(&author(), "c42/state", BASE + 200, 2_000);
    assert!(matches!(
        receive(&mut engine, &retraction, ADMIN_SEED)
            .ingestions
            .as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert!(ask(&mut engine, &request).is_empty());
}

#[test]
fn without_acl_retraction_both_writes_are_served_under_the_allow_all_policy() {
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[author()]),
        crate::support::quiet_config(),
        StaticPolicy::unsecured(),
        mx_ports::AllowAll,
    );
    open_link(&mut engine, FROM);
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
        BASE + 500,
        vec![old_id],
        b"new".to_vec(),
    );
    let new_id = inserted_id(&receive(&mut engine, &new, AUTHOR_SEED));
    let request = ParentsRequest::new(vec![old_id.prefix(), new_id.prefix()], Vec::new())
        .expect("demande valide");
    let frames = ask(&mut engine, &request);
    assert_eq!(served(&engine, &frames, STATE_A), vec![old, new]);
}

fn two_admin_registry(
    admin1: PublicKey,
    admin2: PublicKey,
    targets: &[PublicKey],
    prefix: &str,
) -> Registry {
    let mut registry = Registry::new("t1", [admin1, admin2]).expect("théâtre valide");
    for target in targets {
        registry
            .admit(&verified(
                &enrolment_op_by(ADMIN_SEED, target, 1_000),
                ADMIN_SEED,
            ))
            .expect("enrôlement valide");
        registry
            .admit(&verified(
                &acl_grant_op_by(ADMIN_SEED, target, prefix, 1_000),
                ADMIN_SEED,
            ))
            .expect("octroi ACL valide");
    }
    registry
}

#[test]
fn an_administration_key_revocation_recomputes_the_targets_it_had_authorized() {
    let admin1 = signer(ADMIN_SEED).public_key();
    let admin2 = signer(SECOND_ADMIN_SEED).public_key();
    let registry = || two_admin_registry(admin1, admin2, &[author()], "c42/obs");
    let obs = obs_at(AUTHOR_SEED, OBS_A, BASE + 100, vec![1]);
    let revocation = revocation_op_by(SECOND_ADMIN_SEED, &admin1, 0, 2_000, Vec::new());

    let mut forward = Engine::new(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry(),
        crate::support::quiet_config(),
        StaticPolicy::unsecured(),
    );
    let written = receive(&mut forward, &obs, AUTHOR_SEED);
    assert_eq!(written.actions, vec![update(OBS_A, BASE + 100, &[1])]);
    let retracted = receive(&mut forward, &revocation, SECOND_ADMIN_SEED);
    assert_eq!(retracted.actions, vec![Action::Retract(name(OBS_A))]);
    assert_eq!(forward.awaiting_recalc(), 0);

    let mut backward = Engine::new(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry(),
        crate::support::quiet_config(),
        StaticPolicy::unsecured(),
    );
    let revoked = receive(&mut backward, &revocation, SECOND_ADMIN_SEED);
    assert!(revoked.actions.is_empty());
    let refused = receive(&mut backward, &obs, AUTHOR_SEED);
    assert_eq!(
        refused.ingestions,
        vec![Ingestion::Refused(Refusal::Unauthorized {
            author: author(),
            hlc: Hlc::from_raw(BASE + 100),
        })]
    );
    assert!(refused.actions.is_empty());
}

#[test]
fn an_administration_key_revocation_defers_recalc_of_every_affected_target() {
    let admin1 = signer(ADMIN_SEED).public_key();
    let admin2 = signer(SECOND_ADMIN_SEED).public_key();
    let mut config = crate::support::quiet_config();
    config.max_recalc_per_tick = Some(NonZeroUsize::new(1).expect("budget non nul"));
    let mut engine = Engine::new(
        MemStore::new(),
        signer(RECEIVER_SEED),
        two_admin_registry(admin1, admin2, &[author(), other()], "c42/obs"),
        config,
        StaticPolicy::unsecured(),
    );
    let obs_author = obs_at(AUTHOR_SEED, OBS_A, BASE + 100, vec![1]);
    let obs_other = obs_at(OTHER_SEED, OBS_OTHER, BASE + 100, vec![2]);
    assert_eq!(
        receive(&mut engine, &obs_author, AUTHOR_SEED).actions,
        vec![update(OBS_A, BASE + 100, &[1])]
    );
    assert_eq!(
        receive(&mut engine, &obs_other, OTHER_SEED).actions,
        vec![update(OBS_OTHER, BASE + 100, &[2])]
    );
    let revocation = revocation_op_by(SECOND_ADMIN_SEED, &admin1, 0, 2_000, Vec::new());
    let retracted = receive(&mut engine, &revocation, SECOND_ADMIN_SEED);
    assert!(retracted.actions.is_empty(), "recalcul différé attendu");
    assert_eq!(engine.awaiting_recalc(), 2);

    let first = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: Millis(NOW.0),
        })
        .expect("premier tick");
    let second = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: Millis(NOW.0),
        })
        .expect("second tick");
    assert_eq!(first.actions.len(), 1);
    assert_eq!(second.actions.len(), 1);
    assert_eq!(engine.awaiting_recalc(), 0);
    let mut retracted: Vec<EntityName> = first
        .actions
        .iter()
        .chain(&second.actions)
        .filter_map(|action| match action {
            Action::Retract(entity) => Some(entity.clone()),
            _ => None,
        })
        .collect();
    retracted.sort();
    let mut expected = vec![name(OBS_A), name(OBS_OTHER)];
    expected.sort();
    assert_eq!(retracted, expected);
}

#[test]
fn a_custody_retransmission_does_not_resent_an_operation_revoked_by_acl() {
    let policy = StaticPolicy::with_retransmit(
        author(),
        [guardian_key()],
        GuardFactor::new(1),
        RetransmitConfig::new(Millis(1_000), Millis(4_000), RetransmitSeed(7)),
    )
    .expect("politique de garde valide");
    let mut engine = Engine::new(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry_with_grants(&[author(), guardian_key()], &[(author(), "c42/state")]),
        crate::support::quiet_config(),
        policy,
    );
    open_link_at(&mut engine, FROM, NodeId(guardian_key().0), NOW);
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

    let retraction = acl_retraction_op(&author(), "c42/state", 0, 2_000);
    let _ = receive_as(
        &mut engine,
        ADMIN_LINK,
        NodeId([0; 32]),
        &retraction,
        ADMIN_SEED,
        NOW,
    );

    let at = UnixMillis(NOW.0 + 2_000);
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
        "aucune réémission de garde attendue, {} trame(s)",
        sent.len()
    );
}

#[test]
fn an_acl_retraction_does_not_trigger_recalc_under_an_explicit_access_policy() {
    let mut config = crate::support::quiet_config();
    config.max_recalc_per_tick = Some(NonZeroUsize::new(1).expect("budget non nul"));
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry_enrolling(&[author()]),
        config,
        StaticPolicy::unsecured(),
        mx_ports::AllowAll,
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
        .expect("écriture locale");
    assert!(matches!(
        written.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    let retraction = acl_retraction_op(&author(), "c42/state", 0, 2_000);
    let output = receive(&mut engine, &retraction, ADMIN_SEED);
    assert!(output.actions.is_empty());
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn under_an_explicit_policy_an_administration_key_revocation_still_recomputes_the_target() {
    let admin1 = signer(ADMIN_SEED).public_key();
    let admin2 = signer(SECOND_ADMIN_SEED).public_key();
    let mut registry = Registry::new("t1", [admin1, admin2]).expect("théâtre valide");
    registry
        .admit(&verified(
            &enrolment_op_by(ADMIN_SEED, &author(), 1_000),
            ADMIN_SEED,
        ))
        .expect("enrôlement valide");
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(AUTHOR_SEED),
        registry,
        crate::support::quiet_config(),
        StaticPolicy::unsecured(),
        mx_ports::AllowAll,
    );
    let written = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(OBS_A),
                priority: Priority::Routine,
                payload: vec![1],
            },
            now: NOW,
        })
        .expect("écriture locale sous AllowAll");
    assert_eq!(written.actions, vec![update(OBS_A, BASE, &[1])]);
    let revocation = revocation_op_by(SECOND_ADMIN_SEED, &admin1, 0, 2_000, Vec::new());
    let retracted = receive(&mut engine, &revocation, SECOND_ADMIN_SEED);
    assert_eq!(retracted.actions, vec![Action::Retract(name(OBS_A))]);
    assert_eq!(engine.awaiting_recalc(), 0);
}
