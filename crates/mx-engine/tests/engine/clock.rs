use mx_core::{Hlc, HlcError, Operation, Priority, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    encode_envelope_frame, Action, ClockDriftMs, ClockPullMs, Engine, EngineConfig, Event,
    Ingestion, LinkId, Output, Refusal, DEFAULT_MAX_CLOCK_DRIFT, DEFAULT_MAX_CLOCK_PULL,
};
use mx_ports::AllowAll;
use mx_ports::{LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    host, name, obs_at, registry_enrolling, revocation_op, sealed, set, signer, state_at, stored,
    ADMIN_SEED, REFERENCE_HLC, REFERENCE_NAME, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const STATE: &str = "/t1/c42/state/track/7f3a";
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const NOW_MS: u64 = REFERENCE_HLC >> 16;
const NOW: UnixMillis = UnixMillis(NOW_MS);
const THREE_DAYS_MS: u64 = 3 * 24 * 3_600_000;

fn author(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn node_with(configure: impl FnOnce(&mut EngineConfig)) -> TestEngine {
    let mut config = EngineConfig::default();
    configure(&mut config);
    Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[author(REFERENCE_SEED), author(OTHER_SEED)]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn node() -> TestEngine {
    node_with(|_| {})
}

fn receive(engine: &mut TestEngine, op: &Operation, seed: [u8; 32]) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame: encode_envelope_frame(&sealed(op, seed), 400).expect("tient"),
            now: host(NOW),
        })
        .expect("réception")
}

fn ahead(ms: u64) -> u64 {
    (NOW_MS + ms) << 16
}

fn inserted(output: &Output) -> bool {
    matches!(output.ingestions.as_slice(), [Ingestion::Inserted(_)])
}

fn published_hlc(output: &Output) -> Hlc {
    output
        .actions
        .iter()
        .find_map(|action| match action {
            Action::Publish(update) => Some(update.hlc),
            _ => None,
        })
        .expect("un Publish attendu")
}

fn local_write(engine: &mut TestEngine, entity: &str) -> Output {
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority: Priority::Routine,
                payload: set(&[1]),
            },
            now: host(NOW),
        })
        .expect("écriture locale")
}

#[test]
fn defaults_match_the_integration_guide() {
    assert_eq!(DEFAULT_MAX_CLOCK_DRIFT, ClockDriftMs(600_000));
    assert_eq!(DEFAULT_MAX_CLOCK_PULL, ClockPullMs(5_000));
    let config = EngineConfig::default();
    assert_eq!(config.max_clock_drift, DEFAULT_MAX_CLOCK_DRIFT);
    assert_eq!(config.max_clock_pull, DEFAULT_MAX_CLOCK_PULL);
}

