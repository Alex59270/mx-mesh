use std::cell::Cell;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{
    Hlc, HlcError, Millis, NodeId, OpId, OpMeta, Operation, Priority, PublicKey, UnixMillis,
};
use mx_crypto::{sign_custody_ack, Ed25519Signer};
use mx_engine::{
    encode_custody_ack_frame, encode_envelope_frame, Action, ClockDriftMs, ClockFault, Engine,
    EngineConfig, EngineError, Event, HostTime, Ingestion, LinkId, Output, Refusal,
};
use mx_ports::{AllowAll, CustodyPolicy, LocalWrite, Signer, Store};
use mx_registry::Registry;
use mx_store_mem::MemStore;
use proptest::prelude::*;

use crate::support::{
    name, obs_at, registry_enrolling, registry_enrolling_with_expiry, sealed, set, signer,
    state_at, verified, FlakyStore, REFERENCE_HLC, REFERENCE_NAME, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const LOCAL_SEED: [u8; 32] = [0x09; 32];
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const THIRD_SEED: [u8; 32] = [0x0d; 32];
const STATE: &str = "/t1/c42/state/track/7f3a";
const NOW_MS: u64 = REFERENCE_HLC >> 16;
const MINUTE: u64 = 60_000;
const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;

fn key(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn peers_registry() -> Registry {
    registry_enrolling(&[key(REFERENCE_SEED), key(OTHER_SEED), key(THIRD_SEED)])
}

fn node_over(
    store: MemStore,
    registry: Registry,
    configure: impl FnOnce(&mut EngineConfig),
) -> TestEngine {
    let mut config = EngineConfig::default();
    configure(&mut config);
    Engine::with_access(
        store,
        signer(LOCAL_SEED),
        registry,
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn node() -> TestEngine {
    node_over(MemStore::new(), peers_registry(), |_| {})
}

fn raw(ms: u64) -> u64 {
    ms << 16
}

fn tick(engine: &mut TestEngine, now_ms: u64, mono_ms: u64) -> Output {
    engine
        .handle(Event::Tick {
            now: HostTime::new(UnixMillis(now_ms), Millis(mono_ms)),
        })
        .expect("Tick")
}

fn mono_of(now_ms: u64) -> u64 {
    now_ms.saturating_sub(NOW_MS)
}

/// Valeur écrite par [`write_dated`], absente des journaux préparés par ces tests.
const WRITTEN: &[u8] = &[2];

fn write_at(engine: &mut TestEngine, now_ms: u64) -> Output {
    write_dated(engine, now_ms, mono_of(now_ms))
}

fn write_dated(engine: &mut TestEngine, now_ms: u64, mono_ms: u64) -> Output {
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE),
                priority: Priority::Routine,
                payload: set(WRITTEN),
            },
            now: HostTime::new(UnixMillis(now_ms), Millis(mono_ms)),
        })
        .expect("écriture locale")
}

/// HLC de l'écriture : au démarrage, les valeurs du journal sont republiées avant elle.
fn written_hlc(output: &Output) -> Hlc {
    output
        .actions
        .iter()
        .find_map(|action| match action {
            Action::Publish(update) if update.value == WRITTEN => Some(update.hlc),
            _ => None,
        })
        .expect("un Publish attendu")
}

fn written_id(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("insertion attendue, obtenu {other:?}"),
    }
}

fn faults(output: &Output) -> Vec<ClockFault> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::ClockFault(fault) => Some(*fault),
            _ => None,
        })
        .collect()
}

fn receive_op(engine: &mut TestEngine, op: &Operation, seed: [u8; 32], now_ms: u64) -> Output {
    receive_dated(engine, op, seed, now_ms, mono_of(now_ms))
}

fn receive_dated(
    engine: &mut TestEngine,
    op: &Operation,
    seed: [u8; 32],
    now_ms: u64,
    mono_ms: u64,
) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: LinkId(7),
            frame: encode_envelope_frame(&sealed(op, seed), 400).expect("tient"),
            now: HostTime::new(UnixMillis(now_ms), Millis(mono_ms)),
        })
        .expect("réception")
}

fn link_up_dated(engine: &mut TestEngine, now_ms: u64, mono_ms: u64) -> Output {
    engine
        .handle(Event::LinkUp {
            link: LinkId(7),
            now: HostTime::new(UnixMillis(now_ms), Millis(mono_ms)),
        })
        .expect("LinkUp")
}

fn state_ahead(seed: [u8; 32], ahead_ms: u64) -> Operation {
    state_at(seed, STATE, raw(NOW_MS + ahead_ms), Vec::new(), vec![1])
}

fn store_with_local_op_at(ms: u64) -> MemStore {
    let mut store = MemStore::new();
    let previous = state_at(LOCAL_SEED, STATE, raw(ms), Vec::new(), vec![1]);
    store
        .insert(verified(&previous, LOCAL_SEED))
        .expect("insertion");
    store
}

#[test]
fn a_rtc_reset_to_1970_at_boot_cannot_move_the_local_clock_back() {
    let mut engine = node_over(store_with_local_op_at(NOW_MS), peers_registry(), |_| {});
    let output = write_at(&mut engine, 5);
    assert!(written_hlc(&output) > Hlc::from_raw(raw(NOW_MS)));
    assert_eq!(
        faults(&output),
        vec![ClockFault::BelowFloor {
            wall: UnixMillis(5),
            floor: UnixMillis(NOW_MS)
        }]
    );
    assert!(faults(&tick(&mut engine, 5, 0)).is_empty());
}

#[test]
fn the_build_epoch_is_a_floor_for_the_local_clock() {
    let mut engine = node_over(MemStore::new(), peers_registry(), |config| {
        config.clock_guard.build_epoch = UnixMillis(NOW_MS);
    });
    let output = write_at(&mut engine, 0);
    assert!(written_hlc(&output) > Hlc::from_raw(raw(NOW_MS)));
}

