//! Occupation de la file de service : tenue à jour sans la recalculer à chaque trame.

use std::num::NonZeroU64;

use mx_core::Millis;
use mx_ports::Frame;
use mx_transport_sim::{CrossTraffic, LinkParams, LinkProfile, Permille, Random, Sent, SimLink};

struct Fixed;

impl Random for Fixed {
    fn next_u64(&mut self) -> u64 {
        999
    }
}

fn params() -> LinkParams {
    LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(0).expect("au plus 1000"),
    }
}

fn frame(len: usize) -> Frame {
    Frame {
        bytes: vec![0; len],
    }
}

fn rate(bps: u64) -> NonZeroU64 {
    NonZeroU64::new(bps).expect("non nul")
}

#[test]
fn cross_traffic_frames_of_any_size_do_not_overflow_the_occupation() {
    let profile = LinkProfile::default()
        .rate_bps(rate(1_000))
        .cross_traffic(CrossTraffic {
            bytes: usize::MAX,
            period: Millis(1_000),
        })
        .expect("période non nulle");
    let mut link = SimLink::with_profile(params(), profile);
    let sent = link.send(Millis(10_000), frame(10), &mut Fixed);
    assert!(matches!(sent, Sent::Queued(_)), "{sent:?}");
}

#[test]
fn a_saturated_link_without_a_bound_serves_its_cross_traffic_in_linear_time() {
    let profile = LinkProfile::default()
        .rate_bps(rate(1_000))
        .cross_traffic(CrossTraffic {
            bytes: 100,
            period: Millis(10),
        })
        .expect("période non nulle");
    let mut link = SimLink::with_profile(params(), profile);
    let sent = link.send(Millis(1_800_000), frame(10), &mut Fixed);
    assert!(matches!(sent, Sent::Queued(_)), "{sent:?}");
}

#[test]
fn the_bound_counts_the_bytes_still_in_the_queue_and_forgets_those_served() {
    let profile = LinkProfile::default()
        .rate_bps(rate(8_000))
        .queue_bytes(250);
    let mut link = SimLink::with_profile(params(), profile);
    assert!(matches!(
        link.send(Millis(0), frame(100), &mut Fixed),
        Sent::Queued(_)
    ));
    assert!(matches!(
        link.send(Millis(0), frame(100), &mut Fixed),
        Sent::Queued(_)
    ));
    assert_eq!(link.send(Millis(0), frame(100), &mut Fixed), Sent::Dropped);
    assert!(matches!(
        link.send(Millis(150), frame(100), &mut Fixed),
        Sent::Queued(_)
    ));
    assert_eq!(
        link.send(Millis(150), frame(100), &mut Fixed),
        Sent::Dropped
    );
    assert!(matches!(
        link.send(Millis(10_000), frame(250), &mut Fixed),
        Sent::Queued(_)
    ));
}
