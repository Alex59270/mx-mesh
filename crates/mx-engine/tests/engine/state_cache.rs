use mx_ports::AllowAll;
use std::num::NonZeroUsize;

use mx_core::{Hlc, Priority, PublicKey, UnixMillis};
use mx_crdt::Mutation;
use mx_crypto::Ed25519Signer;
use mx_engine::{encode_envelope_frame, Action, Engine, EngineConfig, Event, LinkId, Output};
use mx_ports::{EntityUpdate, LocalWrite, Signer, Store};
use mx_registry::Registry;
use mx_store_mem::MemStore;

use crate::support::{
    acl_retraction_op, enrolment_op_by, host, name, obs_at, registry_enrolling,
    registry_with_grants, revocation_op, revocation_op_by, sealed, set, signer, state_at, verified,
    ADMIN_SEED, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

/// Moteur à la politique d'accès du registre : un retrait ACL y exclut une `obs` sans rien
/// enlever du journal.
type AclEngine = Engine<MemStore, Ed25519Signer>;

/// Registre où chacun de `keys` est autorisé à écrire dans `c42`.
fn granted(keys: &[PublicKey]) -> Registry {
    let grants: Vec<_> = keys
        .iter()
        .flat_map(|key| [(*key, "c42/obs"), (*key, "c42/state")])
        .collect();
    registry_with_grants(keys, &grants)
}

const REGISTER: &str = "/t1/c42/state/track/7f3a";
const SET: &str = "/t1/c42/state/set-tags/7f3a";
const MAP: &str = "/t1/c42/state/map-attrs/7f3a";
const OBS: &str = "/t1/c42/obs/track/7f3a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn node(capacity: Option<usize>) -> TestEngine {
    let mut config = EngineConfig::default();
    config.state_cache_capacity = capacity.and_then(NonZeroUsize::new);
    Engine::with_access(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn write(engine: &mut TestEngine, entity: &str, payload: Vec<u8>) -> Output {
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority: Priority::Routine,
                payload,
            },
            now: host(NOW),
        })
        .expect("écriture")
}

fn script() -> Vec<(&'static str, Vec<u8>)> {
    let add = |element: &[u8]| Mutation::Add(element.to_vec()).encode().expect("encodable");
    let remove = |element: &[u8]| {
        Mutation::Remove(element.to_vec())
            .encode()
            .expect("encodable")
    };
    let put = |value: &[u8]| {
        Mutation::Put {
            key: b"k".to_vec(),
            value: value.to_vec(),
        }
        .encode()
        .expect("encodable")
    };
    vec![
        (REGISTER, set(b"a")),
        (SET, add(b"x")),
        (OBS, vec![0x01; 8]),
        (MAP, put(b"m")),
        (SET, add(b"y")),
        (REGISTER, set(b"b")),
        (SET, remove(b"x")),
        (OBS, vec![0x02; 8]),
        (REGISTER, set(b"c")),
        (MAP, put(b"n")),
        (SET, add(b"x")),
    ]
}

#[test]
fn a_cache_of_one_entity_publishes_the_same_states_as_an_unbounded_cache() {
    let mut bounded = node(Some(1));
    let mut unbounded = node(None);
    for (entity, payload) in script() {
        let small = write(&mut bounded, entity, payload.clone());
        let large = write(&mut unbounded, entity, payload);
        assert_eq!(small, large, "écriture sur {entity}");
    }
}

#[test]
fn the_number_of_cached_entities_never_exceeds_the_bound() {
    let mut bounded = node(Some(2));
    let mut unbounded = node(None);
    for (entity, payload) in script() {
        write(&mut bounded, entity, payload.clone());
        write(&mut unbounded, entity, payload);
        assert!(bounded.cached_states() <= 2);
    }
    assert_eq!(bounded.cached_states(), 2);
    assert_eq!(unbounded.cached_states(), 4);
}

