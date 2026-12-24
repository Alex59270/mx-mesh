//! Horloges par nœud : mural et monotone séparés, conversion inverse des échéances.

use mx_core::{Millis, UnixMillis};
use mx_sim::clock::{ClockError, NodeClock};
use mx_sim::START;
use proptest::prelude::*;

fn at(offset: u64) -> UnixMillis {
    UnixMillis(START.0 + offset)
}

#[test]
fn identity_clock_reads_the_global_time_on_both_domains() {
    let clock = NodeClock::identity();
    let host = clock.host_time(at(1234));
    assert_eq!(host.unix, at(1234));
    assert_eq!(host.monotonic, Millis(at(1234).0));
    assert_eq!(clock.global_for_wall(at(50), at(10)), Some(at(50)));
    assert_eq!(clock.global_for_wall(at(5), at(10)), Some(at(10)));
}

#[test]
fn offset_shifts_only_the_wall_clock() {
    let clock = NodeClock::identity().with_offset(5_000);
    assert_eq!(clock.wall(at(100)), at(5_100));
    assert_eq!(clock.monotonic(at(100)), Millis(at(100).0));
    assert_eq!(clock.global_for_wall(at(10_000), at(0)), Some(at(5_000)));
}

#[test]
fn drift_is_floored_and_a_negative_drift_rounds_down() {
    let fast = NodeClock::identity().with_drift_ppm(1_000).expect("dérive");
    assert_eq!(fast.wall(at(1_000_000)), at(1_001_000));
    assert_eq!(fast.monotonic(at(1_000_000)), Millis(at(1_001_000).0));
    let slow = NodeClock::identity().with_drift_ppm(-500).expect("dérive");
    assert_eq!(slow.wall(at(3_999)), at(3_997));
    assert_eq!(slow.wall(at(4_000)), at(3_998));
    assert_eq!(slow.global_for_wall(at(3_997), at(0)), Some(at(3_999)));
    assert_eq!(slow.global_for_wall(at(3_998), at(0)), Some(at(4_000)));
}

#[test]
fn drift_of_minus_one_million_ppm_is_refused() {
    assert_eq!(
        NodeClock::identity()
            .with_drift_ppm(-1_000_000)
            .unwrap_err(),
        ClockError::Drift(-1_000_000)
    );
}

#[test]
fn a_backward_jump_moves_the_wall_clock_but_not_the_monotonic_one() {
    let clock = NodeClock::identity().with_jump(at(10_000), -4_000);
    assert_eq!(clock.wall(at(9_999)), at(9_999));
    assert_eq!(clock.wall(at(10_000)), at(6_000));
    assert_eq!(clock.monotonic(at(10_000)), Millis(at(10_000).0));
    assert_eq!(clock.global_for_wall(at(8_000), at(9_000)), Some(at(9_000)));
    assert_eq!(
        clock.global_for_wall(at(8_000), at(10_500)),
        Some(at(12_000))
    );
}

#[test]
fn a_sleep_stops_neither_clock_but_makes_the_node_inactive() {
    let clock = NodeClock::identity()
        .with_sleep(at(1_000), at(3_000))
        .expect("veille");
    assert_eq!(clock.wall(at(5_000)), at(5_000));
    assert_eq!(clock.monotonic(at(5_000)), Millis(at(5_000).0));
    assert!(!clock.is_asleep(at(999)));
    assert!(clock.is_asleep(at(1_000)));
    assert!(clock.is_asleep(at(2_999)));
    assert!(!clock.is_asleep(at(3_000)));
    assert_eq!(clock.awake_at(at(2_000)), at(3_000));
    assert_eq!(clock.awake_at(at(500)), at(500));
    assert_eq!(
        NodeClock::identity().with_sleep(at(7), at(7)).unwrap_err(),
        ClockError::EmptySleep {
            start: at(7).0,
            end: at(7).0
        }
    );
}

#[test]
fn adjacent_sleeps_chain_to_the_last_wake_up() {
    let clock = NodeClock::identity()
        .with_sleep(at(10), at(20))
        .expect("veille")
        .with_sleep(at(20), at(30))
        .expect("veille");
    assert_eq!(clock.awake_at(at(15)), at(30));
}

fn clock_strategy() -> impl Strategy<Value = NodeClock> {
    (
        -2_000i64..2_000,
        -900_000i32..900_000,
        proptest::collection::vec((0u64..3_000, -2_000i64..2_000), 0..3),
        proptest::collection::vec((0u64..3_000, 1u64..800), 0..2),
    )
        .prop_map(|(offset, ppm, jumps, sleeps)| {
            let mut clock = NodeClock::identity()
                .with_offset(offset)
                .with_drift_ppm(ppm)
                .expect("dérive");
            for (when, delta) in jumps {
                clock = clock.with_jump(at(when), delta);
            }
            for (start, length) in sleeps {
                clock = clock
                    .with_sleep(at(start), at(start + length))
                    .expect("veille");
            }
            clock
        })
}

proptest! {
    #[test]
    fn inverse_is_the_first_instant_the_wall_clock_reaches_the_target(
        clock in clock_strategy(),
        from in 0u64..3_000,
        target in 0u64..6_000,
    ) {
        let wall = at(target);
        let found = clock.global_for_wall(wall, at(from)).expect("atteint");
        prop_assert!(found.0 >= at(from).0);
        prop_assert!(clock.wall(found).0 >= wall.0);
        for global in at(from).0..found.0 {
            prop_assert!(clock.wall(UnixMillis(global)).0 < wall.0, "g={global}");
        }
    }

    #[test]
    fn a_deadline_just_past_the_current_reading_is_strictly_in_the_future(
        clock in clock_strategy(),
        now in 0u64..3_000,
    ) {
        let reading = clock.wall(at(now));
        let next = clock
            .global_for_wall(UnixMillis(reading.0 + 1), at(now))
            .expect("atteint");
        prop_assert!(next.0 > at(now).0);
    }

    #[test]
    fn monotonic_reading_never_decreases(
        clock in clock_strategy(),
        start in 0u64..6_000,
        step in 1u64..500,
    ) {
        prop_assert!(clock.monotonic(at(start + step)).0 >= clock.monotonic(at(start)).0);
    }
}
