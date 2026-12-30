//! La réponse à « cette clé est-elle révoquée ? » : ce qui la rend vraie, et ce qui ne la rend
//! pas.

use std::num::NonZeroUsize;

use mx_core::{Hlc, NodeId, Operation, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_custody::StaticPolicy;
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineConfig, Event, Ingestion, LinkId, Output,
};
use mx_ports::Signer;
use mx_registry::Registry;
use mx_store_mem::MemStore;

use crate::support::{
    acl_grant_op_by, enrolment_op_by, enrolment_op_with_expiry, host, obs_at, open_link,
    refilled_each_ms, revocation_op_by, sealed, signer, state_at, verified, ADMIN_SEED,
    REFERENCE_HLC, REFERENCE_NAME,
};

type TestEngine = Engine<MemStore, Ed25519Signer>;

const SECOND_ADMIN_SEED: [u8; 32] = [0xa2; 32];
const THIRD_ADMIN_SEED: [u8; 32] = [0xa3; 32];
const TARGET_SEED: [u8; 32] = [0x0c; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const HOUR_MS: u64 = 3_600_000;
const FROM: LinkId = LinkId(7);

fn hlc_ms(ms: u64) -> u64 {
    ms << 16
}

/// Horizon récent : une heure avant l'opération.
fn recent() -> u64 {
    hlc_ms(NOW.0 - HOUR_MS)
}

fn target() -> PublicKey {
    signer(TARGET_SEED).public_key()
}

/// Ancre de 3, seuil 2.
fn registry() -> Registry {
    Registry::new(
        "t1",
        [ADMIN_SEED, SECOND_ADMIN_SEED, THIRD_ADMIN_SEED].map(|seed| signer(seed).public_key()),
    )
    .expect("théâtre valide")
}

fn admitted(registry: &mut Registry, op: &Operation, seed: [u8; 32]) {
    registry
        .admit(&verified(op, seed))
        .expect("opération de registre valide");
}

fn engine_of(registry: Registry, config: EngineConfig) -> TestEngine {
    Engine::new(
        MemStore::new(),
        signer([0x09; 32]),
        registry,
        config,
        StaticPolicy::unsecured(),
    )
}

fn engine() -> TestEngine {
    engine_of(registry(), EngineConfig::default())
}

fn deliver(engine: &mut TestEngine, link: LinkId, op: &Operation, seed: [u8; 32]) -> Output {
    let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            from: link,
            peer: NodeId([0; 32]),
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

/// `seed` révoque `target` à `horizon`, par une opération reçue et insérée.
fn revoke(engine: &mut TestEngine, seed: [u8; 32], target: &PublicKey, horizon: u64) {
    let op = revocation_op_by(seed, target, horizon, hlc_ms(NOW.0), Vec::new());
    let output = deliver(engine, FROM, &op, seed);
    assert!(
        matches!(output.ingestions.as_slice(), [Ingestion::Inserted(_)]),
        "{:?}",
        output.ingestions
    );
}

#[test]
fn an_unknown_key_is_not_revoked() {
    let engine = engine();

    assert!(!engine.is_revoked(&signer([0x55; 32]).public_key()));
}

#[test]
fn an_enrolled_key_is_not_revoked() {
    let mut registry = registry();
    admitted(
        &mut registry,
        &enrolment_op_by(ADMIN_SEED, &target(), 1_000),
        ADMIN_SEED,
    );
    let engine = engine_of(registry, EngineConfig::default());

    assert!(!engine.is_revoked(&target()));
}

#[test]
fn an_administrator_is_revoked_only_at_the_second_vote() {
    let admin = signer(ADMIN_SEED).public_key();
    let mut engine = engine();

    revoke(&mut engine, SECOND_ADMIN_SEED, &admin, recent());
    assert!(!engine.is_revoked(&admin));

    revoke(&mut engine, THIRD_ADMIN_SEED, &admin, recent());
    assert!(engine.is_revoked(&admin));
}

#[test]
fn a_field_node_is_revoked_by_one_signer_at_a_recent_horizon() {
    let mut engine = engine();

    revoke(&mut engine, ADMIN_SEED, &target(), recent());

    assert!(engine.is_revoked(&target()));
}

#[test]
fn a_field_node_revoked_at_horizon_zero_needs_the_second_signer() {
    let mut engine = engine();

    revoke(&mut engine, ADMIN_SEED, &target(), 0);
    assert!(!engine.is_revoked(&target()));

    revoke(&mut engine, SECOND_ADMIN_SEED, &target(), 0);
    assert!(engine.is_revoked(&target()));
}

#[test]
fn a_revocation_dated_in_the_future_already_answers_true() {
    let mut engine = engine();

    revoke(
        &mut engine,
        ADMIN_SEED,
        &target(),
        hlc_ms(NOW.0 + 30 * 24 * HOUR_MS),
    );

    assert!(engine.is_revoked(&target()));
}

#[test]
fn an_expired_enrolment_is_not_a_revocation() {
    let mut registry = registry();
    admitted(
        &mut registry,
        &enrolment_op_with_expiry(&target(), 1_000, hlc_ms(NOW.0 - HOUR_MS)),
        ADMIN_SEED,
    );
    assert!(!registry.is_authorized(&target(), Hlc::from_raw(hlc_ms(NOW.0))));
    let engine = engine_of(registry, EngineConfig::default());

    assert!(!engine.is_revoked(&target()));
}

#[test]
fn an_enrolment_by_a_revoked_administrator_is_not_a_revocation() {
    let mut registry = registry();
    admitted(
        &mut registry,
        &enrolment_op_by(THIRD_ADMIN_SEED, &target(), 1_000),
        THIRD_ADMIN_SEED,
    );
    for seed in [ADMIN_SEED, SECOND_ADMIN_SEED] {
        let admin = signer(THIRD_ADMIN_SEED).public_key();
        let op = revocation_op_by(seed, &admin, 0, 2_000, Vec::new());
        admitted(&mut registry, &op, seed);
    }
    assert!(!registry.is_authorized(&target(), Hlc::from_raw(hlc_ms(NOW.0))));
    let engine = engine_of(registry, EngineConfig::default());

    assert!(!engine.is_revoked(&target()));
}

#[test]
fn the_answer_returns_to_false_when_the_signer_is_revoked_at_an_earlier_date() {
    let mut engine = engine();
    revoke(&mut engine, ADMIN_SEED, &target(), recent());
    assert!(engine.is_revoked(&target()));

    let admin = signer(ADMIN_SEED).public_key();
    let before = hlc_ms(NOW.0 - 2 * HOUR_MS);
    revoke(&mut engine, SECOND_ADMIN_SEED, &admin, before);
    assert!(engine.is_revoked(&target()));
    revoke(&mut engine, THIRD_ADMIN_SEED, &admin, before);

    assert!(!engine.is_revoked(&target()));
}

/// Une opération dont le parent manque : le moteur la redemande au lien d'où elle vient.
fn orphan() -> Operation {
    let parent = obs_at(TARGET_SEED, REFERENCE_NAME, REFERENCE_HLC, vec![1; 4]);
    let parent = verified(&parent, TARGET_SEED).id();
    state_at(
        TARGET_SEED,
        "/t1/c42/state/track/aaaa",
        REFERENCE_HLC + 1,
        vec![parent],
        b"v".to_vec(),
    )
}

/// Les envois vers `FROM` des `Tick` qui suivent une trame différée faute de budget, le lien
/// étant fermé ou non avant eux.
fn sends_after_a_deferred_frame(link_down: bool) -> usize {
    let mut registry = registry();
    admitted(
        &mut registry,
        &enrolment_op_by(ADMIN_SEED, &target(), 1_000),
        ADMIN_SEED,
    );
    let grant = acl_grant_op_by(ADMIN_SEED, &target(), "c42", 1_000);
    admitted(&mut registry, &grant, ADMIN_SEED);
    let mut config = EngineConfig::default();
    config.admission.verif_budget = refilled_each_ms(1);
    config.unverified_wait_capacity = NonZeroUsize::new(4).expect("non nul");
    let mut engine = engine_of(registry, config);
    open_link(&mut engine, FROM);
    // Le seul jeton de ce lien.
    let first = obs_at(TARGET_SEED, REFERENCE_NAME, REFERENCE_HLC, vec![2; 4]);
    deliver(&mut engine, FROM, &first, TARGET_SEED);
    let held = deliver(&mut engine, FROM, &orphan(), TARGET_SEED);
    assert_eq!(held.ingestions, vec![Ingestion::Deferred]);
    if link_down {
        engine
            .handle(Event::LinkDown { link: FROM })
            .expect("LinkDown");
    }

    let mut sends = 0;
    let mut processed = false;
    for step in 1..=60 {
        let now = UnixMillis(NOW.0 + step * 1_000);
        let output = engine.handle(Event::Tick { now: host(now) }).expect("tick");
        processed |= matches!(
            output.ingestions.as_slice(),
            [Ingestion::AwaitingParents { .. }]
        );
        sends += output
            .actions
            .iter()
            .filter(|action| matches!(action, Action::Send { to, .. } if *to == FROM))
            .count();
    }
    assert!(processed, "la trame différée n'a pas été traitée");
    sends
}

#[test]
fn a_deferred_frame_of_a_closed_link_leads_to_no_send_toward_it() {
    assert!(sends_after_a_deferred_frame(false) > 0, "témoin sans effet");
    assert_eq!(sends_after_a_deferred_frame(true), 0);
}
