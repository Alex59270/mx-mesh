use std::num::NonZeroU64;

use mx_core::Millis;
use mx_ports::Frame;
use mx_transport_sim::{
    CrossTraffic, GilbertElliott, LinkParams, LinkProfile, Permille, ProfileError, Random, Sent,
    SimLink, Window,
};

struct Fixed(u64);

impl Random for Fixed {
    fn next_u64(&mut self) -> u64 {
        self.0
    }
}

struct Counting(u64);

impl Random for Counting {
    fn next_u64(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }
}

fn frame(len: usize) -> Frame {
    Frame {
        bytes: vec![0; len],
    }
}

fn params(latency: u64, loss: u16) -> LinkParams {
    LinkParams {
        latency: Millis(latency),
        loss: Permille::try_from(loss).expect("au plus 1000"),
    }
}

fn rate(bps: u64) -> NonZeroU64 {
    NonZeroU64::new(bps).expect("non nul")
}

fn slow_link(bps: u64, latency: u64) -> SimLink {
    SimLink::with_profile(
        params(latency, 0),
        LinkProfile::default().rate_bps(rate(bps)),
    )
}

#[test]
fn a_frame_takes_its_serialization_time_before_the_latency() {
    let mut link = slow_link(8_000, 5);
    assert_eq!(
        link.send(Millis(10), frame(10), &mut Fixed(0)),
        Sent::Queued(Millis(25))
    );
    assert_eq!(
        link.send(Millis(10), frame(10), &mut Fixed(0)),
        Sent::Queued(Millis(35))
    );
}

#[test]
fn the_rounding_does_not_accumulate_over_many_small_frames() {
    let mut link = slow_link(3_000, 0);
    let last = (0..3_000)
        .map(|_| link.send(Millis(0), frame(1), &mut Fixed(0)))
        .last();
    assert_eq!(last, Some(Sent::Queued(Millis(8_000))));
}

#[test]
fn the_default_profile_draws_exactly_once_per_frame_and_keeps_the_old_decision() {
    let mut link = SimLink::new(params(2, 300));
    let mut rng = Counting(0);
    let lost: Vec<bool> = (0..10)
        .map(|_| link.send(Millis(0), frame(100), &mut rng) == Sent::Lost)
        .collect();
    assert_eq!(rng.0, 10);
    let expected: Vec<bool> = (1..=10_u64).map(|draw| draw % 1_000 < 300).collect();
    assert_eq!(lost, expected);
}

#[test]
fn a_rate_of_one_bit_per_second_is_not_mistaken_for_a_free_link() {
    let mut link = slow_link(1, 0);
    assert_eq!(
        link.send(Millis(0), frame(1), &mut Fixed(0)),
        Sent::Queued(Millis(8_000))
    );
}

fn bounded_link(bps: u64, queue_bytes: usize) -> SimLink {
    SimLink::with_profile(
        params(0, 0),
        LinkProfile::default()
            .rate_bps(rate(bps))
            .queue_bytes(queue_bytes),
    )
}

#[test]
fn a_full_queue_drops_and_the_bound_counts_bytes_including_the_frame_in_service() {
    let mut link = bounded_link(8_000, 30);
    assert!(matches!(
        link.send(Millis(0), frame(10), &mut Fixed(0)),
        Sent::Queued(_)
    ));
    assert!(matches!(
        link.send(Millis(0), frame(10), &mut Fixed(0)),
        Sent::Queued(_)
    ));
    assert!(matches!(
        link.send(Millis(0), frame(10), &mut Fixed(0)),
        Sent::Queued(_)
    ));
    assert_eq!(link.send(Millis(0), frame(1), &mut Fixed(0)), Sent::Dropped);
}

#[test]
fn a_frame_leaves_the_queue_once_fully_serialized() {
    let mut link = bounded_link(8_000, 10);
    assert!(matches!(
        link.send(Millis(0), frame(10), &mut Fixed(0)),
        Sent::Queued(Millis(10))
    ));
    assert_eq!(link.send(Millis(9), frame(1), &mut Fixed(0)), Sent::Dropped);
    assert_eq!(
        link.send(Millis(10), frame(10), &mut Fixed(0)),
        Sent::Queued(Millis(20))
    );
}

#[test]
fn a_frame_larger_than_the_bound_is_always_dropped() {
    let mut link = bounded_link(8_000, 10);
    assert_eq!(
        link.send(Millis(0), frame(11), &mut Fixed(0)),
        Sent::Dropped
    );
}

