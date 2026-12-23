use mx_core::{Hlc, OpId, Operation, Priority, PublicKey, UnixMillis};
use mx_crdt::Mutation;
use mx_crypto::Ed25519Signer;
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineConfig, Event, Ingestion, LinkId, Output,
};
use mx_ports::AllowAll;
use mx_ports::{EntityUpdate, Frame, LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    host, name, obs_at, registry_enrolling, revocation_op, sealed, signer, state_at, stored,
    ADMIN_SEED, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const REGISTER: &str = "/t1/c42/state/track/7f3a";
const SET: &str = "/t1/c42/state/set-tags/7f3a";
const OBS: &str = "/t1/c42/obs/track/7f3a";
const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const FROM: LinkId = LinkId(7);
const BASE: u64 = REFERENCE_HLC;

fn writer() -> PublicKey {
    signer(REFERENCE_SEED).public_key()
}

fn receiver() -> TestEngine {
    Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[writer(), signer(OTHER_SEED).public_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn receive(engine: &mut TestEngine, op: &Operation, seed: [u8; 32]) -> Output {
    let frame: Frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

fn from_writer(engine: &mut TestEngine, op: &Operation) -> Output {
    receive(engine, op, REFERENCE_SEED)
}

fn revoke(engine: &mut TestEngine, key: &PublicKey, horizon: u64) -> Output {
    let op = revocation_op(key, horizon, 2_000 + horizon, Vec::new());
    receive(engine, &op, ADMIN_SEED)
}

fn id_of(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("une insertion attendue, obtenu {other:?}"),
    }
}

fn update(entity: &str, hlc: u64, value: Vec<u8>) -> Action {
    Action::Publish(EntityUpdate {
        entity: name(entity),
        hlc: Hlc::from_raw(hlc),
        value,
    })
}

fn register_chain(engine: &mut TestEngine) -> (OpId, OpId) {
    let old = state_at(
        REFERENCE_SEED,
        REGISTER,
        BASE + 100,
        Vec::new(),
        b"old".to_vec(),
    );
    let old_id = id_of(&from_writer(engine, &old));
    let new = state_at(
        REFERENCE_SEED,
        REGISTER,
        BASE + 500,
        vec![old_id],
        b"new".to_vec(),
    );
    let new_id = id_of(&from_writer(engine, &new));
    (old_id, new_id)
}

#[test]
fn revoking_an_author_publishes_the_recomputed_state_of_its_entities_in_the_same_event() {
    let mut engine = receiver();
    register_chain(&mut engine);
    let output = revoke(&mut engine, &writer(), BASE + 200);
    assert_eq!(
        output.actions,
        vec![update(REGISTER, BASE + 100, b"old".to_vec())]
    );
}

fn set_op(parents: Vec<OpId>, hlc: u64, mutation: &Mutation) -> Operation {
    Operation::new(
        name(SET),
        parents,
        Hlc::from_raw(hlc),
        writer(),
        Priority::Routine,
        mutation.encode().expect("encodable"),
    )
    .expect("au plus 3 parents")
}

fn tags(items: &[&[u8]]) -> Vec<u8> {
    mx_core::Value::Array(
        items
            .iter()
            .map(|item| mx_core::Value::Bytes(item.to_vec()))
            .collect(),
    )
    .encode()
    .expect("encodable")
}

#[test]
fn a_revoked_removal_brings_the_element_back() {
    let mut engine = receiver();
    let added = set_op(Vec::new(), BASE + 100, &Mutation::Add(b"x".to_vec()));
    let added_id = id_of(&from_writer(&mut engine, &added));
    let removed = set_op(vec![added_id], BASE + 500, &Mutation::Remove(b"x".to_vec()));
    let output = from_writer(&mut engine, &removed);
    assert_eq!(output.actions, vec![update(SET, BASE + 500, tags(&[]))]);

    let output = revoke(&mut engine, &writer(), BASE + 200);
    assert_eq!(output.actions, vec![update(SET, BASE + 100, tags(&[b"x"]))]);
}

#[test]
fn a_revoked_obs_leaves_the_entity_without_a_value_until_the_next_admitted_obs() {
    let mut engine = receiver();
    let obs = obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]);
    assert_eq!(
        from_writer(&mut engine, &obs).actions,
        vec![update(OBS, BASE + 100, vec![1])]
    );

    let output = revoke(&mut engine, &writer(), BASE + 50);
    assert_eq!(output.actions, vec![Action::Retract(name(OBS))]);

    let next = obs_at(OTHER_SEED, OBS, BASE + 200, vec![2]);
    let output = receive(&mut engine, &next, OTHER_SEED);
    assert_eq!(output.actions, vec![update(OBS, BASE + 200, vec![2])]);
}

#[test]
fn an_obs_at_or_under_the_horizon_is_kept() {
    let mut engine = receiver();
    let obs = obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]);
    from_writer(&mut engine, &obs);
    let output = revoke(&mut engine, &writer(), BASE + 100);
    assert_eq!(output.actions, Vec::new());
}