#[test]
fn revoking_an_author_does_not_load_all_their_entities_into_a_bounded_cache() {
    let mut bounded = node(Some(1));
    let mut unbounded = node(None);
    for (entity, payload) in script() {
        write(&mut bounded, entity, payload.clone());
        write(&mut unbounded, entity, payload);
    }
    let target = signer(REFERENCE_SEED).public_key();
    let revocation = revocation_op(&target, 0, 2_000, Vec::new());
    let frame = encode_envelope_frame(&sealed(&revocation, ADMIN_SEED), 400).expect("tient");
    let receive = |engine: &mut TestEngine| {
        engine
            .handle(Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: LinkId(7),
                frame: frame.clone(),
                now: host(NOW),
            })
            .expect("réception")
    };
    let small = receive(&mut bounded);
    let large = receive(&mut unbounded);
    assert_eq!(small, large);
    assert!(!small.actions.is_empty());
    assert!(bounded.cached_states() <= 1);
}

const OTHER_SEED: [u8; 32] = [0x0c; 32];

enum Step {
    Obs(u64),
    Elsewhere,
    Revoke(u64),
}

/// Rejoue `steps` sur un moteur dont `OBS` porte une `obs` à `REFERENCE_HLC + 300`, que les pas
/// `Revoke` excluent par un retrait ACL à leur horizon.
fn replay_obs(capacity: Option<usize>, steps: &[Step]) -> Vec<Output> {
    let keys = [
        signer(REFERENCE_SEED).public_key(),
        signer(OTHER_SEED).public_key(),
    ];
    let mut config = EngineConfig::default();
    config.state_cache_capacity = capacity.and_then(NonZeroUsize::new);
    let mut engine = Engine::new(
        MemStore::new(),
        signer([0x09; 32]),
        granted(&keys),
        config,
        mx_custody::StaticPolicy::unsecured(),
    );
    let mut receive = |op: &mx_core::Operation, seed: [u8; 32]| {
        let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
        engine
            .handle(Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: LinkId(7),
                frame,
                now: host(NOW),
            })
            .expect("réception")
    };
    let target = signer(REFERENCE_SEED).public_key();
    let revoked = obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC + 300, vec![0xa0]);
    receive(&revoked, REFERENCE_SEED);
    let mut outputs = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let index = u64::try_from(index).expect("petit");
        outputs.push(match step {
            Step::Obs(offset) => {
                let op = obs_at(OTHER_SEED, OBS, REFERENCE_HLC + offset, vec![0xb0]);
                receive(&op, OTHER_SEED)
            }
            Step::Elsewhere => {
                let op = state_at(
                    OTHER_SEED,
                    REGISTER,
                    REFERENCE_HLC + 50,
                    vec![],
                    b"x".to_vec(),
                );
                receive(&op, OTHER_SEED)
            }
            Step::Revoke(horizon) => {
                let horizon = if *horizon == 0 {
                    0
                } else {
                    REFERENCE_HLC + horizon
                };
                let op = acl_retraction_op(&target, "c42/obs", horizon, 2_000 + index);
                receive(&op, ADMIN_SEED)
            }
        });
    }
    outputs
}

fn published(output: &Output) -> bool {
    output
        .actions
        .iter()
        .any(|action| matches!(action, Action::Publish(_)))
}

#[test]
fn an_obs_applied_but_not_stored_survives_the_eviction_of_its_entity() {
    let steps = [
        Step::Revoke(0),
        Step::Obs(200),
        Step::Elsewhere,
        Step::Obs(100),
    ];
    let unbounded = replay_obs(None, &steps);
    assert!(matches!(
        unbounded[1].ingestions.as_slice(),
        [mx_engine::Ingestion::AppliedNotStored(_)]
    ));
    let bounded = replay_obs(Some(1), &steps);
    assert_eq!(bounded, unbounded);
    assert!(!published(&bounded[3]));
}

