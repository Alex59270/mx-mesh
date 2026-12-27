//! Canal radio partagé : une émission à la fois, tourniquet par nœud.

use std::num::NonZeroU64;

use mx_core::Millis;
use mx_ports::Frame;
use mx_transport_sim::{
    Channel, ChannelError, CrossTraffic, LinkParams, LinkProfile, Permille, Random, Sent, SimLink,
    Station, Window,
};
use proptest::prelude::*;

struct Fixed;

impl Random for Fixed {
    fn next_u64(&mut self) -> u64 {
        999
    }
}

fn params(loss: u16) -> LinkParams {
    LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(loss).expect("au plus 1000"),
    }
}

/// 8 000 bit/s : un octet par milliseconde.
fn profile(bps: u64) -> LinkProfile {
    LinkProfile::default().rate_bps(NonZeroU64::new(bps).expect("non nul"))
}

fn link() -> SimLink {
    SimLink::with_profile(params(0), profile(8_000))
}

fn frame(len: usize, tag: u8) -> Frame {
    Frame {
        bytes: vec![tag; len],
    }
}

fn window(start: u64, end: u64) -> Window {
    Window::new(Millis(start), Millis(end)).expect("fenêtre")
}

fn submit(channel: &mut Channel, link: &mut SimLink, at: u64, len: usize) -> Sent {
    channel
        .submit(link, Millis(at), frame(len, 0), &mut Fixed)
        .expect("lien partageable")
}

/// Une émission : (instant de l'arbitrage, rang du lien, sort).
type Run = Vec<(u64, usize, Sent)>;

fn drain(channel: &mut Channel, links: &mut [(Station, &mut SimLink)]) -> Run {
    let mut run = Vec::new();
    while let Some(at) = channel.next_start(links.iter().map(|(_, link)| &**link)) {
        let emission = channel.start(at, links).expect("une émission est due");
        run.push((at.0, emission.position, emission.sent));
        assert!(run.len() <= 1_000, "le canal ne se vide pas");
    }
    run
}

fn queued(at: u64) -> Sent {
    Sent::Queued(Millis(at))
}

#[test]
fn two_stations_that_emit_together_share_the_rate_one_frame_each_in_turn() {
    let (mut channel, mut a, mut b) = (Channel::default(), link(), link());
    for _ in 0..4 {
        assert_eq!(submit(&mut channel, &mut a, 0, 100), Sent::Waiting);
    }
    for _ in 0..4 {
        assert_eq!(submit(&mut channel, &mut b, 1, 100), Sent::Waiting);
    }
    let run = drain(
        &mut channel,
        &mut [(Station(0), &mut a), (Station(1), &mut b)],
    );
    let order: Vec<usize> = run.iter().map(|(_, position, _)| *position).collect();
    assert_eq!(order, [0, 1, 0, 1, 0, 1, 0, 1]);
    let delivered: Vec<Sent> = run.iter().map(|(.., sent)| *sent).collect();
    let expected: Vec<Sent> = (1..=8).map(|n| queued(n * 100 + 5)).collect();
    assert_eq!(delivered, expected);
}

#[test]
fn link_ready_comes_at_the_real_end_of_the_emission() {
    let (mut channel, mut a, mut b) = (Channel::default(), link(), link());
    submit(&mut channel, &mut a, 0, 100);
    submit(&mut channel, &mut b, 0, 30);
    assert_eq!(b.next_ready(), None, "rien avant d'avoir émis");
    drain(
        &mut channel,
        &mut [(Station(0), &mut a), (Station(1), &mut b)],
    );
    assert_eq!(a.next_ready(), Some(Millis(100)));
    assert_eq!(b.next_ready(), Some(Millis(130)));
    assert_eq!(b.drain_ready(Millis(130)), 30);
}

#[test]
fn a_station_with_two_links_has_one_turn_not_two() {
    let mut channel = Channel::default();
    let (mut first, mut second, mut other) = (link(), link(), link());
    for link in [&mut first, &mut second, &mut other] {
        submit(&mut channel, link, 0, 10);
        submit(&mut channel, link, 0, 10);
    }
    let run = drain(
        &mut channel,
        &mut [
            (Station(0), &mut first),
            (Station(0), &mut second),
            (Station(1), &mut other),
        ],
    );
    let order: Vec<usize> = run.iter().map(|(_, position, _)| *position).collect();
    assert_eq!(order, [0, 2, 0, 2, 1, 1]);
}

#[test]
fn inside_one_station_the_oldest_submitted_frame_goes_first_whatever_its_link() {
    let mut channel = Channel::default();
    let (mut first, mut second) = (link(), link());
    submit(&mut channel, &mut second, 0, 10);
    submit(&mut channel, &mut first, 0, 10);
    submit(&mut channel, &mut second, 0, 10);
    let run = drain(
        &mut channel,
        &mut [(Station(0), &mut first), (Station(0), &mut second)],
    );
    let order: Vec<usize> = run.iter().map(|(_, position, _)| *position).collect();
    assert_eq!(order, [1, 0, 1]);
}

