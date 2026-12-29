//! Un moteur démarré sur un journal rempli redonne chaque valeur à l'hôte.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{EntityName, Hlc, Operation, Priority, PublicKey, UnixMillis};
use mx_crdt::Mutation;
use mx_crypto::Ed25519Signer;
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineConfig, EngineError, Event, LinkId, Output,
};
use mx_ports::{AllowAll, EntityUpdate, LocalWrite, Signer, Store};
use mx_registry::Registry;
use mx_store_mem::MemStore;
use proptest::prelude::*;

use crate::support::{
    acl_retraction_op, host, name, obs_at, registry_enrolling, registry_with_grants,
    revocation_op, sealed, set, signer, state_at, stored_ops, verified, FlakyStore, ADMIN_SEED,
    REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const REGISTER: &str = "/t1/c42/state/track/7f3a";
const SET: &str = "/t1/c42/state/set-tags/7f3a";
const OBS: &str = "/t1/c42/obs/track/7f3a";
const OBS_B: &str = "/t1/c42/obs/track/7f3b";
const NODE_SEED: [u8; 32] = [0x09; 32];
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const BASE: u64 = REFERENCE_HLC;
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn keys() -> [PublicKey; 3] {
    [NODE_SEED, REFERENCE_SEED, OTHER_SEED].map(|seed| signer(seed).public_key())
}

fn engine_on<S: Store>(
    store: S,
    registry: Registry,
    capacity: Option<usize>,
) -> Engine<S, Ed25519Signer, AllowAll> {
    let mut config = EngineConfig::default();
    config.state_cache_capacity = capacity.and_then(NonZeroUsize::new);
    Engine::with_access(
        store,
        signer(NODE_SEED),
        registry,
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn restarted_on(store: MemStore) -> TestEngine {
    engine_on(store, registry_enrolling(&keys()), None)
}

fn journal(ops: &[(Operation, [u8; 32])]) -> MemStore {
    let mut store = MemStore::new();
    for (op, seed) in ops {
        store.insert(verified(op, *seed)).expect("insertion");
    }
    store
}

fn copy(store: &MemStore) -> MemStore {
    let mut copied = MemStore::new();
    for op in stored_ops(store) {
        copied.insert(op).expect("insertion");
    }
    copied
}

fn tick<S: Store>(engine: &mut Engine<S, Ed25519Signer, AllowAll>) -> Output {
    engine
        .handle(Event::Tick { now: host(NOW) })
        .expect("tick")
}

fn publish(entity: &str, hlc: u64, value: Vec<u8>) -> Action {
    Action::Publish(EntityUpdate {
        entity: name(entity),
        hlc: Hlc::from_raw(hlc),
        value,
    })
}

fn local(entity: &str, payload: Vec<u8>) -> Event {
    Event::LocalWrite {
        write: LocalWrite {
            entity: name(entity),
            priority: Priority::Routine,
            payload,
        },
        now: host(NOW),
    }
}

fn add(element: &[u8]) -> Vec<u8> {
    Mutation::Add(element.to_vec()).encode().expect("encodable")
}

fn remove(element: &[u8]) -> Vec<u8> {
    Mutation::Remove(element.to_vec())
        .encode()
        .expect("encodable")
}

/// Écrit sur un moteur neuf, et rend ce qu'il a publié en dernier sous chaque nom avec son journal.
fn lived(writes: &[(&str, Vec<u8>)]) -> (Vec<Action>, MemStore) {
    let mut engine = restarted_on(MemStore::new());
    let mut last: BTreeMap<EntityName, Action> = BTreeMap::new();
    for (entity, payload) in writes {
        let output = engine
            .handle(local(entity, payload.clone()))
            .expect("écriture");
        for action in output.actions {
            if let Action::Publish(update) = &action {
                last.insert(update.entity.clone(), action.clone());
            }
        }
    }
    (last.into_values().collect(), copy(engine.store()))
}

fn script() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        (OBS, vec![1]),
        (REGISTER, set(b"a")),
        (SET, add(b"x")),
        (OBS_B, vec![3]),
        (REGISTER, set(b"b")),
        (SET, add(b"y")),
        (OBS, vec![2]),
    ]
}

#[test]
fn a_restarted_engine_publishes_every_known_value_as_it_was_and_only_once() {
    let (before, journal) = lived(&script());
    assert_eq!(before.len(), 4);
    let mut engine = restarted_on(journal);

    let first = tick(&mut engine);

    assert_eq!(first.actions, before);
    assert_eq!(first.ingestions, Vec::new());
    assert_eq!(tick(&mut engine).actions, Vec::new());
}

#[test]
fn the_republication_adds_no_frame_to_the_event_that_carries_it() {
    let (before, journal) = lived(&script());
    let link_up = || Event::LinkUp {
        link: LinkId(0),
        now: host(NOW),
    };
    let mut first_event = restarted_on(copy(&journal));
    let mut second_event = restarted_on(journal);
    tick(&mut second_event);

    let carried = first_event.handle(link_up()).expect("lien");
    let alone = second_event.handle(link_up()).expect("lien");

    assert!(!alone.actions.is_empty());
    assert_eq!(carried.actions, [before, alone.actions].concat());
}

#[test]
fn the_republication_does_not_depend_on_the_state_cache() {
    let (before, journal) = lived(&script());
    for capacity in [Some(1), None] {
        let mut engine = engine_on(copy(&journal), registry_enrolling(&keys()), capacity);
        assert_eq!(tick(&mut engine).actions, before, "{capacity:?}");
        assert_eq!(engine.cached_states(), 0, "{capacity:?}");
    }
}

#[test]
fn every_entity_of_a_journal_longer_than_a_page_is_published() {
    let entities: Vec<String> = (0..40)
        .map(|index| format!("/t1/c42/obs/track/{index:04x}"))
        .collect();
    let ops: Vec<_> = (0..)
        .zip(&entities)
        .map(|(rank, entity)| {
            (
                obs_at(OTHER_SEED, entity, BASE + rank, vec![1]),
                OTHER_SEED,
            )
        })
        .collect();
    let mut engine = restarted_on(journal(&ops));
    let expected: Vec<Action> = (0..)
        .zip(&entities)
        .map(|(rank, entity)| publish(entity, BASE + rank, vec![1]))
        .collect();

    assert_eq!(tick(&mut engine).actions, expected);
}

/// Une `obs` et un `state` de la clé de référence avant et après `BASE + 50`, un `state` qu'elle
/// n'a écrit qu'après, et une `obs` d'une autre clé.
fn around_a_horizon() -> Vec<(Operation, [u8; 32])> {
    let before = state_at(
        REFERENCE_SEED,
        REGISTER,
        BASE + 10,
        Vec::new(),
        b"avant".to_vec(),
    );
    let after = state_at(
        REFERENCE_SEED,
        REGISTER,
        BASE + 100,
        vec![verified(&before, REFERENCE_SEED).id()],
        b"apres".to_vec(),
    );
    let only_after = state_at(
        REFERENCE_SEED,
        "/t1/c42/state/track/tard",
        BASE + 100,
        Vec::new(),
        b"apres".to_vec(),
    );
    vec![
        (
            obs_at(REFERENCE_SEED, OBS, BASE + 10, vec![1]),
            REFERENCE_SEED,
        ),
        (
            obs_at(REFERENCE_SEED, OBS_B, BASE + 100, vec![2]),
            REFERENCE_SEED,
        ),
        (before, REFERENCE_SEED),
        (after, REFERENCE_SEED),
        (only_after, REFERENCE_SEED),
        (
            obs_at(OTHER_SEED, "/t1/c42/obs/track/autre", BASE + 100, vec![3]),
            OTHER_SEED,
        ),
    ]
}

fn kept_before_the_horizon() -> Vec<Action> {
    vec![
        publish(OBS, BASE + 10, vec![1]),
        publish("/t1/c42/obs/track/autre", BASE + 100, vec![3]),
        publish(REGISTER, BASE + 10, b"avant".to_vec()),
    ]
}

#[test]
fn a_value_cut_by_a_revocation_is_not_published_again() {
    let revocation = revocation_op(&signer(REFERENCE_SEED).public_key(), BASE + 50, 2_000, vec![]);
    let mut store = journal(&around_a_horizon());
    store
        .insert(verified(&revocation, ADMIN_SEED))
        .expect("insertion");
    let mut registry = registry_enrolling(&keys());
    registry
        .admit(&verified(&revocation, ADMIN_SEED))
        .expect("révocation");
    let mut engine = engine_on(store, registry, None);

    assert_eq!(tick(&mut engine).actions, kept_before_the_horizon());
}

#[test]
fn a_value_cut_by_an_acl_retraction_is_not_published_again() {
    let keys = keys();
    let grants: Vec<_> = keys
        .iter()
        .flat_map(|key| [(*key, "c42/obs"), (*key, "c42/state")])
        .collect();
    let mut registry = registry_with_grants(&keys, &grants);
    for prefix in ["c42/obs", "c42/state"] {
        let retraction = acl_retraction_op(&keys[1], prefix, BASE + 50, 2_000);
        registry
            .admit(&verified(&retraction, ADMIN_SEED))
            .expect("retrait");
    }
    let mut engine = Engine::new(
        journal(&around_a_horizon()),
        signer(NODE_SEED),
        registry,
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
    );

    let output = engine
        .handle(Event::Tick { now: host(NOW) })
        .expect("tick");

    assert_eq!(output.actions, kept_before_the_horizon());
}

fn receive(engine: &mut TestEngine, op: &Operation, seed: [u8; 32]) -> Output {
    let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

#[test]
fn the_known_value_is_published_before_the_first_event_changes_it() {
    let old = obs_at(OTHER_SEED, OBS, BASE + 10, vec![1]);
    let mut engine = restarted_on(journal(&[(old, OTHER_SEED)]));
    let newer = obs_at(OTHER_SEED, OBS, BASE + 20, vec![2]);

    let output = receive(&mut engine, &newer, OTHER_SEED);

    assert_eq!(
        output.actions,
        vec![
            publish(OBS, BASE + 10, vec![1]),
            publish(OBS, BASE + 20, vec![2]),
        ]
    );
}

#[test]
fn the_known_value_is_published_before_the_first_event_retracts_it() {
    let obs = obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]);
    let mut engine = restarted_on(journal(&[(obs, REFERENCE_SEED)]));
    let revocation = revocation_op(&signer(REFERENCE_SEED).public_key(), 0, 2_000, Vec::new());

    let output = receive(&mut engine, &revocation, ADMIN_SEED);

    assert_eq!(
        output.actions,
        vec![
            publish(OBS, BASE + 100, vec![1]),
            Action::Retract(name(OBS)),
        ]
    );
}