/// Retirée par une révocation, l'`obs` la plus récente quitte le journal : l'`obs` plus ancienne y
/// est rangée, et l'entité rechargée après éviction en repart.
#[test]
fn an_older_obs_stored_after_a_revocation_survives_the_eviction_of_its_entity() {
    let keys = [
        signer(REFERENCE_SEED).public_key(),
        signer(OTHER_SEED).public_key(),
    ];
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&keys),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let mut receive = |op: &mx_core::Operation, seed: [u8; 32]| {
        let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
        engine
            .handle(Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: LinkId(7),
                frame,
                now: host(NOW),
            })
            .expect("réception")
    };
    let newer = obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC + 300, vec![0xa0]);
    receive(&newer, REFERENCE_SEED);
    receive(&revocation_op(&keys[0], 0, 2_000, Vec::new()), ADMIN_SEED);
    let older = obs_at(OTHER_SEED, OBS, REFERENCE_HLC + 200, vec![0xb0]);
    assert!(matches!(
        receive(&older, OTHER_SEED).ingestions.as_slice(),
        [mx_engine::Ingestion::Inserted(_)]
    ));
    let elsewhere = state_at(
        OTHER_SEED,
        REGISTER,
        REFERENCE_HLC + 50,
        vec![],
        b"x".to_vec(),
    );
    receive(&elsewhere, OTHER_SEED);
    let oldest = obs_at(OTHER_SEED, OBS, REFERENCE_HLC + 100, vec![0xb1]);
    assert!(!published(&receive(&oldest, OTHER_SEED)));
}

#[test]
fn only_the_obs_that_changed_the_state_is_kept_for_the_reload() {
    let steps = [
        Step::Revoke(0),
        Step::Obs(100),
        Step::Obs(200),
        Step::Elsewhere,
        Step::Obs(150),
    ];
    let bounded = replay_obs(Some(1), &steps);
    assert_eq!(bounded, replay_obs(None, &steps));
    assert!(!published(&bounded[4]));

    let steps = [
        Step::Revoke(0),
        Step::Obs(200),
        Step::Obs(100),
        Step::Elsewhere,
        Step::Obs(150),
    ];
    let bounded = replay_obs(Some(1), &steps);
    assert_eq!(bounded, replay_obs(None, &steps));
    assert!(!published(&bounded[4]));
}

#[test]
fn a_recomputed_obs_entity_preserves_the_kept_obs_of_another_author() {
    let steps = [
        Step::Revoke(250),
        Step::Obs(200),
        Step::Revoke(0),
        Step::Elsewhere,
        Step::Obs(150),
    ];
    let bounded = replay_obs(Some(1), &steps);
    assert_eq!(bounded, replay_obs(None, &steps));
    assert!(!published(&bounded[4]));
}

const ADMIN2_SEED: [u8; 32] = [0xa2; 32];