#[test]
fn dropped_is_distinct_from_lost_and_a_dropped_frame_still_consumes_its_draw() {
    let mut link = SimLink::with_profile(
        params(0, 500),
        LinkProfile::default().rate_bps(rate(8_000)).queue_bytes(10),
    );
    let mut rng = Counting(0);
    assert_eq!(
        link.send(Millis(0), frame(10), &mut Fixed(999)),
        Sent::Queued(Millis(10))
    );
    assert_eq!(link.send(Millis(0), frame(10), &mut rng), Sent::Dropped);
    assert_eq!(rng.0, 1);
    assert_eq!(link.send(Millis(10), frame(10), &mut Fixed(0)), Sent::Lost);
}

#[test]
fn a_lost_frame_still_occupies_the_antenna_and_the_queue() {
    let mut link = SimLink::with_profile(
        params(0, 500),
        LinkProfile::default().rate_bps(rate(8_000)).queue_bytes(10),
    );
    assert_eq!(link.send(Millis(0), frame(10), &mut Fixed(0)), Sent::Lost);
    assert_eq!(
        link.send(Millis(0), frame(1), &mut Fixed(999)),
        Sent::Dropped
    );
    assert_eq!(
        link.send(Millis(5), frame(10), &mut Fixed(999)),
        Sent::Dropped
    );
    assert_eq!(
        link.send(Millis(10), frame(10), &mut Fixed(999)),
        Sent::Queued(Millis(20))
    );
}

fn permille(value: u16) -> Permille {
    Permille::try_from(value).expect("au plus 1000")
}

fn burst_channel() -> GilbertElliott {
    GilbertElliott {
        mean_good: Millis(50),
        mean_bad: Millis(20),
        loss_good: permille(0),
        loss_bad: permille(1_000),
    }
}

fn burst_link(profile: LinkProfile, seed: u64) -> SimLink {
    SimLink::with_profile(params(0, 0), profile.burst_loss(burst_channel(), seed))
}

fn lost_every(
    link: &mut SimLink,
    step: u64,
    count: u64,
    bytes: usize,
    per_step: usize,
) -> Vec<bool> {
    (0..count)
        .map(|i| {
            let outcomes: Vec<Sent> = (0..per_step)
                .map(|_| link.send(Millis(i * step), frame(bytes), &mut Fixed(0)))
                .collect();
            outcomes[0] == Sent::Lost
        })
        .collect()
}

fn burst_lengths(pattern: &[bool]) -> Vec<usize> {
    let mut lengths = Vec::new();
    let mut run = 0;
    for lost in pattern {
        if *lost {
            run += 1;
        } else if run > 0 {
            lengths.push(run);
            run = 0;
        }
    }
    lengths
}

#[test]
fn bursts_last_the_configured_mean_time_and_follow_the_seed() {
    let pattern = |seed| {
        lost_every(
            &mut burst_link(LinkProfile::default(), seed),
            1,
            50_000,
            1,
            1,
        )
    };
    let first = pattern(3);
    assert_eq!(first, pattern(3));
    assert_ne!(first, pattern(4));
    let lengths = burst_lengths(&first);
    let mean = lengths.iter().sum::<usize>() as f64 / lengths.len() as f64;
    assert!(
        (16.0..=24.0).contains(&mean),
        "durée moyenne de rafale {mean}"
    );
    assert!(lengths.iter().any(|len| *len > 40) && lengths.iter().any(|len| *len < 10));
}

#[test]
fn the_burst_pattern_does_not_depend_on_the_rate_the_frame_size_or_the_number_of_sends() {
    let reference = lost_every(&mut burst_link(LinkProfile::default(), 9), 10, 5_000, 10, 1);
    let mut slow = burst_link(LinkProfile::default().rate_bps(rate(80_000)), 9);
    let mut slower = burst_link(LinkProfile::default().rate_bps(rate(16_000)), 9);
    assert_eq!(reference, lost_every(&mut slow, 10, 5_000, 10, 1));
    assert_eq!(reference, lost_every(&mut slower, 10, 5_000, 1, 1));
    let mut many = burst_link(LinkProfile::default(), 9);
    assert_eq!(reference, lost_every(&mut many, 10, 5_000, 10, 4));
}

