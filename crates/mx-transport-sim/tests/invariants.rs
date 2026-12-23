use std::num::NonZeroU64;

use mx_core::Millis;
use mx_ports::Frame;
use mx_transport_sim::{
    CrossTraffic, GilbertElliott, LinkParams, LinkProfile, Permille, Sent, SimLink, SplitMix64,
    Window,
};
use proptest::prelude::*;

#[derive(Debug, Clone)]
struct Setup {
    latency: u64,
    loss: u16,
    rate: Option<u64>,
    queue: Option<usize>,
    windows: Vec<(u64, u64)>,
    burst: Option<u64>,
    cross: Option<(usize, u64)>,
    sends: Vec<(u64, usize)>,
    seed: u64,
}

fn setup() -> impl Strategy<Value = Setup> {
    (
        (
            0..30_u64,
            0..=1_000_u16,
            proptest::option::of(1..100_000_u64),
        ),
        (
            proptest::option::of(0..200_usize),
            proptest::collection::vec((0..40_u64, 1..60_u64), 0..4),
            proptest::option::of(any::<u64>()),
            proptest::option::of((1..50_usize, 1..40_u64)),
        ),
        (
            proptest::collection::vec((0..30_u64, 1..40_usize), 1..60),
            any::<u64>(),
        ),
    )
        .prop_map(
            |((latency, loss, rate), (queue, windows, burst, cross), (sends, seed))| Setup {
                latency,
                loss,
                rate,
                queue,
                windows,
                burst,
                cross,
                sends,
                seed,
            },
        )
}

fn ranges_of(setup: &Setup) -> Vec<(u64, u64)> {
    let mut at = 0;
    setup
        .windows
        .iter()
        .map(|(gap, len)| {
            let start = at + gap;
            at = start + len;
            (start, at)
        })
        .collect()
}

fn windows_of(setup: &Setup) -> Vec<Window> {
    ranges_of(setup)
        .into_iter()
        .map(|(start, end)| Window::new(Millis(start), Millis(end)).expect("longueur non nulle"))
        .collect()
}

fn build(setup: &Setup) -> SimLink {
    let mut profile = LinkProfile::default();
    if let Some(rate) = setup.rate {
        profile = profile.rate_bps(NonZeroU64::new(rate).expect("non nul"));
    }
    if let Some(limit) = setup.queue {
        profile = profile.queue_bytes(limit);
    }
    profile = profile
        .windows(windows_of(setup))
        .expect("fenêtres ordonnées");
    if let Some(seed) = setup.burst {
        let permille = |value| Permille::try_from(value).expect("au plus 1000");
        profile = profile.burst_loss(
            GilbertElliott {
                mean_good: Millis(15),
                mean_bad: Millis(5),
                loss_good: permille(50),
                loss_bad: permille(900),
            },
            seed,
        );
    }
    if let Some((bytes, period)) = setup.cross {
        profile = profile
            .cross_traffic(CrossTraffic {
                bytes,
                period: Millis(period),
            })
            .expect("période non nulle");
    }
    let params = LinkParams {
        latency: Millis(setup.latency),
        loss: Permille::try_from(setup.loss).expect("au plus 1000"),
    };
    SimLink::with_profile(params, profile)
}

#[derive(Debug, PartialEq, Eq)]
struct Run {
    outcomes: Vec<Sent>,
    delivered: Vec<(u8, u64)>,
    pending: usize,
}

fn run(setup: &Setup) -> Run {
    let mut link = build(setup);
    let mut rng = SplitMix64::new(setup.seed);
    let mut now = 0;
    let mut outcomes = Vec::new();
    let mut delivered = Vec::new();
    for (index, (dt, len)) in setup.sends.iter().enumerate() {
        now += dt;
        let mut bytes = vec![0; *len];
        bytes[0] = u8::try_from(index).expect("moins de 256 trames");
        outcomes.push(link.send(Millis(now), Frame { bytes }, &mut rng));
        for frame in link.deliver_due(Millis(now)) {
            delivered.push((frame.bytes[0], now));
        }
    }
    Run {
        outcomes,
        delivered,
        pending: link.pending(),
    }
}

proptest! {
    #[test]
    fn deliveries_keep_the_send_order_and_stay_inside_the_windows(setup in setup()) {
        let result = run(&setup);
        let queued: Vec<(u8, u64)> = result
            .outcomes
            .iter()
            .enumerate()
            .filter_map(|(index, sent)| match sent {
                Sent::Queued(at) => Some((u8::try_from(index).expect("petit"), at.0)),
                _ => None,
            })
            .collect();
        prop_assert!(queued.windows(2).all(|pair| pair[0].1 <= pair[1].1));
        let ids: Vec<u8> = result.delivered.iter().map(|(id, _)| *id).collect();
        let expected: Vec<u8> = queued.iter().take(ids.len()).map(|(id, _)| *id).collect();
        prop_assert_eq!(ids, expected);
        for (id, when) in &result.delivered {
            let at = queued.iter().find(|(queued_id, _)| queued_id == id).map(|(_, at)| *at);
            prop_assert!(at.is_some_and(|at| at <= *when));
        }
        let ranges = ranges_of(&setup);
        if !ranges.is_empty() {
            prop_assert!(queued.iter().all(|(_, t)| ranges.iter().any(|(s, e)| s <= t && t < e)));
        }
    }

    #[test]
    fn every_frame_is_delivered_lost_dropped_or_pending(setup in setup()) {
        let result = run(&setup);
        let count = |wanted: fn(&Sent) -> bool| result.outcomes.iter().filter(|s| wanted(s)).count();
        let lost = count(|s| matches!(s, Sent::Lost));
        let dropped = count(|s| matches!(s, Sent::Dropped));
        prop_assert_eq!(setup.sends.len(), result.delivered.len() + lost + dropped + result.pending);
        if setup.queue.is_none() {
            prop_assert_eq!(dropped, 0);
        }
    }

    #[test]
    fn a_fixed_seed_gives_the_same_run(setup in setup()) {
        prop_assert_eq!(run(&setup), run(&setup));
    }
}