#[test]
fn a_hostile_state_one_year_ahead_does_not_poison_the_boot() {
    let mut store = MemStore::new();
    let hostile = state_at(
        REFERENCE_SEED,
        "/t1/c42/state/track/9999",
        raw(NOW_MS + 365 * DAY),
        Vec::new(),
        vec![1],
    );
    store
        .insert(verified(&hostile, REFERENCE_SEED))
        .expect("insertion");
    let mut engine = node_over(store, peers_registry(), |_| {});
    let output = write_at(&mut engine, NOW_MS);
    let hlc_ms = written_hlc(&output).to_raw() >> 16;
    assert!((NOW_MS..NOW_MS + 5_000).contains(&hlc_ms), "{hlc_ms}");
    assert!(faults(&tick(&mut engine, NOW_MS, 0)).is_empty());
}

#[test]
fn only_the_local_signer_operations_bound_the_boot_clock_below() {
    let mut store = store_with_local_op_at(NOW_MS - 3 * DAY);
    let other = state_at(
        REFERENCE_SEED,
        "/t1/c42/state/track/9999",
        raw(NOW_MS + DAY),
        Vec::new(),
        vec![1],
    );
    store
        .insert(verified(&other, REFERENCE_SEED))
        .expect("insertion");
    let mut engine = node_over(store, peers_registry(), |_| {});
    let output = write_at(&mut engine, NOW_MS - 2 * DAY);
    let hlc_ms = written_hlc(&output).to_raw() >> 16;
    assert!(hlc_ms < NOW_MS - DAY, "{hlc_ms}");
}

#[test]
fn a_long_power_off_gives_no_fault() {
    for outage in [48 * HOUR, 30 * DAY] {
        let mut engine = node_over(store_with_local_op_at(NOW_MS), peers_registry(), |_| {});
        let later = NOW_MS + outage;
        for step in 0..3 {
            let output = tick(&mut engine, later + step * 1_000, step * 1_000);
            assert!(faults(&output).is_empty(), "{outage} ms, tic {step}");
        }
        let hlc = written_hlc(&write_dated(&mut engine, later + 3_000, 3_000));
        assert!(hlc.to_raw() >> 16 >= later + 3_000);
        assert!(!engine.in_holdover());
    }
}

#[test]
fn a_long_silence_between_two_ticks_that_both_clocks_measured_gives_no_fault() {
    let mut engine = node();
    let (mut wall, mut mono) = (NOW_MS, 10);
    tick(&mut engine, wall, mono);
    for span in [48 * HOUR, 30 * DAY] {
        wall += span;
        mono += span;
        let output = tick(&mut engine, wall, mono);
        assert!(faults(&output).is_empty(), "{span} ms");
        assert!(!engine.in_holdover());
    }
}

#[test]
fn a_sudden_wall_clock_jump_is_caught_by_the_monotonic_time_and_enters_holdover() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    assert!(faults(&tick(&mut engine, NOW_MS + 1_000, 1_000)).is_empty());
    let jumped = tick(&mut engine, NOW_MS + 2_000 + 3 * HOUR, 2_000);
    assert_eq!(
        faults(&jumped),
        vec![ClockFault::Jump {
            deviation_ms: i64::try_from(3 * HOUR).expect("tient")
        }]
    );
    assert!(engine.in_holdover());
    let backwards = tick(&mut engine, NOW_MS, 3_000);
    assert!(faults(&backwards).is_empty());
}

#[test]
fn a_jump_back_is_a_fault_with_a_negative_deviation() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    let output = tick(&mut engine, NOW_MS - 5 * HOUR + 1_000, 1_000);
    assert_eq!(
        faults(&output),
        vec![ClockFault::Jump {
            deviation_ms: -i64::try_from(5 * HOUR).expect("tient")
        }]
    );
}

#[test]
fn local_writes_use_the_time_derived_from_the_monotonic_time_during_holdover() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    tick(&mut engine, NOW_MS + 4 * HOUR + 2_000, 2_000);
    assert!(engine.in_holdover());
    let output = write_dated(&mut engine, NOW_MS + 4 * HOUR + 2_500, 2_500);
    let hlc_ms = written_hlc(&output).to_raw() >> 16;
    assert!(
        (NOW_MS + 2_000..NOW_MS + 2_000 + 5_000).contains(&hlc_ms),
        "{hlc_ms}"
    );
}

#[test]
fn every_event_that_carries_a_time_sees_the_derived_time_during_holdover() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    tick(&mut engine, NOW_MS + 4 * HOUR + 2_000, 2_000);
    let derived_limit = NOW_MS + 2_000 + 600_000;
    let within = obs_at(REFERENCE_SEED, REFERENCE_NAME, raw(derived_limit), vec![1]);
    let beyond = obs_at(
        REFERENCE_SEED,
        REFERENCE_NAME,
        raw(derived_limit + 1),
        vec![1],
    );
    let wall = NOW_MS + 4 * HOUR + 2_000;
    let output = receive_dated(&mut engine, &beyond, REFERENCE_SEED, wall, 2_000);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::Clock(_))]
    ));
    let output = receive_dated(&mut engine, &within, REFERENCE_SEED, wall, 2_000);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
}

const Y2099: u64 = 4_070_908_800_000;

fn jump_fault(wall_ms: u64, mono_ms: u64) -> ClockFault {
    ClockFault::Jump {
        deviation_ms: i64::try_from(wall_ms - NOW_MS - mono_ms).expect("tient"),
    }
}

#[test]
fn a_local_write_right_after_a_jump_to_2099_without_a_tick_is_dated_by_the_derived_time() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    let output = write_dated(&mut engine, Y2099, 2_000);
    assert_eq!(faults(&output), vec![jump_fault(Y2099, 2_000)]);
    assert!(matches!(
        output.actions.first(),
        Some(Action::ClockFault(_))
    ));
    assert!(engine.in_holdover());
    assert_eq!(written_hlc(&output).to_raw() >> 16, NOW_MS + 2_000);
    let next = write_dated(&mut engine, Y2099 + 1_000, 3_000);
    assert!(faults(&next).is_empty());
    assert_eq!(written_hlc(&next).to_raw() >> 16, NOW_MS + 3_000);
}