#[test]
fn burst_loss_draws_nothing_from_the_callers_generator() {
    let mut link = burst_link(LinkProfile::default(), 1);
    let mut rng = Counting(0);
    for i in 0..100 {
        link.send(Millis(i), frame(1), &mut rng);
    }
    assert_eq!(rng.0, 0);
}

fn window(start: u64, end: u64) -> Window {
    Window::new(Millis(start), Millis(end)).expect("fenêtre non vide")
}

fn windowed(latency: u64, windows: Vec<Window>) -> SimLink {
    SimLink::with_profile(
        params(latency, 0),
        LinkProfile::default()
            .rate_bps(rate(8_000))
            .windows(windows)
            .expect("fenêtres ordonnées"),
    )
}

#[test]
fn a_frame_sent_while_the_link_is_closed_waits_for_the_next_opening() {
    let mut link = windowed(0, vec![window(100, 200)]);
    assert_eq!(
        link.send(Millis(10), frame(1), &mut Fixed(0)),
        Sent::Queued(Millis(101))
    );
    assert!(link.deliver_due(Millis(100)).is_empty());
    assert_eq!(link.deliver_due(Millis(101)), vec![frame(1)]);
}

#[test]
fn a_frame_with_no_later_window_is_lost() {
    let mut link = windowed(0, vec![window(0, 10)]);
    assert_eq!(link.send(Millis(10), frame(1), &mut Fixed(0)), Sent::Lost);
    assert_eq!(link.next_delivery(), None);
}

#[test]
fn a_serialization_cut_by_the_closing_is_lost_and_the_queue_resumes_at_the_next_opening() {
    let mut link = windowed(0, vec![window(0, 10), window(100, 200)]);
    assert_eq!(link.send(Millis(0), frame(20), &mut Fixed(0)), Sent::Lost);
    assert_eq!(
        link.send(Millis(0), frame(1), &mut Fixed(0)),
        Sent::Queued(Millis(101))
    );
}

#[test]
fn a_frame_whose_delivery_falls_outside_a_window_is_lost_and_the_end_is_exclusive() {
    let mut link = windowed(10, vec![window(0, 50)]);
    assert_eq!(
        link.send(Millis(30), frame(1), &mut Fixed(0)),
        Sent::Queued(Millis(41))
    );
    assert_eq!(
        link.send(Millis(38), frame(1), &mut Fixed(0)),
        Sent::Queued(Millis(49))
    );
    assert_eq!(link.send(Millis(39), frame(1), &mut Fixed(0)), Sent::Lost);
}

#[test]
fn windows_must_be_non_empty_ordered_and_disjoint() {
    assert!(Window::new(Millis(5), Millis(5)).is_err());
    assert!(Window::new(Millis(6), Millis(5)).is_err());
    let link = || LinkProfile::default();
    assert!(link().windows(vec![window(0, 10), window(10, 20)]).is_ok());
    assert!(matches!(
        link().windows(vec![window(0, 10), window(9, 20)]),
        Err(ProfileError::Overlap { .. })
    ));
    assert!(link().windows(vec![window(10, 20), window(0, 5)]).is_err());
}

fn with_cross(queue_bytes: usize) -> SimLink {
    SimLink::with_profile(
        params(0, 0),
        LinkProfile::default()
            .rate_bps(rate(8_000))
            .queue_bytes(queue_bytes)
            .cross_traffic(CrossTraffic {
                bytes: 10,
                period: Millis(20),
            })
            .expect("période non nulle"),
    )
}

#[test]
fn concurrent_load_delays_frames_by_occupying_the_shared_queue() {
    let mut link = with_cross(1_000);
    assert_eq!(
        link.send(Millis(19), frame(1), &mut Fixed(0)),
        Sent::Queued(Millis(20))
    );
    assert_eq!(
        link.send(Millis(25), frame(1), &mut Fixed(0)),
        Sent::Queued(Millis(31))
    );
    let mut tie = with_cross(1_000);
    assert_eq!(
        tie.send(Millis(20), frame(1), &mut Fixed(0)),
        Sent::Queued(Millis(31))
    );
}

#[test]
fn concurrent_load_fills_the_bounded_queue_and_causes_drops() {
    let mut link = with_cross(10);
    assert_eq!(
        link.send(Millis(25), frame(1), &mut Fixed(0)),
        Sent::Dropped
    );
    assert_eq!(
        link.send(Millis(30), frame(1), &mut Fixed(0)),
        Sent::Queued(Millis(31))
    );
}