#[test]
fn evicted_entity_re_enrolled_by_second_admin_emits_publish() {
    let admin1 = signer(ADMIN_SEED).public_key();
    let admin2 = signer(ADMIN2_SEED).public_key();
    let writer_key = signer(REFERENCE_SEED).public_key();
    let other_key = signer(OTHER_SEED).public_key();

    let mut registry = Registry::new("t1", [admin1, admin2]).expect("théâtre valide");
    registry
        .admit(&verified(
            &enrolment_op_by(ADMIN_SEED, &writer_key, 1_000),
            ADMIN_SEED,
        ))
        .expect("enrôlement writer");
    registry
        .admit(&verified(
            &enrolment_op_by(ADMIN2_SEED, &other_key, 1_001),
            ADMIN2_SEED,
        ))
        .expect("enrôlement other");

    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        registry,
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let mut receive = |op: &mx_core::Operation, seed: [u8; 32]| {
        let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
        engine
            .handle(Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: LinkId(7),
                frame,
                now: host(NOW),
            })
            .expect("réception")
    };

    let v1 = state_at(
        REFERENCE_SEED,
        REGISTER,
        REFERENCE_HLC + 100,
        Vec::new(),
        b"v1".to_vec(),
    );
    let v1_out = receive(&v1, REFERENCE_SEED);
    let v1_id = match v1_out.ingestions.as_slice() {
        [mx_engine::Ingestion::Inserted(id)] => *id,
        other => panic!("insertion attendue, obtenu {other:?}"),
    };
    let other_register = "/t1/c42/state/track/9999";
    let evict = state_at(
        OTHER_SEED,
        other_register,
        REFERENCE_HLC + 110,
        Vec::new(),
        b"evict".to_vec(),
    );
    let evict_out = receive(&evict, OTHER_SEED);
    assert!(matches!(
        evict_out.ingestions.as_slice(),
        [mx_engine::Ingestion::Inserted(_)]
    ));
    let evict_id = match evict_out.ingestions.as_slice() {
        [mx_engine::Ingestion::Inserted(id)] => *id,
        other => panic!("insertion attendue, obtenu {other:?}"),
    };

    let revoke_admin1 = revocation_op_by(ADMIN2_SEED, &admin1, 0, 2_000, Vec::new());
    let retracted = receive(&revoke_admin1, ADMIN2_SEED);
    assert_eq!(retracted.actions, vec![Action::Retract(name(REGISTER))]);

    let reenrol = enrolment_op_by(ADMIN2_SEED, &writer_key, 2_001);
    let republished = receive(&reenrol, ADMIN2_SEED);
    assert_eq!(
        republished.actions,
        vec![Action::Publish(EntityUpdate {
            entity: name(REGISTER),
            hlc: Hlc::from_raw(REFERENCE_HLC + 100),
            value: b"v1".to_vec(),
        })]
    );

    // 2e révocation hors cache : descente d'horizon puis retrait total.
    let v2 = state_at(
        REFERENCE_SEED,
        REGISTER,
        REFERENCE_HLC + 500,
        vec![v1_id],
        b"v2".to_vec(),
    );
    receive(&v2, REFERENCE_SEED);
    let evict2 = state_at(
        OTHER_SEED,
        other_register,
        REFERENCE_HLC + 510,
        vec![evict_id],
        b"evict2".to_vec(),
    );
    let evict2_out = receive(&evict2, OTHER_SEED);
    assert!(matches!(
        evict2_out.ingestions.as_slice(),
        [mx_engine::Ingestion::Inserted(_)]
    ));

    let revoke_writer_mid = revocation_op_by(
        ADMIN2_SEED,
        &writer_key,
        REFERENCE_HLC + 200,
        2_002,
        Vec::new(),
    );
    let mid = receive(&revoke_writer_mid, ADMIN2_SEED);
    assert_eq!(
        mid.actions,
        vec![Action::Publish(EntityUpdate {
            entity: name(REGISTER),
            hlc: Hlc::from_raw(REFERENCE_HLC + 100),
            value: b"v1".to_vec(),
        })]
    );

    let revoke_writer_all = revocation_op_by(ADMIN2_SEED, &writer_key, 0, 2_003, Vec::new());
    let all = receive(&revoke_writer_all, ADMIN2_SEED);
    assert_eq!(all.actions, vec![Action::Retract(name(REGISTER))]);
}

#[test]
fn evicted_obs_reloaded_by_older_obs_then_revoked_emits_retract() {
    let steps = [Step::Elsewhere, Step::Obs(100), Step::Revoke(0)];
    let bounded = replay_obs(Some(1), &steps);
    let unbounded = replay_obs(None, &steps);
    assert_eq!(bounded[2].actions, vec![Action::Retract(name(OBS))]);
    assert_eq!(bounded, unbounded);
}

