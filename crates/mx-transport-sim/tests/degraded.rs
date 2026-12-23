use std::num::NonZeroU64;

use mx_core::Millis;
use mx_ports::Frame;
use mx_transport_sim::{LinkParams, LinkProfile, Permille, Random, Sent, SimLink};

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
