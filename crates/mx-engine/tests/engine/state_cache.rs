use std::num::NonZeroUsize;

use mx_core::{Priority, UnixMillis};
use mx_crdt::Mutation;
use mx_crypto::Ed25519Signer;
use mx_engine::{encode_envelope_frame, Engine, EngineConfig, Event, LinkId, Output};
use mx_ports::{LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    name, obs_at, registry_enrolling, revocation_op, sealed, set, signer, state_at, ADMIN_SEED,
    REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer>;

const REGISTER: &str = "/t1/c42/state/track/7f3a";
const SET: &str = "/t1/c42/state/set-tags/7f3a";
const MAP: &str = "/t1/c42/state/map-attrs/7f3a";
const OBS: &str = "/t1/c42/obs/track/7f3a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn node(capacity: Option<usize>) -> TestEngine {
    let mut config = EngineConfig::default();
    config.state_cache_capacity = capacity.and_then(NonZeroUsize::new);
    Engine::new(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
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
            now: NOW,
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
                from: LinkId(7),
                frame: frame.clone(),
                now: NOW,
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

#[test]
fn an_obs_applied_but_not_stored_survives_the_eviction_of_its_entity() {
    let run = |capacity: Option<usize>| {
        let keys = [
            signer(REFERENCE_SEED).public_key(),
            signer(OTHER_SEED).public_key(),
        ];
        let mut config = EngineConfig::default();
        config.state_cache_capacity = capacity.and_then(NonZeroUsize::new);
        let mut engine = Engine::new(
            MemStore::new(),
            signer([0x09; 32]),
            registry_enrolling(&keys),
            config,
        );
        let mut receive = |op: &mx_core::Operation, seed: [u8; 32]| {
            let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
            engine
                .handle(Event::FrameReceived {
                    from: LinkId(7),
                    frame,
                    now: NOW,
                })
                .expect("réception")
        };
        let revoked_obs = obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC + 300, vec![0xa0]);
        let older_b = obs_at(OTHER_SEED, OBS, REFERENCE_HLC + 200, vec![0xb0]);
        let oldest_c = obs_at(OTHER_SEED, OBS, REFERENCE_HLC + 100, vec![0xc0]);
        let elsewhere = state_at(
            OTHER_SEED,
            REGISTER,
            REFERENCE_HLC + 50,
            vec![],
            b"x".to_vec(),
        );
        let target = signer(REFERENCE_SEED).public_key();
        let revocation = revocation_op(&target, 0, 2_000, Vec::new());
        receive(&revoked_obs, REFERENCE_SEED);
        receive(&revocation, ADMIN_SEED);
        let b = receive(&older_b, OTHER_SEED);
        receive(&elsewhere, OTHER_SEED);
        let c = receive(&oldest_c, OTHER_SEED);
        (b, c)
    };
    let (unbounded_b, unbounded_c) = run(None);
    assert!(matches!(
        unbounded_b.ingestions.as_slice(),
        [mx_engine::Ingestion::AppliedNotStored(_)]
    ));
    let (bounded_b, bounded_c) = run(Some(1));
    assert_eq!(bounded_b, unbounded_b);
    assert_eq!(bounded_c, unbounded_c);
    assert!(!bounded_c
        .actions
        .iter()
        .any(|action| matches!(action, mx_engine::Action::Publish(_))));
}