#[test]
fn a_first_event_that_fails_leaves_the_republication_to_the_next_one() {
    let obs = obs_at(OTHER_SEED, OBS, BASE + 10, vec![1]);
    // La clé du nœud n'est pas enrôlée et sa politique est celle du registre : il ne peut rien
    // écrire.
    let mut engine = Engine::new(
        journal(&[(obs, OTHER_SEED)]),
        signer(NODE_SEED),
        registry_enrolling(&[signer(OTHER_SEED).public_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
    );
    let refused = engine.handle(local(OBS_B, vec![2]));
    assert!(
        matches!(refused, Err(EngineError::AccessDenied { .. })),
        "{refused:?}"
    );

    for expected in [vec![publish(OBS, BASE + 10, vec![1])], Vec::new()] {
        let output = engine
            .handle(Event::Tick { now: host(NOW) })
            .expect("tick");
        assert_eq!(output.actions, expected);
    }
}

#[test]
fn a_read_failing_at_any_point_publishes_nothing_and_the_next_event_publishes_all() {
    let (before, journal) = lived(&script());
    let mut failures = 0;
    for reads in 0..200 {
        let mut store = FlakyStore::new(Rc::default());
        for op in stored_ops(&journal) {
            store.insert(op).expect("insertion");
        }
        let gets_left: Rc<Cell<usize>> = store.gets_left.clone();
        gets_left.set(reads);
        let mut engine = engine_on(store, registry_enrolling(&keys()), None);

        match engine.handle(Event::Tick { now: host(NOW) }) {
            Ok(output) => {
                assert_eq!(output.actions, before);
                break;
            }
            Err(error) => assert!(matches!(error, EngineError::Store(_)), "{error:?}"),
        }
        failures += 1;
        gets_left.set(usize::MAX);
        assert_eq!(tick(&mut engine).actions, before, "après {reads} lectures");
        assert_eq!(tick(&mut engine).actions, Vec::new(), "après {reads} lectures");
    }
    assert!((1..200).contains(&failures), "{failures}");
}

#[test]
fn a_failing_journal_scan_fails_the_event_until_it_answers() {
    let mut store = FlakyStore::new(Rc::default());
    let obs = obs_at(OTHER_SEED, OBS, BASE + 10, vec![1]);
    store
        .insert(verified(&obs, OTHER_SEED))
        .expect("insertion");
    let fail_scan = store.fail_scan.clone();
    fail_scan.set(true);
    let mut engine = engine_on(store, registry_enrolling(&keys()), None);
    for _ in 0..2 {
        let refused = engine.handle(Event::Tick { now: host(NOW) });
        assert!(matches!(refused, Err(EngineError::Store(_))), "{refused:?}");
    }

    fail_scan.set(false);

    assert_eq!(
        tick(&mut engine).actions,
        vec![publish(OBS, BASE + 10, vec![1])]
    );
}

/// Un contenu que la fusion ne sait pas lire n'arrête pas le nœud : son entité est passée sans
/// rien signaler.
#[test]
fn an_entity_whose_content_cannot_be_read_is_skipped() {
    let unreadable = Operation::new(
        name(REGISTER),
        Vec::new(),
        Hlc::from_raw(BASE),
        signer(OTHER_SEED).public_key(),
        Priority::Routine,
        vec![0xff],
    )
    .expect("opération");
    let obs = obs_at(OTHER_SEED, OBS, BASE + 10, vec![1]);
    let mut engine = restarted_on(journal(&[(unreadable, OTHER_SEED), (obs, OTHER_SEED)]));

    assert_eq!(
        tick(&mut engine).actions,
        vec![publish(OBS, BASE + 10, vec![1])]
    );
}

fn any_write() -> impl Strategy<Value = (&'static str, Vec<u8>)> {
    prop_oneof![
        (prop_oneof![Just(OBS), Just(OBS_B)], 0_u8..3).prop_map(|(name, v)| (name, vec![v])),
        (0_u8..3).prop_map(|v| (REGISTER, set(&[v]))),
        (0_u8..3).prop_map(|v| (SET, add(&[v]))),
        (0_u8..3).prop_map(|v| (SET, remove(&[v]))),
    ]
}

proptest! {
    #[test]
    fn the_republication_is_the_last_value_published_under_each_name(
        writes in proptest::collection::vec(any_write(), 0..24),
    ) {
        let (before, journal) = lived(&writes);
        let mut engine = restarted_on(journal);

        prop_assert_eq!(tick(&mut engine).actions, before);
    }
}