#[test]
fn unstored_obs_is_retracted_when_its_author_is_revoked_and_preserved_on_other_author_recalc() {
    for capacity in [None, Some(1)] {
        let keys = [
            signer(REFERENCE_SEED).public_key(),
            signer(OTHER_SEED).public_key(),
        ];
        let mut config = EngineConfig::default();
        config.state_cache_capacity = capacity.and_then(NonZeroUsize::new);
        let mut engine = Engine::new(
            MemStore::new(),
            signer([0x09; 32]),
            granted(&keys),
            config,
            mx_custody::StaticPolicy::unsecured(),
        );
        let mut receive = |op: &mx_core::Operation, seed: [u8; 32]| {
            let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
            engine
                .handle(Event::FrameReceived {
                    peer: mx_core::NodeId([0; 32]),
                    from: LinkId(7),
                    frame,
                    now: host(NOW),
                })
                .expect("réception")
        };

        let target = signer(REFERENCE_SEED).public_key();
        let other = signer(OTHER_SEED).public_key();
        receive(
            &obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC + 300, vec![0xa0]),
            REFERENCE_SEED,
        );
        let first_revoke = acl_retraction_op(&target, "c42/obs", REFERENCE_HLC + 250, 2_000);
        assert_eq!(
            receive(&first_revoke, ADMIN_SEED).actions,
            vec![Action::Retract(name(OBS))]
        );

        let kept = obs_at(OTHER_SEED, OBS, REFERENCE_HLC + 200, vec![0xb0]);
        let kept_out = receive(&kept, OTHER_SEED);
        assert!(matches!(
            kept_out.ingestions.as_slice(),
            [mx_engine::Ingestion::AppliedNotStored(_)]
        ));
        assert!(published(&kept_out));

        // Recalcul d'un autre auteur (target) : l'obs unstored de OTHER_SEED doit être préservée.
        let lower_revoke = acl_retraction_op(&target, "c42/obs", 0, 2_001);
        let other_recalc = receive(&lower_revoke, ADMIN_SEED);
        assert!(
            !other_recalc
                .actions
                .iter()
                .any(|action| matches!(action, Action::Retract(_))),
            "le recalcul d'un autre auteur ne doit pas rétracter l'obs unstored (cap={capacity:?})"
        );

        // Éviction éventuelle puis obs plus ancienne : ne doit pas écraser l'obs unstored préservée.
        receive(
            &state_at(
                OTHER_SEED,
                REGISTER,
                REFERENCE_HLC + 50,
                Vec::new(),
                b"x".to_vec(),
            ),
            OTHER_SEED,
        );
        let older = obs_at(OTHER_SEED, OBS, REFERENCE_HLC + 150, vec![0xb1]);
        assert!(
            !published(&receive(&older, OTHER_SEED)),
            "l'obs unstored +200 doit survivre au recalcul d'un autre auteur (cap={capacity:?})"
        );

        // Révocation de l'auteur de l'obs unstored : doit émettre Retract.
        let revoke_other = revocation_op(&other, 0, 2_002, Vec::new());
        let retracted = receive(&revoke_other, ADMIN_SEED);
        assert!(
            retracted.actions.contains(&Action::Retract(name(OBS))),
            "la révocation de l'auteur de l'obs unstored doit émettre Retract (cap={capacity:?}), obtenu {:?}",
            retracted.actions
        );
    }
}

const THIRD_SEED: [u8; 32] = [0x0d; 32];

#[test]
fn stored_received_obs_clears_previous_unstored_obs() {
    let keys = [
        signer(REFERENCE_SEED).public_key(),
        signer(OTHER_SEED).public_key(),
        signer(THIRD_SEED).public_key(),
    ];
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    let mut engine = Engine::new(
        MemStore::new(),
        signer([0x09; 32]),
        granted(&keys),
        config,
        mx_custody::StaticPolicy::unsecured(),
    );
    let mut receive = |op: &mx_core::Operation, seed: [u8; 32]| {
        let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
        engine
            .handle(Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: LinkId(7),
                frame,
                now: host(NOW),
            })
            .expect("réception")
    };

    let c_key = signer(REFERENCE_SEED).public_key();
    let b_key = signer(THIRD_SEED).public_key();

    // C écrit +300 puis perd son droit : son obs reste en tête du store.
    receive(
        &obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC + 300, vec![0xc0]),
        REFERENCE_SEED,
    );
    receive(&acl_retraction_op(&c_key, "c42/obs", 0, 2_000), ADMIN_SEED);

    // A écrit +200 : retenue dans unstored car +300 domine dans le store.
    let kept = receive(
        &obs_at(OTHER_SEED, OBS, REFERENCE_HLC + 200, vec![0xa0]),
        OTHER_SEED,
    );
    assert!(matches!(
        kept.ingestions.as_slice(),
        [mx_engine::Ingestion::AppliedNotStored(_)]
    ));

    // B écrit +400 par le réseau : stockée dans le store, doit purger l'obs unstored de A.
    let stored = receive(
        &obs_at(THIRD_SEED, OBS, REFERENCE_HLC + 400, vec![0xb0]),
        THIRD_SEED,
    );
    assert!(matches!(
        stored.ingestions.as_slice(),
        [mx_engine::Ingestion::Inserted(_)]
    ));

    // Éviction du cache LRU puis révocation de B : A ne doit pas réapparaître.
    receive(
        &state_at(
            OTHER_SEED,
            REGISTER,
            REFERENCE_HLC + 50,
            Vec::new(),
            b"evict".to_vec(),
        ),
        OTHER_SEED,
    );
    let revoked_b = receive(&revocation_op(&b_key, 0, 2_001, Vec::new()), ADMIN_SEED);
    assert_eq!(revoked_b.actions, vec![Action::Retract(name(OBS))]);
}

