use std::collections::BTreeSet;
use std::num::NonZeroUsize;

use mx_core::{Hlc, OpId, Operation, Priority, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    encode_envelope_frame, encode_parents_request_frame, Action, Engine, EngineConfig, Event,
    Ingestion, LinkId, Output, ParentsRequest,
};
use mx_ports::{EntityUpdate, LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    name, obs_at, registry_enrolling, revocation_op, sealed, set, signer, state_at, ADMIN_SEED,
    REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer>;

const REGISTER: &str = "/t1/c42/state/track/0001";
const OTHER_REGISTER: &str = "/t1/c42/state/track/0002";
const OBS: &str = "/t1/c42/obs/track/0001";
const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const FROM: LinkId = LinkId(7);
const BASE: u64 = REFERENCE_HLC;

fn writer() -> PublicKey {
    signer(REFERENCE_SEED).public_key()
}

fn budgeted(budget: Option<usize>) -> TestEngine {
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = budget.and_then(NonZeroUsize::new);
    Engine::new(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[writer(), signer(OTHER_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
    )
}

fn receive(engine: &mut TestEngine, op: &Operation, seed: [u8; 32]) -> Output {
    let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame,
            now: NOW,
        })
        .expect("réception")
}

fn tick(engine: &mut TestEngine) -> Output {
    engine.handle(Event::Tick { now: NOW }).expect("tick")
}

fn revoke(engine: &mut TestEngine, horizon: u64) -> Output {
    let op = revocation_op(&writer(), horizon, 2_000 + horizon, Vec::new());
    receive(engine, &op, ADMIN_SEED)
}

fn id_of(output: &Output) -> OpId {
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

fn track(index: usize) -> String {
    format!("/t1/c42/state/track/{index:04x}")
}

fn write_old_then_new(engine: &mut TestEngine, entity: &str) {
    let old = state_at(
        REFERENCE_SEED,
        entity,
        BASE + 100,
        Vec::new(),
        b"old".to_vec(),
    );
    let old_id = id_of(&receive(engine, &old, REFERENCE_SEED));
    let new = state_at(
        REFERENCE_SEED,
        entity,
        BASE + 500,
        vec![old_id],
        b"new".to_vec(),
    );
    receive(engine, &new, REFERENCE_SEED);
}

fn root(engine: &mut TestEngine, seed: [u8; 32], entity: &str, hlc: u64, value: &[u8]) -> OpId {
    let op = state_at(seed, entity, hlc, Vec::new(), value.to_vec());
    id_of(&receive(engine, &op, seed))
}

fn two_registers_with_a_revoked_write(engine: &mut TestEngine) -> OpId {
    let mut revoked = None;
    for entity in [REGISTER, OTHER_REGISTER] {
        root(engine, OTHER_SEED, entity, BASE + 300, b"honest");
        let id = root(engine, REFERENCE_SEED, entity, BASE + 500, b"revoked");
        revoked.get_or_insert(id);
    }
    revoked.expect("une opération révoquée")
}

fn publications(output: &Output) -> Vec<&EntityUpdate> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Publish(update) => Some(update),
            _ => None,
        })
        .collect()
}

#[test]
fn a_budget_of_8_recalculates_64_revoked_entities_in_8_ticks_of_8() {
    let mut engine = budgeted(Some(8));
    for index in 0..64 {
        write_old_then_new(&mut engine, &track(index));
    }
    let output = revoke(&mut engine, BASE + 200);
    assert_eq!(output.actions, Vec::new());
    assert_eq!(engine.awaiting_recalc(), 64);

    let mut recalculated = BTreeSet::new();
    for round in 1..=8 {
        let output = tick(&mut engine);
        assert_eq!(output.actions.len(), 8, "Tick {round}");
        assert_eq!(engine.awaiting_recalc(), 64 - 8 * round);
        for update in publications(&output) {
            assert_eq!(update.value, b"old");
            assert!(recalculated.insert(update.entity.clone()));
        }
    }
    assert_eq!(recalculated.len(), 64);
    assert_eq!(tick(&mut engine).actions, Vec::new());
}

#[test]
fn a_tick_retracts_an_obs_entity_whose_only_write_is_revoked() {
    let mut engine = budgeted(Some(1));
    receive(
        &mut engine,
        &obs_at(REFERENCE_SEED, OBS, BASE + 500, vec![0x22; 8]),
        REFERENCE_SEED,
    );
    revoke(&mut engine, BASE + 200);
    assert_eq!(engine.awaiting_recalc(), 1);
    assert_eq!(tick(&mut engine).actions, vec![Action::Retract(name(OBS))]);
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn an_admission_on_a_waiting_entity_recalculates_it_first_outside_the_budget() {
    let mut engine = budgeted(Some(1));
    two_registers_with_a_revoked_write(&mut engine);
    revoke(&mut engine, BASE + 200);
    assert_eq!(engine.awaiting_recalc(), 2);

    let fresh = state_at(
        OTHER_SEED,
        REGISTER,
        BASE + 400,
        Vec::new(),
        b"fresh".to_vec(),
    );
    let output = receive(&mut engine, &fresh, OTHER_SEED);
    assert_eq!(
        output.actions,
        vec![
            update(REGISTER, BASE + 300, b"honest"),
            update(REGISTER, BASE + 400, b"fresh"),
        ]
    );
    assert_eq!(engine.awaiting_recalc(), 1);
    assert_eq!(
        tick(&mut engine).actions,
        vec![update(OTHER_REGISTER, BASE + 300, b"honest")]
    );
}

#[test]
fn a_local_write_on_a_waiting_entity_recalculates_it_first() {
    let mut engine = budgeted(Some(1));
    two_registers_with_a_revoked_write(&mut engine);
    revoke(&mut engine, BASE + 200);

    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(REGISTER),
                priority: Priority::Routine,
                payload: set(b"mine"),
            },
            now: NOW,
        })
        .expect("écriture");
    let published = publications(&output);
    let values: Vec<&[u8]> = published.iter().map(|u| u.value.as_slice()).collect();
    assert_eq!(values, vec![b"honest".as_slice(), b"mine".as_slice()]);
    assert_eq!(engine.awaiting_recalc(), 1);
}

#[test]
fn a_revoked_write_is_not_relayed_while_its_entity_waits() {
    let mut engine = budgeted(Some(1));
    let revoked = two_registers_with_a_revoked_write(&mut engine);
    revoke(&mut engine, BASE + 200);
    assert_eq!(engine.awaiting_recalc(), 2);

    let request = ParentsRequest::new(vec![revoked.prefix()], Vec::new()).expect("demande valide");
    let output = engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame: encode_parents_request_frame(&request, 200).expect("tient"),
            now: NOW,
        })
        .expect("réception");
    assert_eq!(output.actions, Vec::new());
}

#[test]
fn without_a_budget_the_recalculation_stays_in_the_revoking_event() {
    let mut engine = budgeted(None);
    write_old_then_new(&mut engine, REGISTER);
    let output = revoke(&mut engine, BASE + 200);
    assert_eq!(output.actions, vec![update(REGISTER, BASE + 100, b"old")]);
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn the_class_0_budget_equals_the_class_0_state_cache() {
    let profile = EngineConfig::class_0();
    assert_eq!(profile.max_recalc_per_tick.map(NonZeroUsize::get), Some(8));
    assert_eq!(
        profile.max_recalc_per_tick.map(NonZeroUsize::get),
        profile.state_cache_capacity.map(NonZeroUsize::get)
    );
    assert_eq!(EngineConfig::default().max_recalc_per_tick, None);
}