#[test]
fn a_first_write_after_a_jump_blocks_nothing_once_the_wall_clock_is_confirmed() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    write_dated(&mut engine, Y2099, 2_000);
    engine.confirm_wall_clock(HostTime::new(UnixMillis(NOW_MS + 3_000), Millis(3_000)));
    let hlc_ms = written_hlc(&write_dated(&mut engine, NOW_MS + 4_000, 4_000)).to_raw() >> 16;
    assert!(
        (NOW_MS + 4_000..NOW_MS + 9_000).contains(&hlc_ms),
        "{hlc_ms}"
    );
}

#[test]
fn a_frame_received_right_after_a_jump_to_2099_without_a_tick_is_dated_by_the_derived_time() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    let hour_ahead = obs_at(REFERENCE_SEED, REFERENCE_NAME, raw(NOW_MS + HOUR), vec![1]);
    let output = receive_dated(&mut engine, &hour_ahead, REFERENCE_SEED, Y2099, 2_000);
    assert_eq!(faults(&output), vec![jump_fault(Y2099, 2_000)]);
    assert!(matches!(
        output.actions.first(),
        Some(Action::ClockFault(_))
    ));
    assert!(engine.in_holdover());
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::Clock(HlcError::DriftExceeded { now, .. }))]
            if *now == UnixMillis(NOW_MS + 2_000)
    ));
}

#[derive(Debug)]
struct LinkUpClock(Rc<Cell<Option<Millis>>>);

impl CustodyPolicy for LinkUpClock {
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
        Vec::new()
    }

    fn pending_guardians(&self, _op: &OpId) -> Vec<NodeId> {
        Vec::new()
    }

    fn on_link_up(&mut self, _neighbor: &NodeId, now: Millis) {
        self.0.set(Some(now));
    }
}

#[test]
fn a_link_up_right_after_a_jump_to_2099_without_a_tick_is_dated_by_the_derived_time() {
    let seen = Rc::new(Cell::new(None));
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(LOCAL_SEED),
        peers_registry(),
        EngineConfig::default(),
        LinkUpClock(Rc::clone(&seen)),
        AllowAll,
    );
    let at = |now_ms: u64, mono_ms: u64| HostTime::new(UnixMillis(now_ms), Millis(mono_ms));
    engine
        .handle(Event::Tick { now: at(NOW_MS, 0) })
        .expect("Tick");
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: LinkId(7),
            frame: encode_envelope_frame(
                &sealed(&state_ahead(REFERENCE_SEED, 0), REFERENCE_SEED),
                400,
            )
            .expect("tient"),
            now: at(NOW_MS + 1_000, 1_000),
        })
        .expect("réception");
    let output = engine
        .handle(Event::LinkUp {
            link: LinkId(7),
            now: at(Y2099, 2_000),
        })
        .expect("LinkUp");
    assert_eq!(faults(&output), vec![jump_fault(Y2099, 2_000)]);
    assert!(engine.in_holdover());
    assert_eq!(seen.get(), Some(Millis(NOW_MS + 2_000)));
}

#[test]
fn a_jump_back_is_caught_by_the_next_dated_event_whatever_its_kind() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    let output = write_dated(&mut engine, NOW_MS - 5 * HOUR + 1_000, 1_000);
    assert_eq!(
        faults(&output),
        vec![ClockFault::Jump {
            deviation_ms: -i64::try_from(5 * HOUR).expect("tient")
        }]
    );
    assert_eq!(written_hlc(&output).to_raw() >> 16, NOW_MS + 1_000);
}

#[test]
fn a_jump_caught_by_an_event_is_not_reported_again_by_the_next_tick() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    assert_eq!(faults(&write_dated(&mut engine, Y2099, 2_000)).len(), 1);
    assert!(faults(&tick(&mut engine, Y2099 + 1_000, 3_000)).is_empty());
    assert!(engine.in_holdover());
}

#[test]
fn a_long_silence_that_both_clocks_measured_before_any_dated_event_gives_no_fault() {
    for span in [48 * HOUR, 30 * DAY] {
        let mut engine = node();
        tick(&mut engine, NOW_MS, 0);
        let output = write_dated(&mut engine, NOW_MS + span, span);
        assert!(faults(&output).is_empty(), "écriture après {span} ms");
        let obs = obs_at(REFERENCE_SEED, REFERENCE_NAME, raw(NOW_MS + span), vec![1]);
        let output = receive_dated(
            &mut engine,
            &obs,
            REFERENCE_SEED,
            NOW_MS + span + 5,
            span + 5,
        );
        assert!(faults(&output).is_empty(), "trame après {span} ms");
        let output = link_up_dated(&mut engine, NOW_MS + 2 * span, 2 * span);
        assert!(faults(&output).is_empty(), "lien après {span} ms");
        assert!(!engine.in_holdover());
    }
}

#[test]
fn the_first_dated_event_below_the_floor_is_the_boot_fault_and_the_next_tick_adds_none() {
    let mut engine = node_over(store_with_local_op_at(NOW_MS), peers_registry(), |_| {});
    let output = write_dated(&mut engine, 5, 0);
    assert_eq!(
        faults(&output),
        vec![ClockFault::BelowFloor {
            wall: UnixMillis(5),
            floor: UnixMillis(NOW_MS)
        }]
    );
    assert!(engine.in_holdover());
    assert!(written_hlc(&output) > Hlc::from_raw(raw(NOW_MS)));
    assert!(faults(&tick(&mut engine, 1_005, 1_000)).is_empty());
}