#[test]
fn the_turn_starts_at_the_lowest_station_then_goes_up_and_wraps() {
    let mut channel = Channel::default();
    let (mut a, mut b, mut c) = (link(), link(), link());
    submit(&mut channel, &mut c, 0, 10);
    submit(&mut channel, &mut b, 0, 10);
    let mut links = [
        (Station(3), &mut a),
        (Station(5), &mut b),
        (Station(9), &mut c),
    ];
    let first = channel.start(Millis(0), &mut links).expect("due");
    assert_eq!(first.position, 1, "station 5, la plus basse en attente");
    submit(&mut channel, links[0].1, 1, 10);
    submit(&mut channel, links[1].1, 1, 10);
    let order: Vec<usize> = drain(&mut channel, &mut links)
        .iter()
        .map(|(_, position, _)| *position)
        .collect();
    assert_eq!(order, [2, 0, 1], "9 après 5, puis retour à 3");
}

#[test]
fn a_frame_waiting_before_the_release_beats_one_arriving_in_the_same_millisecond() {
    let mut channel = Channel::default();
    let slow = || SimLink::with_profile(params(0), profile(9_600));
    let (mut a, mut b, mut c) = (slow(), slow(), slow());
    submit(&mut channel, &mut b, 0, 200);
    submit(&mut channel, &mut a, 1, 200);
    let mut links = [
        (Station(0), &mut a),
        (Station(1), &mut b),
        (Station(2), &mut c),
    ];
    assert_eq!(
        channel.start(Millis(0), &mut links).expect("due").position,
        1
    );
    // 200 o à 9 600 bit/s finissent à 166,67 ms : `c` arrive après la libération.
    submit(&mut channel, links[2].1, 167, 200);
    let run = drain(&mut channel, &mut links);
    assert_eq!(run[0], (167, 0, queued(334 + 5)));
    assert_eq!(run[1], (334, 2, queued(500 + 5)));
}

#[test]
fn each_direction_keeps_its_own_rate() {
    let (mut channel, mut fast, mut slow) = (
        Channel::default(),
        SimLink::with_profile(params(0), profile(16_000)),
        SimLink::with_profile(params(0), profile(4_000)),
    );
    submit(&mut channel, &mut fast, 0, 100);
    submit(&mut channel, &mut slow, 0, 100);
    let run = drain(
        &mut channel,
        &mut [(Station(0), &mut fast), (Station(1), &mut slow)],
    );
    assert_eq!(run, [(0, 0, queued(55)), (50, 1, queued(255))]);
}

#[test]
fn a_lost_frame_still_occupies_the_channel() {
    let mut channel = Channel::default();
    let mut a = SimLink::with_profile(params(1_000), profile(8_000));
    let mut b = link();
    submit(&mut channel, &mut a, 0, 100);
    submit(&mut channel, &mut b, 0, 100);
    let run = drain(
        &mut channel,
        &mut [(Station(0), &mut a), (Station(1), &mut b)],
    );
    assert_eq!(run, [(0, 0, Sent::Lost), (100, 1, queued(205))]);
}

#[test]
fn the_queue_bound_counts_the_waiting_frames_and_the_one_on_air() {
    let mut channel = Channel::default();
    let mut a = SimLink::with_profile(params(0), profile(8_000).queue_bytes(200));
    assert_eq!(submit(&mut channel, &mut a, 0, 100), Sent::Waiting);
    assert_eq!(submit(&mut channel, &mut a, 0, 100), Sent::Waiting);
    assert_eq!(submit(&mut channel, &mut a, 0, 1), Sent::Dropped);
    channel
        .start(Millis(0), &mut [(Station(0), &mut a)])
        .expect("due");
    assert_eq!(submit(&mut channel, &mut a, 99, 1), Sent::Dropped);
    assert_eq!(submit(&mut channel, &mut a, 100, 100), Sent::Waiting);
    assert_eq!(a.pending(), 3, "une à l'antenne, deux en attente");
}

#[test]
fn a_closed_link_waits_for_its_window_without_holding_the_channel() {
    let mut channel = Channel::default();
    let later = profile(8_000)
        .windows(vec![window(1_000, 2_000)])
        .expect("fenêtres");
    let mut a = SimLink::with_profile(params(0), later);
    let mut b = link();
    submit(&mut channel, &mut a, 0, 100);
    submit(&mut channel, &mut b, 0, 100);
    let run = drain(
        &mut channel,
        &mut [(Station(0), &mut a), (Station(1), &mut b)],
    );
    assert_eq!(run, [(0, 1, queued(105)), (1_000, 0, queued(1_105))]);
}

#[test]
fn a_window_that_closes_for_good_loses_the_frame_without_air_time_nor_turn() {
    let mut channel = Channel::default();
    let short = profile(8_000)
        .windows(vec![window(0, 150)])
        .expect("fenêtres");
    let mut a = SimLink::with_profile(params(0), short);
    let (mut b, mut c) = (link(), link());
    submit(&mut channel, &mut c, 0, 200);
    let mut links = [
        (Station(2), &mut a),
        (Station(0), &mut c),
        (Station(3), &mut b),
    ];
    channel.start(Millis(0), &mut links).expect("due");
    assert_eq!(submit(&mut channel, links[0].1, 10, 100), Sent::Waiting);
    submit(&mut channel, links[2].1, 10, 100);
    let run = drain(&mut channel, &mut links);
    assert_eq!(run, [(200, 0, Sent::Lost), (200, 2, queued(305))]);
    assert_eq!(links[0].1.pending(), 0);
    assert_eq!(links[0].1.next_ready(), Some(Millis(200)));
    assert_eq!(submit(&mut channel, links[0].1, 400, 100), Sent::Lost);
}