#[test]
fn stored_local_obs_clears_previous_unstored_obs() {
    let keys = [
        signer(REFERENCE_SEED).public_key(),
        signer(OTHER_SEED).public_key(),
        signer(THIRD_SEED).public_key(),
    ];
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    let mut engine = Engine::new(
        MemStore::new(),
        signer(THIRD_SEED),
        granted(&keys),
        config,
        mx_custody::StaticPolicy::unsecured(),
    );
    let receive = |engine: &mut AclEngine, op: &mx_core::Operation, seed: [u8; 32]| {
        let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
        engine
            .handle(Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: LinkId(7),
                frame,
                now: host(NOW),
            })
            .expect("réception")
    };

    let c_key = signer(REFERENCE_SEED).public_key();
    let b_key = signer(THIRD_SEED).public_key();

    // C écrit +300 puis perd son droit.
    receive(
        &mut engine,
        &obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC + 300, vec![0xc0]),
        REFERENCE_SEED,
    );
    receive(
        &mut engine,
        &acl_retraction_op(&c_key, "c42/obs", 0, 2_000),
        ADMIN_SEED,
    );

    // A écrit +200 : retenue dans unstored.
    let kept = receive(
        &mut engine,
        &obs_at(OTHER_SEED, OBS, REFERENCE_HLC + 200, vec![0xa0]),
        OTHER_SEED,
    );
    assert!(matches!(
        kept.ingestions.as_slice(),
        [mx_engine::Ingestion::AppliedNotStored(_)]
    ));

    // B (local) écrit une obs plus récente via LocalWrite : stockée, doit purger unstored de A.
    let local_out = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(OBS),
                priority: Priority::Routine,
                payload: vec![0xb0],
            },
            now: host(UnixMillis(NOW.0 + 10)),
        })
        .expect("écriture locale");
    assert!(matches!(
        local_out.ingestions.as_slice(),
        [mx_engine::Ingestion::Inserted(_)]
    ));

    // Éviction du cache LRU puis révocation de B : A ne doit pas réapparaître.
    receive(
        &mut engine,
        &state_at(
            OTHER_SEED,
            REGISTER,
            REFERENCE_HLC + 50,
            Vec::new(),
            b"evict".to_vec(),
        ),
        OTHER_SEED,
    );
    let revoked_b = receive(
        &mut engine,
        &revocation_op(&b_key, 0, 2_001, Vec::new()),
        ADMIN_SEED,
    );
    assert_eq!(revoked_b.actions, vec![Action::Retract(name(OBS))]);
}