#[test]
fn events_other_than_ticks_never_end_holdover() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    write_dated(&mut engine, NOW_MS + 3 * HOUR, 1_000);
    assert!(engine.in_holdover());
    let obs = obs_at(REFERENCE_SEED, REFERENCE_NAME, raw(NOW_MS), vec![1]);
    for step in 2..10 {
        write_dated(&mut engine, NOW_MS + step * 1_000, step * 1_000);
        receive_dated(
            &mut engine,
            &obs,
            REFERENCE_SEED,
            NOW_MS + step * 1_000,
            step * 1_000,
        );
        link_up_dated(&mut engine, NOW_MS + step * 1_000, step * 1_000);
        assert!(engine.in_holdover(), "événements {step}");
    }
    tick(&mut engine, NOW_MS + 10_000, 10_000);
    tick(&mut engine, NOW_MS + 11_000, 11_000);
    assert!(engine.in_holdover());
    tick(&mut engine, NOW_MS + 12_000, 12_000);
    assert!(!engine.in_holdover());
}

const ORDER: &str = "/t1/c42/order/track/7f3a";

fn failing_write_dated(engine: &mut TestEngine, now_ms: u64, mono_ms: u64) {
    let result = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: name(ORDER),
            priority: Priority::Routine,
            payload: Vec::new(),
        },
        now: HostTime::new(UnixMillis(now_ms), Millis(mono_ms)),
    });
    assert!(matches!(result, Err(EngineError::UnsupportedClass(_))));
}

#[test]
fn a_fault_caught_by_an_event_whose_dispatch_fails_is_reported_by_the_next_event_that_succeeds() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    failing_write_dated(&mut engine, Y2099, 2_000);
    assert!(engine.in_holdover());
    let next = write_dated(&mut engine, Y2099 + 1_000, 3_000);
    assert_eq!(faults(&next), vec![jump_fault(Y2099, 2_000)]);
    assert!(matches!(next.actions.first(), Some(Action::ClockFault(_))));
    assert_eq!(written_hlc(&next).to_raw() >> 16, NOW_MS + 3_000);
    assert!(faults(&write_dated(&mut engine, Y2099 + 2_000, 4_000)).is_empty());
}

#[test]
fn a_fault_kept_by_a_failed_event_is_reported_once_before_the_fault_of_the_event_that_succeeds() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    failing_write_dated(&mut engine, Y2099, 2_000);
    engine.confirm_wall_clock(HostTime::new(UnixMillis(NOW_MS + 3_000), Millis(3_000)));
    let output = write_dated(&mut engine, NOW_MS + 4 * HOUR, 4_000);
    assert_eq!(
        faults(&output),
        vec![
            jump_fault(Y2099, 2_000),
            ClockFault::Jump {
                deviation_ms: i64::try_from(4 * HOUR - 4_000).expect("tient")
            }
        ]
    );
}

#[test]
fn at_most_four_faults_are_kept_while_events_fail_and_the_oldest_are_dropped() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    let mut expected = Vec::new();
    for step in 0..6_u64 {
        let mono = 1_000 * (step + 1);
        engine.confirm_wall_clock(HostTime::new(UnixMillis(NOW_MS + mono), Millis(mono)));
        let jump = 3 * HOUR + step * 1_000;
        failing_write_dated(&mut engine, NOW_MS + mono + 500 + jump, mono + 500);
        expected.push(ClockFault::Jump {
            deviation_ms: i64::try_from(jump).expect("tient"),
        });
    }
    let output = engine
        .handle(Event::LinkDown { link: LinkId(7) })
        .expect("LinkDown");
    assert_eq!(faults(&output), expected[2..].to_vec());
    let again = engine
        .handle(Event::LinkDown { link: LinkId(7) })
        .expect("LinkDown");
    assert!(faults(&again).is_empty());
}

#[test]
fn in_holdover_below_the_floor_an_event_does_not_hide_a_jump_from_the_next_tick() {
    let mut engine = node_over(store_with_local_op_at(NOW_MS), peers_registry(), |config| {
        config.clock_guard.holdover_exit_ticks = NonZeroUsize::new(2).expect("non nul");
    });
    tick(&mut engine, 5, 0);
    tick(&mut engine, NOW_MS + 1_000, 1_000);
    tick(&mut engine, NOW_MS + 2_000, 2_000);
    write_dated(&mut engine, NOW_MS + 3 * HOUR, 3_000);
    tick(&mut engine, NOW_MS + 3 * HOUR + 1_000, 4_000);
    assert!(engine.in_holdover());
    tick(&mut engine, NOW_MS + 3 * HOUR + 2_000, 5_000);
    assert!(engine.in_holdover());
}

#[test]
fn holdover_after_a_jump_ends_once_the_wall_clock_returns_to_the_derived_time() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    tick(&mut engine, NOW_MS + 3 * HOUR + 1_000, 1_000);
    assert!(engine.in_holdover());
    for step in 2..=3 {
        tick(&mut engine, NOW_MS + step * 1_000, step * 1_000);
        assert!(engine.in_holdover(), "tic {step}");
    }
    let output = tick(&mut engine, NOW_MS + 4_000, 4_000);
    assert!(faults(&output).is_empty());
    assert!(!engine.in_holdover());
    let hlc_ms = written_hlc(&write_at(&mut engine, NOW_MS + 4_500)).to_raw() >> 16;
    assert!(
        (NOW_MS + 4_500..NOW_MS + 9_500).contains(&hlc_ms),
        "{hlc_ms}"
    );
}

#[test]
fn a_stable_clock_after_a_jump_to_2099_stays_in_holdover_and_writes_at_the_derived_time() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    tick(&mut engine, NOW_MS + 1_000, 1_000);
    for step in 0..50 {
        tick(&mut engine, Y2099 + step * 1_000, 2_000 + step * 1_000);
        assert!(engine.in_holdover(), "tic {step}");
    }
    let hlc_ms = written_hlc(&write_dated(&mut engine, Y2099 + 50_000, 52_000)).to_raw() >> 16;
    assert!((NOW_MS..NOW_MS + 100_000).contains(&hlc_ms), "{hlc_ms}");
}