#[test]
fn concurrent_load_is_deterministic_and_draws_nothing() {
    let run = || {
        let mut link = with_cross(25);
        let mut rng = Counting(0);
        let sent: Vec<Sent> = (0..200)
            .map(|i| link.send(Millis(i * 3), frame(2), &mut rng))
            .collect();
        (sent, rng.0)
    };
    let (first, draws) = run();
    assert_eq!(draws, 200);
    assert_eq!(first, run().0);
    assert!(first.contains(&Sent::Dropped));
}

#[test]
fn a_concurrent_load_period_of_zero_is_refused() {
    let cross = CrossTraffic {
        bytes: 10,
        period: Millis(0),
    };
    assert_eq!(
        LinkProfile::default().cross_traffic(cross).err(),
        Some(ProfileError::ZeroPeriod)
    );
}

fn overlap_channel() -> GilbertElliott {
    GilbertElliott {
        mean_good: Millis(2_000),
        mean_bad: Millis(200),
        loss_good: permille(0),
        loss_bad: permille(1_000),
    }
}

fn lost_share(bps: u64, bytes: usize, spacing: u64, count: u64) -> f64 {
    let mut link = SimLink::with_profile(
        params(0, 0),
        LinkProfile::default()
            .rate_bps(rate(bps))
            .burst_loss(overlap_channel(), 11),
    );
    let lost = (0..count)
        .filter(|i| link.send(Millis(i * spacing), frame(bytes), &mut Fixed(0)) == Sent::Lost)
        .count();
    lost as f64 / count as f64
}

#[test]
fn a_slow_frame_suffers_the_bad_state_of_any_moment_of_its_emission() {
    // émission 1,6 s : 1 - 2000/2200 * exp(-1600/2000) = 0,592 ; tolérance 0,03 pour ~20000
    // trames corrélées (écart-type d'environ 0,01)
    let theory = 1.0 - (2_000.0 / 2_200.0) * (-1_600.0_f64 / 2_000.0).exp();
    let share = lost_share(1_000, 200, 1_600, 20_000);
    assert!((share - theory).abs() < 0.03, "{share} contre {theory}");
}

#[test]
fn a_fast_frame_loses_the_fraction_of_time_spent_in_the_bad_state() {
    let share = lost_share(1_000_000, 1, 100, 20_000);
    assert!((share - 200.0 / 2_200.0).abs() < 0.02, "{share}");
}

fn directional_link(seed: u64) -> SimLink {
    SimLink::with_profile(
        params(0, 0),
        LinkProfile::default().burst_loss(burst_channel(), seed),
    )
}

fn outcomes(link: &mut SimLink, other: Option<&mut SimLink>) -> Vec<Sent> {
    let mut other = other;
    (0..3_000)
        .map(|i| {
            if let Some(other) = other.as_deref_mut() {
                other.send(Millis(i), frame(1), &mut Fixed(0));
                other.send(Millis(i), frame(1), &mut Fixed(0));
            }
            link.send(Millis(i), frame(1), &mut Fixed(0))
        })
        .collect()
}

#[test]
fn the_two_directions_are_independent_and_follow_their_own_seed() {
    let alone = outcomes(&mut directional_link(1), None);
    let mut busy_neighbour = directional_link(2);
    assert_eq!(
        alone,
        outcomes(&mut directional_link(1), Some(&mut busy_neighbour))
    );
    assert_ne!(alone, outcomes(&mut directional_link(2), None));
    assert!(alone.contains(&Sent::Lost));
}

#[test]
fn a_queued_burst_frame_takes_the_channel_state_of_its_real_emission() {
    for seed in 0..200 {
        let mut waiting = SimLink::with_profile(
            params(0, 0),
            LinkProfile::default()
                .rate_bps(rate(8_000))
                .burst_loss(burst_channel(), seed),
        );
        waiting.send(Millis(0), frame(40), &mut Fixed(0));
        let second = waiting.send(Millis(0), frame(1), &mut Fixed(0));
        let mut reference = directional_link(seed);
        let expected = reference.send(Millis(40), frame(1), &mut Fixed(0));
        assert_eq!(
            second == Sent::Lost,
            expected == Sent::Lost,
            "graine {seed}"
        );
    }
}