#[test]
fn only_the_entities_of_the_revoked_author_are_recomputed() {
    let mut engine = receiver();
    let other = state_at(
        OTHER_SEED,
        "/t1/c42/state/track/0001",
        BASE + 900,
        Vec::new(),
        b"other".to_vec(),
    );
    receive(&mut engine, &other, OTHER_SEED);
    register_chain(&mut engine);
    let output = revoke(&mut engine, &writer(), 0);
    assert_eq!(output.actions, vec![Action::Retract(name(REGISTER))]);
}

#[test]
fn a_replayed_or_larger_revocation_changes_nothing_and_the_smallest_horizon_is_kept() {
    let mut engine = receiver();
    register_chain(&mut engine);
    assert_eq!(
        revoke(&mut engine, &writer(), BASE + 600).actions,
        Vec::new()
    );
    let lowered = revoke(&mut engine, &writer(), BASE + 50);
    assert_eq!(lowered.actions, vec![Action::Retract(name(REGISTER))]);
    assert_eq!(
        revoke(&mut engine, &writer(), BASE + 50).actions,
        Vec::new()
    );
    assert_eq!(
        revoke(&mut engine, &writer(), BASE + 400).actions,
        Vec::new()
    );
}

#[test]
fn a_local_revocation_publishes_the_recomputed_state_in_its_own_event() {
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(ADMIN_SEED),
        registry_enrolling(&[writer()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    register_chain(&mut engine);
    let op = revocation_op(&writer(), BASE + 200, 2_000, Vec::new());
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: op.id().clone(),
                priority: Priority::Flash,
                payload: op.payload().to_vec(),
            },
            now: host(NOW),
        })
        .expect("écriture");
    assert!(output
        .actions
        .contains(&update(REGISTER, BASE + 100, b"old".to_vec())));
}

#[test]
fn the_other_authors_keep_writing_after_a_revocation() {
    let mut engine = receiver();
    register_chain(&mut engine);
    revoke(&mut engine, &writer(), BASE + 200);
    let later = state_at(
        OTHER_SEED,
        REGISTER,
        BASE + 700,
        Vec::new(),
        b"other".to_vec(),
    );
    let output = receive(&mut engine, &later, OTHER_SEED);
    assert_eq!(
        output.actions,
        vec![update(REGISTER, BASE + 700, b"other".to_vec())]
    );
}

fn revoked_obs_then_revocation() -> TestEngine {
    let mut engine = receiver();
    from_writer(
        &mut engine,
        &obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]),
    );
    revoke(&mut engine, &writer(), BASE + 50);
    engine
}

#[test]
fn an_honest_obs_older_than_the_revoked_one_becomes_the_value() {
    let mut engine = revoked_obs_then_revocation();
    let older = obs_at(OTHER_SEED, OBS, BASE + 70, vec![2]);
    let output = receive(&mut engine, &older, OTHER_SEED);
    assert_eq!(output.actions, vec![update(OBS, BASE + 70, vec![2])]);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::AppliedNotStored(_)]
    ));
    assert_eq!(stored(engine.store()), 2);
}

#[test]
fn honest_obs_after_a_revocation_converge_whatever_their_arrival_order() {
    let early = obs_at(OTHER_SEED, OBS, BASE + 70, vec![2]);
    let late = obs_at(OTHER_SEED, OBS, BASE + 80, vec![3]);
    for order in [[&early, &late], [&late, &early]] {
        let mut engine = revoked_obs_then_revocation();
        let mut view = None;
        for op in order {
            for action in receive(&mut engine, op, OTHER_SEED).actions {
                if let Action::Publish(update) = action {
                    view = Some(update);
                }
            }
        }
        assert_eq!(
            view,
            Some(match update(OBS, BASE + 80, vec![3]) {
                Action::Publish(update) => update,
                other => panic!("{other:?}"),
            })
        );
    }
}