#[test]
fn a_frame_cut_by_the_closing_window_holds_the_channel_until_it_closes() {
    let mut channel = Channel::default();
    let short = profile(8_000)
        .windows(vec![window(0, 40)])
        .expect("fenêtres");
    let mut a = SimLink::with_profile(params(0), short);
    let mut b = link();
    submit(&mut channel, &mut a, 0, 100);
    submit(&mut channel, &mut b, 0, 10);
    let run = drain(
        &mut channel,
        &mut [(Station(0), &mut a), (Station(1), &mut b)],
    );
    assert_eq!(run, [(0, 0, Sent::Lost), (40, 1, queued(55))]);
}

#[test]
fn a_removed_link_gives_back_its_waiting_frames_and_the_one_on_air_stays_on_air() {
    let mut channel = Channel::default();
    let (mut a, mut b) = (link(), link());
    channel
        .submit(&mut a, Millis(0), frame(100, 1), &mut Fixed)
        .expect("partageable");
    channel
        .submit(&mut a, Millis(0), frame(100, 2), &mut Fixed)
        .expect("partageable");
    submit(&mut channel, &mut b, 0, 100);
    channel
        .start(Millis(0), &mut [(Station(0), &mut a), (Station(1), &mut b)])
        .expect("due");
    assert_eq!(a.into_undelivered(), [frame(100, 1), frame(100, 2)]);
    let run = drain(&mut channel, &mut [(Station(1), &mut b)]);
    assert_eq!(run, [(100, 0, queued(205))]);
}

#[test]
fn a_link_without_rate_or_with_cross_traffic_is_refused_on_a_channel() {
    let cross = profile(8_000)
        .cross_traffic(CrossTraffic {
            bytes: 10,
            period: Millis(10),
        })
        .expect("période");
    for (refused, error) in [
        (LinkProfile::default(), ChannelError::NoRate),
        (cross, ChannelError::CrossTraffic),
    ] {
        assert_eq!(refused.check_shared(), Err(error));
        let mut link = SimLink::with_profile(params(0), refused);
        let sent = Channel::default().submit(&mut link, Millis(0), frame(1, 0), &mut Fixed);
        assert_eq!(sent, Err(error));
        assert_eq!(link.pending(), 0);
    }
    assert_eq!(profile(1).check_shared(), Ok(()));
}

#[test]
fn nothing_starts_before_its_time() {
    let (mut channel, mut a) = (Channel::default(), link());
    submit(&mut channel, &mut a, 50, 10);
    assert_eq!(channel.next_start([&a]), Some(Millis(50)));
    assert_eq!(channel.start(Millis(49), &mut [(Station(0), &mut a)]), None);
    assert!(channel
        .start(Millis(50), &mut [(Station(0), &mut a)])
        .is_some());
    assert_eq!(channel.next_start([&a]), None);
}

proptest! {
    /// Quels que soient les tailles, les débits et les instants, les émissions ne se chevauchent
    /// jamais et toute trame acceptée est émise une fois.
    #[test]
    fn emissions_never_overlap_and_every_accepted_frame_goes_on_air(
        submissions in proptest::collection::vec((0usize..3, 1usize..300, 0u64..200), 1..40),
        rates in (1_000u64..40_000, 1_000u64..40_000, 1_000u64..40_000),
    ) {
        let rates = [rates.0, rates.1, rates.2];
        let mut links: Vec<SimLink> = rates
            .iter()
            .map(|&bps| SimLink::with_profile(params(0), profile(bps)))
            .collect();
        let mut channel = Channel::default();
        let mut submissions = submissions;
        submissions.sort_by_key(|(.., at)| *at);
        let mut lengths = vec![Vec::new(); 3];
        for &(which, len, at) in &submissions {
            submit(&mut channel, &mut links[which], at, len);
            lengths[which].push(len);
        }
        let mut ports: Vec<(Station, &mut SimLink)> = links
            .iter_mut()
            .enumerate()
            .map(|(station, link)| (Station(station), link))
            .collect();
        let run = drain(&mut channel, &mut ports);
        prop_assert_eq!(run.len(), submissions.len());
        let mut next = [0usize; 3];
        let mut end = 0.0f64;
        for (_, position, sent) in run {
            let len = lengths[position][next[position]];
            next[position] += 1;
            let Sent::Queued(Millis(delivery)) = sent else {
                return Err(TestCaseError::fail("trame non livrée"));
            };
            let air = len as f64 * 8_000.0 / rates[position] as f64;
            prop_assert!((delivery - 5) as f64 >= end + air - 1e-6);
            end += air;
        }
    }
}