#[test]
fn the_host_confirming_the_wall_clock_ends_holdover_forwards_and_backwards() {
    for confirmed in [Y2099, NOW_MS - 8 * HOUR] {
        let mut engine = node();
        write_at(&mut engine, NOW_MS);
        tick(&mut engine, NOW_MS, 0);
        tick(&mut engine, NOW_MS + 3 * HOUR, 1_000);
        assert!(engine.in_holdover());
        engine.confirm_wall_clock(HostTime::new(UnixMillis(confirmed), Millis(2_000)));
        assert!(!engine.in_holdover(), "{confirmed}");
        let written = written_hlc(&write_at(&mut engine, confirmed + 500));
        assert!(written > Hlc::from_raw(raw(NOW_MS)), "{written:?}");
        let obs = obs_at(
            REFERENCE_SEED,
            REFERENCE_NAME,
            raw(confirmed + 1_000),
            vec![1],
        );
        let output = receive_op(&mut engine, &obs, REFERENCE_SEED, confirmed + 1_000);
        assert!(
            matches!(output.ingestions.as_slice(), [Ingestion::Inserted(_)]),
            "{confirmed}"
        );
        assert!(faults(&tick(&mut engine, confirmed + 2_000, 3_500)).is_empty());
    }
}

#[test]
fn the_host_confirmation_forgets_the_retained_evidence() {
    let mut engine = node();
    tick(&mut engine, NOW_MS, 0);
    receive_op(
        &mut engine,
        &state_ahead(REFERENCE_SEED, 7 * HOUR),
        REFERENCE_SEED,
        NOW_MS,
    );
    assert_eq!(engine.clock_evidence_len(), 1);
    engine.confirm_wall_clock(HostTime::new(UnixMillis(NOW_MS + 1_000), Millis(1_000)));
    assert_eq!(engine.clock_evidence_len(), 0);
}

#[test]
fn the_host_confirmation_also_ends_a_holdover_started_below_the_floor() {
    let mut engine = node_over(store_with_local_op_at(NOW_MS), peers_registry(), |_| {});
    tick(&mut engine, 0, 0);
    assert!(engine.in_holdover());
    engine.confirm_wall_clock(HostTime::new(UnixMillis(NOW_MS - 5 * HOUR), Millis(1_000)));
    assert!(!engine.in_holdover());
}

#[test]
fn a_wall_clock_that_stays_below_the_local_hlc_never_ends_holdover() {
    let mut engine = node_over(store_with_local_op_at(NOW_MS), peers_registry(), |_| {});
    tick(&mut engine, 0, 0);
    assert!(engine.in_holdover());
    for step in 1..20 {
        tick(&mut engine, step * 1_000, step * 1_000);
    }
    assert!(engine.in_holdover());
    let hlc_ms = written_hlc(&write_at(&mut engine, 20_000)).to_raw() >> 16;
    assert!(hlc_ms >= NOW_MS + 19_000, "{hlc_ms}");
}

#[test]
fn two_concordant_authors_far_ahead_raise_one_fault_that_is_not_repeated() {
    let mut engine = node();
    let first = receive_op(
        &mut engine,
        &state_ahead(REFERENCE_SEED, 7 * HOUR),
        REFERENCE_SEED,
        NOW_MS,
    );
    assert!(faults(&first).is_empty());
    let second = receive_op(
        &mut engine,
        &state_ahead(OTHER_SEED, 7 * HOUR),
        OTHER_SEED,
        NOW_MS,
    );
    assert_eq!(
        faults(&second),
        vec![ClockFault::LocalLate {
            offset_ms: 7 * HOUR
        }]
    );
    let third = receive_op(
        &mut engine,
        &state_ahead(THIRD_SEED, 7 * HOUR),
        THIRD_SEED,
        NOW_MS,
    );
    assert!(faults(&third).is_empty());
    for step in 0..5 {
        let output = tick(&mut engine, NOW_MS + step * 1_000, step * 1_000);
        assert!(faults(&output).is_empty(), "tic {step}");
    }
}

#[test]
fn a_single_author_however_often_it_writes_is_no_quorum() {
    let mut engine = node();
    for step in 0..4 {
        let op = state_at(
            REFERENCE_SEED,
            STATE,
            raw(NOW_MS + 7 * HOUR + step),
            Vec::new(),
            vec![u8::try_from(step).expect("petit")],
        );
        let output = receive_op(&mut engine, &op, REFERENCE_SEED, NOW_MS);
        assert!(faults(&output).is_empty());
    }
}

#[test]
fn a_local_clock_nine_minutes_late_raises_no_fault_and_ten_minutes_is_still_inside_the_window() {
    let mut engine = node();
    for (seed, ahead) in [
        (REFERENCE_SEED, 10 * MINUTE),
        (OTHER_SEED, 10 * MINUTE),
        (THIRD_SEED, 9 * MINUTE),
    ] {
        let output = receive_op(&mut engine, &state_ahead(seed, ahead), seed, NOW_MS);
        assert!(faults(&output).is_empty());
    }
    assert_eq!(engine.clock_evidence_len(), 0);
}

#[test]
fn a_local_clock_one_hour_late_with_two_authors_raises_the_fault() {
    let mut engine = node();
    let first = receive_op(
        &mut engine,
        &state_ahead(REFERENCE_SEED, HOUR),
        REFERENCE_SEED,
        NOW_MS,
    );
    let second = receive_op(
        &mut engine,
        &state_ahead(OTHER_SEED, HOUR),
        OTHER_SEED,
        NOW_MS,
    );
    assert!(faults(&first).is_empty());
    assert_eq!(
        faults(&second),
        vec![ClockFault::LocalLate { offset_ms: HOUR }]
    );
}