#[test]
fn a_state_op_days_ahead_of_the_local_time_is_admitted_and_published() {
    let mut engine = node();
    let op = state_at(
        REFERENCE_SEED,
        STATE,
        ahead(THREE_DAYS_MS),
        Vec::new(),
        vec![1],
    );
    let output = receive(&mut engine, &op, REFERENCE_SEED);
    assert!(inserted(&output));
    assert_eq!(published_hlc(&output), Hlc::from_raw(ahead(THREE_DAYS_MS)));
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn a_revocation_from_an_administrator_whose_clock_is_ahead_is_admitted() {
    let mut engine = node();
    let revocation = revocation_op(
        &author(OTHER_SEED),
        REFERENCE_HLC,
        ahead(THREE_DAYS_MS),
        Vec::new(),
    );
    let output = receive(&mut engine, &revocation, ADMIN_SEED);
    assert!(inserted(&output));
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn an_obs_exactly_at_the_default_window_is_admitted_and_one_millisecond_beyond_is_refused() {
    let mut engine = node();
    let at_limit = obs_at(REFERENCE_SEED, REFERENCE_NAME, ahead(600_000), vec![1]);
    assert!(inserted(&receive(&mut engine, &at_limit, REFERENCE_SEED)));

    let mut engine = node();
    let beyond = obs_at(REFERENCE_SEED, REFERENCE_NAME, ahead(600_001), vec![1]);
    let output = receive(&mut engine, &beyond, REFERENCE_SEED);
    assert_eq!(
        output.ingestions,
        vec![Ingestion::Refused(Refusal::Clock(
            HlcError::DriftExceeded {
                remote: Hlc::from_raw(ahead(600_001)),
                now: NOW,
                max_drift_ms: 600_000,
            }
        ))]
    );
    assert!(output.actions.is_empty());
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn the_obs_window_is_configurable() {
    let mut engine = node_with(|config| config.max_clock_drift = ClockDriftMs(1_000));
    let at_limit = obs_at(REFERENCE_SEED, REFERENCE_NAME, ahead(1_000), vec![1]);
    assert!(inserted(&receive(&mut engine, &at_limit, REFERENCE_SEED)));
    let beyond = obs_at(REFERENCE_SEED, REFERENCE_NAME, ahead(1_001), vec![2]);
    assert!(matches!(
        receive(&mut engine, &beyond, REFERENCE_SEED)
            .ingestions
            .as_slice(),
        [Ingestion::Refused(Refusal::Clock(
            HlcError::DriftExceeded {
                max_drift_ms: 1_000,
                ..
            }
        ))]
    ));
}

#[test]
fn the_window_does_not_apply_to_state_even_when_set_to_zero() {
    let mut engine = node_with(|config| config.max_clock_drift = ClockDriftMs(0));
    let op = state_at(REFERENCE_SEED, STATE, ahead(60_000), Vec::new(), vec![1]);
    assert!(inserted(&receive(&mut engine, &op, REFERENCE_SEED)));
}

#[test]
fn after_receiving_an_hlc_days_ahead_the_next_local_hlc_stays_within_the_pull_cap() {
    let mut engine = node();
    let op = state_at(
        REFERENCE_SEED,
        STATE,
        ahead(THREE_DAYS_MS),
        Vec::new(),
        vec![1],
    );
    receive(&mut engine, &op, REFERENCE_SEED);

    let local = published_hlc(&local_write(&mut engine, "/t1/c42/state/track/9999"));
    assert!(local.to_raw() >> 16 <= NOW_MS + 5_000);
    assert!(local.to_raw() >> 16 >= NOW_MS);
}

#[test]
fn the_clock_follows_a_received_hlc_up_to_the_pull_cap() {
    let mut engine = node();
    let op = state_at(REFERENCE_SEED, STATE, ahead(3_000), Vec::new(), vec![1]);
    receive(&mut engine, &op, REFERENCE_SEED);
    let local = published_hlc(&local_write(&mut engine, "/t1/c42/state/track/9999"));
    assert!(local > Hlc::from_raw(ahead(3_000)));
    assert_eq!(engine.clock_anomalies(&author(REFERENCE_SEED)), 0);
}

#[test]
fn the_pull_cap_is_configurable() {
    let mut engine = node_with(|config| config.max_clock_pull = ClockPullMs(0));
    let op = state_at(REFERENCE_SEED, STATE, ahead(1), Vec::new(), vec![1]);
    receive(&mut engine, &op, REFERENCE_SEED);
    assert_eq!(engine.clock_anomalies(&author(REFERENCE_SEED)), 1);
    let local = published_hlc(&local_write(&mut engine, "/t1/c42/state/track/9999"));
    assert_eq!(local.to_raw() >> 16, NOW_MS);
}

#[test]
fn each_admitted_op_beyond_the_pull_cap_adds_one_anomaly_to_its_author_only() {
    let mut engine = node();
    let first = state_at(REFERENCE_SEED, STATE, ahead(5_001), Vec::new(), vec![1]);
    receive(&mut engine, &first, REFERENCE_SEED);
    assert_eq!(engine.clock_anomalies(&author(REFERENCE_SEED)), 1);
    let second = state_at(
        REFERENCE_SEED,
        "/t1/c42/state/track/9999",
        ahead(THREE_DAYS_MS),
        Vec::new(),
        vec![1],
    );
    receive(&mut engine, &second, REFERENCE_SEED);
    assert_eq!(engine.clock_anomalies(&author(REFERENCE_SEED)), 2);
    assert_eq!(engine.clock_anomalies(&author(OTHER_SEED)), 0);
}

#[test]
fn an_op_at_the_pull_cap_or_a_refused_or_repeated_op_adds_no_anomaly() {
    let mut engine = node();
    let at_cap = state_at(REFERENCE_SEED, STATE, ahead(5_000), Vec::new(), vec![1]);
    receive(&mut engine, &at_cap, REFERENCE_SEED);
    assert_eq!(engine.clock_anomalies(&author(REFERENCE_SEED)), 0);

    let beyond_window = obs_at(REFERENCE_SEED, REFERENCE_NAME, ahead(600_001), vec![1]);
    receive(&mut engine, &beyond_window, REFERENCE_SEED);
    assert_eq!(engine.clock_anomalies(&author(REFERENCE_SEED)), 0);

    let far = state_at(
        REFERENCE_SEED,
        "/t1/c42/state/track/9999",
        ahead(THREE_DAYS_MS),
        Vec::new(),
        vec![1],
    );
    receive(&mut engine, &far, REFERENCE_SEED);
    let again = receive(&mut engine, &far, REFERENCE_SEED);
    assert!(matches!(
        again.ingestions.as_slice(),
        [Ingestion::AlreadyPresent(_)]
    ));
    assert_eq!(engine.clock_anomalies(&author(REFERENCE_SEED)), 1);
}

#[test]
fn an_op_waiting_for_parents_counts_its_anomaly_once_when_it_is_finally_inserted() {
    let mut engine = node();
    let parent = state_at(REFERENCE_SEED, STATE, ahead(1_000), Vec::new(), vec![1]);
    let mut other = node();
    let parent_id = match receive(&mut other, &parent, REFERENCE_SEED)
        .ingestions
        .as_slice()
    {
        [Ingestion::Inserted(id)] => *id,
        unexpected => panic!("une insertion attendue, obtenu {unexpected:?}"),
    };
    let child = state_at(
        REFERENCE_SEED,
        STATE,
        ahead(THREE_DAYS_MS),
        vec![parent_id],
        vec![2],
    );
    let waiting = receive(&mut engine, &child, REFERENCE_SEED);
    assert!(matches!(
        waiting.ingestions.as_slice(),
        [Ingestion::AwaitingParents { .. }]
    ));
    assert_eq!(engine.clock_anomalies(&author(REFERENCE_SEED)), 0);
    receive(&mut engine, &parent, REFERENCE_SEED);
    assert_eq!(engine.clock_anomalies(&author(REFERENCE_SEED)), 1);
}

#[test]
fn an_administrator_ahead_of_the_pull_cap_is_counted() {
    let mut engine = node();
    let revocation = revocation_op(
        &author(OTHER_SEED),
        REFERENCE_HLC,
        ahead(THREE_DAYS_MS),
        Vec::new(),
    );
    receive(&mut engine, &revocation, ADMIN_SEED);
    assert_eq!(engine.clock_anomalies(&author(ADMIN_SEED)), 1);
}