#[test]
fn evicted_entity_noop_revocation_and_second_total_revocation_emit_no_spurious_actions() {
    let run = |capacity: Option<usize>| {
        let keys = [
            signer(REFERENCE_SEED).public_key(),
            signer(OTHER_SEED).public_key(),
        ];
        let mut config = EngineConfig::default();
        config.state_cache_capacity = capacity.and_then(NonZeroUsize::new);
        let mut engine = Engine::with_access(
            MemStore::new(),
            signer([0x09; 32]),
            registry_enrolling(&keys),
            config,
            mx_custody::StaticPolicy::unsecured(),
            AllowAll,
        );
        let mut receive = |op: &mx_core::Operation, seed: [u8; 32]| {
            let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
            engine
                .handle(Event::FrameReceived {
                    peer: mx_core::NodeId([0; 32]),
                    from: LinkId(7),
                    frame,
                    now: host(NOW),
                })
                .expect("réception")
        };

        let target = signer(REFERENCE_SEED).public_key();
        receive(
            &state_at(
                REFERENCE_SEED,
                REGISTER,
                REFERENCE_HLC + 100,
                Vec::new(),
                b"v1".to_vec(),
            ),
            REFERENCE_SEED,
        );
        // Éviction de REGISTER du cache LRU.
        receive(
            &state_at(
                OTHER_SEED,
                "/t1/c42/state/track/9999",
                REFERENCE_HLC + 110,
                Vec::new(),
                b"evict".to_vec(),
            ),
            OTHER_SEED,
        );

        // Révocation d'horizon postérieur à toutes les écritures : sans effet, pas de Publish.
        let noop = receive(
            &revocation_op(&target, REFERENCE_HLC + 500, 2_000, Vec::new()),
            ADMIN_SEED,
        );
        // 1re révocation totale : émet Retract.
        let first_total = receive(&revocation_op(&target, 0, 2_001, Vec::new()), ADMIN_SEED);
        // 2e révocation totale (autre HLC) : déjà rétractée, pas de Retract parasite.
        let second_total = receive(&revocation_op(&target, 0, 2_002, Vec::new()), ADMIN_SEED);
        (noop, first_total, second_total)
    };

    let (noop_bounded, first_bounded, second_bounded) = run(Some(1));
    let (noop_unbounded, first_unbounded, second_unbounded) = run(None);

    assert_eq!(noop_bounded.actions, Vec::new());
    assert_eq!(noop_bounded, noop_unbounded);
    assert_eq!(first_bounded.actions, vec![Action::Retract(name(REGISTER))]);
    assert_eq!(first_bounded, first_unbounded);
    assert_eq!(second_bounded.actions, Vec::new());
    assert_eq!(second_bounded, second_unbounded);
}

#[test]
fn after_a_restart_an_ineffective_revocation_republishes_unchanged_entities() {
    // (capacité, entités au journal, `Publish` à la 2e révocation sans effet)
    for (capacity, count, second_count) in [
        (None, 3, 0),
        (Some(8), 3, 0),
        (Some(1), 4, 0),
        (Some(1), 5, 5),
    ] {
        let mut store = MemStore::new();
        let mut expected = Vec::new();
        for index in 0..count {
            let entity = format!("/t1/c42/state/track/{index:04}");
            let hlc = REFERENCE_HLC + 100 + index;
            let value = vec![u8::try_from(index).expect("petit")];
            let op = state_at(REFERENCE_SEED, &entity, hlc, Vec::new(), value.clone());
            store
                .insert(verified(&op, REFERENCE_SEED))
                .expect("insertion");
            expected.push(Action::Publish(EntityUpdate {
                entity: name(&entity),
                hlc: Hlc::from_raw(hlc),
                value,
            }));
        }
        let target = signer(REFERENCE_SEED).public_key();
        let mut config = EngineConfig::default();
        config.state_cache_capacity = capacity.and_then(NonZeroUsize::new);
        let mut engine = Engine::with_access(
            store,
            signer([0x09; 32]),
            registry_enrolling(&[target]),
            config,
            mx_custody::StaticPolicy::unsecured(),
            AllowAll,
        );
        // La republication du démarrage, avant les révocations.
        let booted = engine.handle(Event::Tick { now: host(NOW) }).expect("tick");
        assert_eq!(booted.actions, expected, "cap={capacity:?}, n={count}");
        let mut revoke = |horizon: u64, hlc: u64| {
            let op = revocation_op(&target, horizon, hlc, Vec::new());
            let frame = encode_envelope_frame(&sealed(&op, ADMIN_SEED), 400).expect("tient");
            engine
                .handle(Event::FrameReceived {
                    peer: mx_core::NodeId([0; 32]),
                    from: LinkId(7),
                    frame,
                    now: host(NOW),
                })
                .expect("réception")
                .actions
        };

        // Les deux horizons sont postérieurs à toutes les écritures : aucune valeur ne change.
        let first = revoke(REFERENCE_HLC + 500, 2_000);
        let second = revoke(REFERENCE_HLC + 400, 2_001);

        assert_eq!(first, expected, "cap={capacity:?}, n={count}");
        assert_eq!(
            second,
            expected[..second_count],
            "cap={capacity:?}, n={count}"
        );
    }
}