#[test]
fn two_late_authors_beyond_the_obs_window_raise_the_fault_even_when_their_obs_are_refused() {
    let mut engine = node();
    for (seed, expected) in [(REFERENCE_SEED, 0), (OTHER_SEED, 1)] {
        let op = obs_at(seed, REFERENCE_NAME, raw(NOW_MS + 11 * MINUTE), vec![1]);
        let output = receive_op(&mut engine, &op, seed, NOW_MS);
        assert!(matches!(
            output.ingestions.as_slice(),
            [Ingestion::Refused(Refusal::Clock(_))]
        ));
        assert_eq!(faults(&output).len(), expected);
    }
}

#[test]
fn the_late_threshold_follows_the_configured_obs_window() {
    let mut engine = node_over(MemStore::new(), peers_registry(), |config| {
        config.max_clock_drift = ClockDriftMs(2 * MINUTE);
    });
    let mut last = Vec::new();
    for seed in [REFERENCE_SEED, OTHER_SEED] {
        let output = receive_op(&mut engine, &state_ahead(seed, 3 * MINUTE), seed, NOW_MS);
        last = faults(&output);
    }
    assert_eq!(
        last,
        vec![ClockFault::LocalLate {
            offset_ms: 3 * MINUTE
        }]
    );
    let mut default_window = node();
    for seed in [REFERENCE_SEED, OTHER_SEED] {
        let output = receive_op(
            &mut default_window,
            &state_ahead(seed, 3 * MINUTE),
            seed,
            NOW_MS,
        );
        assert!(faults(&output).is_empty());
    }
}

#[test]
fn late_authors_agree_within_one_hundred_seconds_and_not_beyond() {
    let mut agreeing = node();
    receive_op(
        &mut agreeing,
        &state_ahead(REFERENCE_SEED, HOUR),
        REFERENCE_SEED,
        NOW_MS,
    );
    let output = receive_op(
        &mut agreeing,
        &state_ahead(OTHER_SEED, HOUR + 100_000),
        OTHER_SEED,
        NOW_MS,
    );
    assert_eq!(faults(&output).len(), 1);
    let mut apart = node();
    receive_op(
        &mut apart,
        &state_ahead(REFERENCE_SEED, HOUR),
        REFERENCE_SEED,
        NOW_MS,
    );
    let output = receive_op(
        &mut apart,
        &state_ahead(OTHER_SEED, HOUR + 100_001),
        OTHER_SEED,
        NOW_MS,
    );
    assert!(faults(&output).is_empty());
}

#[test]
fn a_card_with_no_saved_clock_reports_the_boot_fault_then_the_late_clock_then_recovers() {
    let saved = NOW_MS - 3 * DAY;
    let mut engine = node_over(store_with_local_op_at(saved), peers_registry(), |_| {});
    assert_eq!(
        faults(&tick(&mut engine, 5, 0)),
        vec![ClockFault::BelowFloor {
            wall: UnixMillis(5),
            floor: UnixMillis(saved)
        }]
    );
    tick(&mut engine, 2_005, 2_000);
    assert!(engine.in_holdover());
    let mut late = Vec::new();
    for seed in [REFERENCE_SEED, OTHER_SEED] {
        let op = obs_at(seed, REFERENCE_NAME, raw(NOW_MS), vec![1]);
        let output = receive_dated(&mut engine, &op, seed, 2_005, 2_000);
        assert!(matches!(
            output.ingestions.as_slice(),
            [Ingestion::Refused(Refusal::Clock(_))]
        ));
        late = faults(&output);
    }
    assert_eq!(
        late,
        vec![ClockFault::LocalLate {
            offset_ms: 3 * DAY - 2_000
        }]
    );
    tick(&mut engine, NOW_MS, 3_000);
    assert!(engine.in_holdover());
    for step in 1..=3 {
        tick(&mut engine, NOW_MS + step * 1_000, 3_000 + step * 1_000);
    }
    assert!(!engine.in_holdover());
    assert_eq!(engine.clock_evidence_len(), 0);
    let op = obs_at(REFERENCE_SEED, REFERENCE_NAME, raw(NOW_MS + 3_000), vec![2]);
    let output = receive_dated(&mut engine, &op, REFERENCE_SEED, NOW_MS + 3_000, 6_000);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
}

#[test]
fn discordant_authors_raise_no_fault_until_two_of_them_agree() {
    let mut engine = node();
    let one = receive_op(
        &mut engine,
        &state_ahead(REFERENCE_SEED, 7 * HOUR),
        REFERENCE_SEED,
        NOW_MS,
    );
    let two = receive_op(
        &mut engine,
        &state_ahead(OTHER_SEED, 20 * HOUR),
        OTHER_SEED,
        NOW_MS,
    );
    assert!(faults(&one).is_empty() && faults(&two).is_empty());
    let agree = state_ahead(THIRD_SEED, 20 * HOUR + 60_000);
    let three = receive_op(&mut engine, &agree, THIRD_SEED, NOW_MS);
    assert_eq!(
        faults(&three),
        vec![ClockFault::LocalLate {
            offset_ms: 20 * HOUR
        }]
    );
}

#[test]
fn late_delivery_of_old_operations_is_no_evidence() {
    let mut engine = node();
    for (seed, behind) in [
        (REFERENCE_SEED, 7 * HOUR),
        (OTHER_SEED, 8 * HOUR),
        (THIRD_SEED, 30 * DAY),
    ] {
        let op = state_at(seed, STATE, raw(NOW_MS - behind), Vec::new(), vec![1]);
        let output = receive_op(&mut engine, &op, seed, NOW_MS);
        assert!(faults(&output).is_empty());
    }
    assert_eq!(engine.clock_evidence_len(), 0);
}

#[test]
fn an_obs_too_far_ahead_is_refused_but_still_counts_as_evidence() {
    let mut engine = node();
    for (seed, expected) in [(REFERENCE_SEED, 0), (OTHER_SEED, 1)] {
        let op = obs_at(seed, REFERENCE_NAME, raw(NOW_MS + 7 * HOUR), vec![1]);
        let output = receive_op(&mut engine, &op, seed, NOW_MS);
        assert!(matches!(
            output.ingestions.as_slice(),
            [Ingestion::Refused(Refusal::Clock(_))]
        ));
        assert_eq!(faults(&output).len(), expected);
    }
}

#[test]
fn an_author_that_is_not_authorized_at_that_time_is_no_evidence() {
    let registry =
        registry_enrolling_with_expiry(&[key(REFERENCE_SEED), key(OTHER_SEED)], raw(NOW_MS + HOUR));
    let mut engine = node_over(MemStore::new(), registry, |_| {});
    for seed in [REFERENCE_SEED, OTHER_SEED] {
        let output = receive_op(&mut engine, &state_ahead(seed, 7 * HOUR), seed, NOW_MS);
        assert!(matches!(
            output.ingestions.as_slice(),
            [Ingestion::Refused(Refusal::Unauthorized { .. })]
        ));
        assert!(faults(&output).is_empty());
    }
    assert_eq!(engine.clock_evidence_len(), 0);
}

#[test]
fn the_evidence_memory_is_bounded_and_forgets_the_oldest_author() {
    let mut engine = node_over(MemStore::new(), peers_registry(), |config| {
        config.clock_guard.evidence_capacity = NonZeroUsize::new(2).expect("non nul");
    });
    for (seed, ahead) in [
        (REFERENCE_SEED, 7 * HOUR),
        (OTHER_SEED, 20 * HOUR),
        (THIRD_SEED, 40 * HOUR),
    ] {
        receive_op(&mut engine, &state_ahead(seed, ahead), seed, NOW_MS);
        assert!(engine.clock_evidence_len() <= 2);
    }
    assert_eq!(engine.clock_evidence_len(), 2);
}

#[test]
fn evidence_expires_and_a_new_quorum_raises_the_fault_again() {
    let mut engine = node_over(MemStore::new(), peers_registry(), |config| {
        config.clock_guard.evidence_ttl = Millis(60_000);
    });
    tick(&mut engine, NOW_MS, 0);
    receive_op(
        &mut engine,
        &state_ahead(REFERENCE_SEED, 7 * HOUR),
        REFERENCE_SEED,
        NOW_MS,
    );
    let first = receive_op(
        &mut engine,
        &state_ahead(OTHER_SEED, 7 * HOUR),
        OTHER_SEED,
        NOW_MS,
    );
    assert_eq!(faults(&first).len(), 1);
    tick(&mut engine, NOW_MS + 61_000, 61_000);
    assert_eq!(engine.clock_evidence_len(), 0);
    let later = NOW_MS + 61_000;
    receive_op(
        &mut engine,
        &state_ahead(REFERENCE_SEED, 7 * HOUR + 61_000),
        REFERENCE_SEED,
        later,
    );
    let again = receive_op(
        &mut engine,
        &state_ahead(OTHER_SEED, 7 * HOUR + 61_000),
        OTHER_SEED,
        later,
    );
    assert_eq!(faults(&again).len(), 1);
}

struct AckFixture {
    engine: TestEngine,
    op: OpId,
    op_hlc: Hlc,
}

fn ack_fixture() -> AckFixture {
    let mut engine = node();
    let output = write_at(&mut engine, NOW_MS);
    AckFixture {
        op: written_id(&output),
        op_hlc: written_hlc(&output),
        engine,
    }
}

fn feed_ack(fixture: &mut AckFixture, guardian: [u8; 32], ack_ms: u64) -> Output {
    let ack = sign_custody_ack(
        Hlc::from_raw(raw(ack_ms)),
        vec![fixture.op.prefix()],
        &signer(guardian),
    )
    .expect("accusé");
    fixture
        .engine
        .handle(Event::FrameReceived {
            peer: NodeId(key(guardian).0),
            from: LinkId(3),
            frame: encode_custody_ack_frame(&ack, 400).expect("tient"),
            now: HostTime::new(UnixMillis(NOW_MS), Millis(0)),
        })
        .expect("réception de l'accusé")
}

#[test]
fn two_guardians_whose_acks_predate_my_operation_by_more_than_the_threshold_raise_the_fault() {
    let mut fixture = ack_fixture();
    assert_eq!(fixture.op_hlc, Hlc::from_raw(raw(NOW_MS)));
    let first = feed_ack(&mut fixture, REFERENCE_SEED, NOW_MS - 7 * HOUR);
    assert!(faults(&first).is_empty());
    let second = feed_ack(&mut fixture, OTHER_SEED, NOW_MS - 7 * HOUR);
    assert_eq!(
        faults(&second),
        vec![ClockFault::LocalEarly {
            offset_ms: 7 * HOUR
        }]
    );
    let third = feed_ack(&mut fixture, THIRD_SEED, NOW_MS - 7 * HOUR);
    assert!(faults(&third).is_empty());
}

#[test]
fn acks_at_the_true_time_after_a_confirmed_correction_do_not_blame_the_corrected_clock() {
    let mut engine = node();
    let early = NOW_MS;
    let truth = NOW_MS - 8 * HOUR;
    tick(&mut engine, early, 0);
    let id = written_id(&write_at(&mut engine, early));
    engine.confirm_wall_clock(HostTime::new(UnixMillis(truth), Millis(1_000)));
    for seed in [REFERENCE_SEED, OTHER_SEED] {
        let ack = sign_custody_ack(
            Hlc::from_raw(raw(truth + 9_000)),
            vec![id.prefix()],
            &signer(seed),
        )
        .expect("accusé");
        let output = engine
            .handle(Event::FrameReceived {
                peer: NodeId(key(seed).0),
                from: LinkId(3),
                frame: encode_custody_ack_frame(&ack, 400).expect("tient"),
                now: HostTime::new(UnixMillis(truth + 9_000), Millis(10_000)),
            })
            .expect("réception");
        assert!(faults(&output).is_empty());
    }
    assert_eq!(engine.clock_evidence_len(), 0);
}