#[test]
fn an_unbounded_cache_still_emits_real_changes_after_an_ineffective_revocation() {
    let admin1 = signer(ADMIN_SEED).public_key();
    let admin2 = signer(ADMIN2_SEED).public_key();
    let writer = signer(REFERENCE_SEED).public_key();
    let mut registry = Registry::new("t1", [admin1, admin2]).expect("théâtre valide");
    registry
        .admit(&verified(
            &enrolment_op_by(ADMIN_SEED, &writer, 1_000),
            ADMIN_SEED,
        ))
        .expect("enrôlement writer");

    let mut store = MemStore::new();
    let op = state_at(
        REFERENCE_SEED,
        REGISTER,
        REFERENCE_HLC + 100,
        Vec::new(),
        b"v1".to_vec(),
    );
    store
        .insert(verified(&op, REFERENCE_SEED))
        .expect("insertion");
    let mut engine = Engine::with_access(
        store,
        signer([0x09; 32]),
        registry,
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    // La republication du démarrage, avant les révocations.
    let booted = engine.handle(Event::Tick { now: host(NOW) }).expect("tick");
    assert_eq!(booted.actions.len(), 1);
    let mut receive = |op: &mx_core::Operation| {
        let frame = encode_envelope_frame(&sealed(op, ADMIN2_SEED), 400).expect("tient");
        engine
            .handle(Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: LinkId(7),
                frame,
                now: host(NOW),
            })
            .expect("réception")
            .actions
    };
    let publish = vec![Action::Publish(EntityUpdate {
        entity: name(REGISTER),
        hlc: Hlc::from_raw(REFERENCE_HLC + 100),
        value: b"v1".to_vec(),
    })];

    let noop = |horizon: u64, hlc: u64| {
        revocation_op_by(
            ADMIN2_SEED,
            &writer,
            REFERENCE_HLC + horizon,
            hlc,
            Vec::new(),
        )
    };
    assert_eq!(receive(&noop(500, 2_000)), publish);
    assert_eq!(receive(&noop(400, 2_001)), Vec::new());

    let revoke_admin1 = revocation_op_by(ADMIN2_SEED, &admin1, 0, 2_002, Vec::new());
    assert_eq!(
        receive(&revoke_admin1),
        vec![Action::Retract(name(REGISTER))]
    );
    assert_eq!(
        receive(&enrolment_op_by(ADMIN2_SEED, &writer, 2_003)),
        publish
    );
}

/// Stocker une `obs` plus ancienne n'efface pas l'`obs` non stockée : la valeur ne recule pas.
#[test]
fn an_older_stored_obs_keeps_a_newer_unstored_obs() {
    let seeds = [REFERENCE_SEED, OTHER_SEED, THIRD_SEED];
    let keys = seeds.map(|seed| signer(seed).public_key());
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    let mut engine = Engine::new(
        MemStore::new(),
        signer([0x09; 32]),
        granted(&keys),
        config,
        mx_custody::StaticPolicy::unsecured(),
    );
    let mut receive = |op: &mx_core::Operation, seed: [u8; 32]| {
        let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
        engine
            .handle(Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: LinkId(7),
                frame,
                now: host(NOW),
            })
            .expect("réception")
    };
    let obs = |seed, offset, value| obs_at(seed, OBS, REFERENCE_HLC + offset, vec![value]);
    receive(&obs(REFERENCE_SEED, 300, 0xc0), REFERENCE_SEED);
    let retraction = acl_retraction_op(&keys[0], "c42/obs", 0, 2_000);
    receive(&retraction, ADMIN_SEED);
    receive(&obs(OTHER_SEED, 200, 0xa0), OTHER_SEED);
    receive(&revocation_op(&keys[0], 0, 2_001, Vec::new()), ADMIN_SEED);
    receive(&obs(THIRD_SEED, 100, 0xb0), THIRD_SEED);
    let filler = state_at(OTHER_SEED, REGISTER, REFERENCE_HLC, vec![], vec![]);
    receive(&filler, OTHER_SEED);

    let between = receive(&obs(THIRD_SEED, 150, 0xb1), THIRD_SEED);
    assert!(between.actions.is_empty(), "obtenu {:?}", between.actions);
}