#[test]
fn delayed_acks_are_no_evidence() {
    let mut fixture = ack_fixture();
    for (seed, later) in [
        (REFERENCE_SEED, 7 * HOUR),
        (OTHER_SEED, 30 * DAY),
        (THIRD_SEED, 0),
    ] {
        let output = feed_ack(&mut fixture, seed, NOW_MS + later);
        assert!(faults(&output).is_empty());
    }
    assert_eq!(fixture.engine.clock_evidence_len(), 0);
}

#[test]
fn acks_for_operations_of_other_authors_are_no_evidence() {
    let mut fixture = ack_fixture();
    let foreign = state_at(
        REFERENCE_SEED,
        "/t1/c42/state/track/9999",
        raw(NOW_MS),
        Vec::new(),
        vec![1],
    );
    receive_op(&mut fixture.engine, &foreign, REFERENCE_SEED, NOW_MS);
    let foreign_id = verified(&foreign, REFERENCE_SEED).id();
    for seed in [OTHER_SEED, THIRD_SEED] {
        let ack = sign_custody_ack(
            Hlc::from_raw(raw(NOW_MS - 7 * HOUR)),
            vec![foreign_id.prefix()],
            &signer(seed),
        )
        .expect("accusé");
        let output = fixture
            .engine
            .handle(Event::FrameReceived {
                peer: NodeId(key(seed).0),
                from: LinkId(3),
                frame: encode_custody_ack_frame(&ack, 400).expect("tient"),
                now: HostTime::new(UnixMillis(NOW_MS), Millis(0)),
            })
            .expect("réception");
        assert!(faults(&output).is_empty());
    }
}

#[test]
fn discordant_guardians_raise_no_fault() {
    let mut fixture = ack_fixture();
    let one = feed_ack(&mut fixture, REFERENCE_SEED, NOW_MS - 7 * HOUR);
    let two = feed_ack(&mut fixture, OTHER_SEED, NOW_MS - 30 * HOUR);
    assert!(faults(&one).is_empty() && faults(&two).is_empty());
}

#[test]
fn a_storage_failure_at_construction_is_reported_by_the_first_event_and_retried() {
    let fail = Rc::new(Cell::new(false));
    let flaky = FlakyStore::new(Rc::clone(&fail));
    flaky.fail_scan.set(true);
    let scan = Rc::clone(&flaky.fail_scan);
    let mut engine = Engine::with_access(
        flaky,
        signer(LOCAL_SEED),
        peers_registry(),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let tick = Event::Tick {
        now: HostTime::new(UnixMillis(NOW_MS), Millis(0)),
    };
    assert!(matches!(
        engine.handle(tick.clone()),
        Err(EngineError::Store(_))
    ));
    assert!(matches!(
        engine.handle(tick.clone()),
        Err(EngineError::Store(_))
    ));
    scan.set(false);
    assert!(engine.handle(tick).is_ok());
}

proptest! {
    #[test]
    fn a_wall_clock_that_follows_the_monotonic_time_never_raises_a_fault_on_any_dated_event(
        steps in proptest::collection::vec(
            (1_u64..40 * DAY, -1_000_i64..=1_000_i64, 0_u8..4),
            1..12,
        )
    ) {
        let mut engine = node();
        let (mut wall, mut mono) = (NOW_MS, 0_u64);
        tick(&mut engine, wall, mono);
        for (elapsed, noise, kind) in steps {
            let allowed = 1_000 + elapsed / 1_000;
            let skew = i64::try_from(allowed).expect("tient") * noise / 1_000;
            mono += elapsed;
            wall = wall
                .checked_add(elapsed)
                .and_then(|time| time.checked_add_signed(skew))
                .expect("dans la plage");
            let output = match kind {
                0 => tick(&mut engine, wall, mono),
                1 => write_dated(&mut engine, wall, mono),
                2 => {
                    let obs = obs_at(REFERENCE_SEED, REFERENCE_NAME, raw(wall), vec![1]);
                    receive_dated(&mut engine, &obs, REFERENCE_SEED, wall, mono)
                }
                _ => link_up_dated(&mut engine, wall, mono),
            };
            prop_assert!(faults(&output).is_empty());
            prop_assert!(!engine.in_holdover());
        }
    }

    #[test]
    fn a_jump_beyond_the_tolerance_is_caught_by_whichever_dated_event_comes_first(
        elapsed in 0_u64..40 * DAY,
        jump in 2_000_u64..400 * DAY,
        backwards in any::<bool>(),
        kind in 0_u8..4,
    ) {
        let mut engine = node();
        tick(&mut engine, NOW_MS, 0);
        let allowed = 1_000 + elapsed / 1_000;
        prop_assume!(jump > allowed);
        let wall = if backwards {
            NOW_MS + elapsed - jump
        } else {
            NOW_MS + elapsed + jump
        };
        let output = match kind {
            0 => tick(&mut engine, wall, elapsed),
            1 => write_dated(&mut engine, wall, elapsed),
            2 => {
                let obs = obs_at(REFERENCE_SEED, REFERENCE_NAME, raw(NOW_MS), vec![1]);
                receive_dated(&mut engine, &obs, REFERENCE_SEED, wall, elapsed)
            }
            _ => link_up_dated(&mut engine, wall, elapsed),
        };
        let signed = i64::try_from(jump).expect("tient");
        let deviation_ms = if backwards { -signed } else { signed };
        prop_assert_eq!(faults(&output), vec![ClockFault::Jump { deviation_ms }]);
        prop_assert!(engine.in_holdover());
        let derived = written_hlc(&write_dated(&mut engine, wall, elapsed + 1)).to_raw() >> 16;
        prop_assert_eq!(derived, NOW_MS + elapsed + 1);
    }
}
