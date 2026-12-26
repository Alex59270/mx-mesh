//! Radio LoRa de Meshtastic : temps d'antenne, canal partagé, rediffusion et quota.

use mx_core::Millis;
use mx_ports::Frame;
use mx_transport_sim::{
    Channel, ChannelError, HopLimit, HopLimitError, LinkParams, LinkProfile, Lora, LoraChannel,
    LoraPreset, Micros, Path, PathId, Permille, Random, SealingError, Sent, SimLink, Station,
    Transmission, TransmissionKind, Window, MAX_PAYLOAD, QUOTA_PER_HOUR,
};
use proptest::prelude::*;

struct Fixed;

impl Random for Fixed {
    fn next_u64(&mut self) -> u64 {
        999
    }
}

struct Draw(u64);

impl Random for Draw {
    fn next_u64(&mut self) -> u64 {
        self.0
    }
}

const SHORT: Lora = Lora::new(LoraPreset::ShortFast);

fn params(loss: u16) -> LinkParams {
    LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(loss).expect("au plus 1000"),
    }
}

fn link(loss: u16) -> SimLink {
    SimLink::with_profile(params(loss), LinkProfile::default().lora(SHORT))
}

fn frame(len: usize) -> Frame {
    Frame {
        bytes: vec![7; len],
    }
}

/// Liens d'un canal : (émetteur, destinataire, lien).
struct Net(Vec<(usize, usize, SimLink)>);

impl Net {
    fn new(senses: &[(usize, usize, u16)]) -> Self {
        Self(
            senses
                .iter()
                .map(|&(from, to, loss)| (from, to, link(loss)))
                .collect(),
        )
    }

    fn submit(&mut self, channel: &mut LoraChannel, path: usize, at: u64, len: usize) -> Sent {
        channel
            .submit(&mut self.0[path].2, Millis(at), frame(len), &mut Fixed)
            .expect("lien radio")
    }

    fn next(&self, channel: &LoraChannel) -> Option<Millis> {
        channel.next_start(self.0.iter().map(|(from, _, link)| (Station(*from), link)))
    }

    fn start(&mut self, channel: &mut LoraChannel, at: Millis) -> Option<Transmission> {
        let mut paths: Vec<Path<'_>> = self
            .0
            .iter_mut()
            .enumerate()
            .map(|(id, (from, to, link))| Path {
                id: PathId(id),
                from: Station(*from),
                to: Station(*to),
                listening: true,
                link,
            })
            .collect();
        channel.start(at, &mut paths, &mut Fixed)
    }

    /// (instant de l'arbitrage, émission), jusqu'à ce que le canal se taise.
    fn drain(&mut self, channel: &mut LoraChannel) -> Vec<(u64, Transmission)> {
        let mut run = Vec::new();
        while let Some(at) = self.next(channel) {
            let sent = self.start(channel, at).expect("une émission est due");
            run.push((at.0, sent));
            assert!(run.len() <= 4_000, "le canal ne se vide pas");
        }
        run
    }
}

fn channel(hops: u8) -> LoraChannel {
    LoraChannel::new(SHORT, HopLimit::try_from(hops).expect("au plus 7"))
}

// Valeurs calculées hors du code avec la formule de Semtech (AN1200.13 et fiche SX1276,
// §4.1.1.7) : 250 kHz, préambule de 16 symboles, codage 4/5, en-tête explicite, CRC. Un paquet
// vaut la trame plus 22 o.

#[test]
fn a_short_fast_packet_takes_the_airtime_of_the_semtech_formula() {
    let radio = Lora::new(LoraPreset::ShortFast);
    for (frame, airtime) in [
        (0, 32_384),
        (1, 34_944),
        (61, 78_464),
        (100, 106_624),
        (233, 203_904),
    ] {
        assert_eq!(radio.airtime(frame), Micros(airtime), "trame de {frame} o");
    }
}

#[test]
fn a_long_fast_packet_takes_the_airtime_of_the_semtech_formula() {
    let radio = Lora::new(LoraPreset::LongFast);
    for (frame, airtime) in [
        (0, 395_264),
        (1, 436_224),
        (61, 886_784),
        (100, 1_173_504),
        (233, 2_156_544),
    ] {
        assert_eq!(radio.airtime(frame), Micros(airtime), "trame de {frame} o");
    }
}

#[test]
fn sealing_shrinks_the_frame_budget_and_lengthens_every_packet() {
    assert_eq!((MAX_PAYLOAD, SHORT.frame_budget()), (233, 233));
    let sealed = SHORT.sealed(29).expect("tient dans la charge");
    assert_eq!(sealed.frame_budget(), 204);
    assert_eq!(sealed.airtime(204), SHORT.airtime(233));
    assert_eq!(SHORT.sealed(233).map(|radio| radio.frame_budget()), Ok(0));
    assert_eq!(SHORT.sealed(234), Err(SealingError(234)));

    let mut radio = LoraChannel::new(sealed, HopLimit::default());
    let mut link = SimLink::with_profile(params(0), LinkProfile::default().lora(sealed));
    let mut submit = |len| radio.submit(&mut link, Millis(0), frame(len), &mut Fixed);
    assert_eq!(submit(205), Ok(Sent::Dropped));
    assert_eq!(submit(204), Ok(Sent::Waiting));
    assert_eq!(radio.radio(), sealed);
}

#[test]
fn stations_of_a_radio_channel_emit_one_packet_at_a_time_for_its_airtime() {
    let mut radio = channel(0);
    let mut net = Net::new(&[(0, 1, 0), (1, 0, 0)]);
    assert_eq!(net.submit(&mut radio, 0, 0, 233), Sent::Waiting);
    assert_eq!(net.submit(&mut radio, 0, 0, 233), Sent::Waiting);
    assert_eq!(net.submit(&mut radio, 1, 0, 61), Sent::Waiting);
    let run: Vec<_> = net
        .drain(&mut radio)
        .into_iter()
        .map(|(at, sent)| (at, sent.by, sent.arrives))
        .collect();
    // 203 904 µs puis 78 464 µs, latence de 5 ms, instants arrondis par excès.
    assert_eq!(
        run,
        [
            (0, Station(0), Some(Millis(209))),
            (204, Station(1), Some(Millis(288))),
            (283, Station(0), Some(Millis(492))),
        ]
    );
}

#[test]
fn a_station_emits_its_oldest_frame_first_whichever_of_its_links_holds_it() {
    let (mut radio, mut net) = (channel(0), Net::new(&[(0, 1, 0), (0, 2, 0)]));
    net.submit(&mut radio, 1, 0, 61);
    net.submit(&mut radio, 0, 0, 10);
    let run = net.drain(&mut radio);
    assert_eq!(
        run.iter().map(|(_, sent)| sent.path).collect::<Vec<_>>(),
        [PathId(1), PathId(0)]
    );
}

#[test]
fn a_frame_beyond_the_radio_payload_is_refused_and_frees_the_link_at_once() {
    let (mut radio, mut net) = (channel(3), Net::new(&[(0, 1, 0)]));
    assert_eq!(net.submit(&mut radio, 0, 3, 234), Sent::Dropped);
    assert_eq!(net.next(&radio), None);
    assert_eq!(net.0[0].2.drain_ready(Millis(3)), 234);
    assert_eq!(net.submit(&mut radio, 0, 3, 233), Sent::Waiting);
}

#[test]
fn a_radio_channel_refuses_a_link_with_its_own_rate_or_another_preset() {
    let mut radio = channel(3);
    let rate = std::num::NonZeroU64::new(9_600).expect("non nul");
    for (profile, error) in [
        (LinkProfile::default(), ChannelError::OtherRadio),
        (
            LinkProfile::default().lora(Lora::new(LoraPreset::LongFast)),
            ChannelError::OtherRadio,
        ),
        (
            LinkProfile::default().lora(SHORT).rate_bps(rate),
            ChannelError::RateOnRadio,
        ),
    ] {
        let mut link = SimLink::with_profile(params(0), profile);
        assert_eq!(
            radio.submit(&mut link, Millis(0), frame(1), &mut Fixed),
            Err(error)
        );
        assert_eq!(link.pending(), 0);
    }
}

#[test]
fn a_station_at_its_hourly_quota_waits_for_the_rolling_hour_and_others_do_not() {
    let (mut radio, mut net) = (channel(0), Net::new(&[(0, 1, 0), (1, 0, 0)]));
    // 10 % d'une heure à 203 904 µs le paquet : 1 765 paquets, le suivant dépasserait.
    for _ in 0..1_767 {
        net.submit(&mut radio, 0, 0, 233);
    }
    let run = net.drain(&mut radio);
    assert_eq!(run.len(), 1_767);
    assert_eq!(run[1_764].0, 359_687);
    // Une heure après le début du premier paquet, puis du deuxième.
    assert_eq!(run[1_765].0, 3_600_000);
    assert_eq!(run[1_766].0, 3_600_204);
    let usage = radio.usage(Station(0), Millis(3_600_204));
    assert_eq!(QUOTA_PER_HOUR, Micros(360_000_000));
    assert_eq!(usage.total, Micros(1_767 * 203_904));
    assert_eq!(usage.packets, 1_767);
    assert_eq!(usage.peak_hour, Micros(1_765 * 203_904));
    assert_eq!(usage.last_hour, Micros(1_765 * 203_904));
    assert_eq!(
        radio.usage(Station(0), Millis(7_300_000)).last_hour,
        Micros(0)
    );

    let (mut radio, mut net) = (channel(0), Net::new(&[(0, 1, 0), (1, 0, 0)]));
    for _ in 0..1_766 {
        net.submit(&mut radio, 0, 0, 233);
    }
    net.submit(&mut radio, 1, 400_000, 233);
    let run = net.drain(&mut radio);
    assert_eq!((run[1_765].0, run[1_765].1.by), (400_000, Station(1)));
    assert_eq!((run[1_766].0, run[1_766].1.by), (3_600_000, Station(0)));
}

const LOST: u16 = 1_000;

/// (émetteur, répétition, instant de livraison, perdue).
type Story = Vec<(usize, bool, Option<u64>, bool)>;

fn story(run: &[(u64, Transmission)]) -> Story {
    run.iter()
        .map(|(_, sent)| {
            (
                sent.by.0,
                sent.kind == TransmissionKind::Repetition,
                sent.arrives.map(|at| at.0),
                sent.lost,
            )
        })
        .collect()
}

fn delivered(net: &mut Net, path: usize) -> usize {
    net.0[path].2.deliver_due(Millis(u64::MAX)).len()
}

/// Une trame de 61 o (78 464 µs) du nœud 0 adressée au nœud 1, sur les sens donnés.
fn flood(senses: &[(usize, usize, u16)], hops: u8) -> (Story, usize) {
    let (mut radio, mut net) = (channel(hops), Net::new(senses));
    net.submit(&mut radio, 0, 0, 61);
    let run = net.drain(&mut radio);
    (story(&run), delivered(&mut net, 0))
}

#[test]
fn a_neighbour_gives_the_addressee_a_second_chance() {
    let (run, got) = flood(&[(0, 1, LOST), (0, 2, 0), (2, 1, 0)], 3);
    // La répétition finit à 156 928 µs ; la latence est celle du sens 2 vers 1.
    assert_eq!(run, [(0, false, None, false), (2, true, Some(162), false)]);
    assert_eq!(got, 1);
}

#[test]
fn a_repetition_of_a_frame_already_received_takes_air_and_is_ignored() {
    let (mut radio, mut net) = (channel(3), Net::new(&[(0, 1, 0), (0, 2, 0), (2, 1, 0)]));
    net.submit(&mut radio, 0, 0, 61);
    let run = net.drain(&mut radio);
    assert_eq!(
        story(&run),
        [(0, false, Some(84), false), (2, true, None, false)]
    );
    assert_eq!(delivered(&mut net, 0), 1);
    let repeater = radio.usage(Station(2), Millis(200));
    assert_eq!(repeater.total, Micros(78_464));
    assert_eq!((repeater.packets, repeater.repetitions), (1, 1));
    let origin = radio.usage(Station(0), Millis(200));
    assert_eq!((origin.packets, origin.repetitions), (1, 0));
}

#[test]
fn a_frame_nobody_can_repeat_is_lost_at_once_and_the_addressee_never_repeats() {
    // Seul le destinataire entend.
    assert_eq!(
        flood(&[(0, 1, LOST), (1, 0, 0)], 3),
        (vec![(0, false, None, true)], 0)
    );
    assert_eq!(flood(&[(0, 1, 0), (1, 0, 0)], 3).0.len(), 1);
    // Le voisin n'a pas entendu.
    assert_eq!(
        flood(&[(0, 1, LOST), (0, 2, LOST), (2, 1, 0)], 3),
        (vec![(0, false, None, true)], 0)
    );
    // Aucun saut permis.
    assert_eq!(
        flood(&[(0, 1, LOST), (0, 2, 0), (2, 1, 0)], 0),
        (vec![(0, false, None, true)], 0)
    );
}

#[test]
fn a_frame_every_repetition_misses_is_lost_at_the_last_one() {
    let (run, got) = flood(&[(0, 1, LOST), (0, 2, 0), (2, 1, LOST)], 3);
    assert_eq!(run, [(0, false, None, false), (2, true, None, true)]);
    assert_eq!(got, 0);
}

#[test]
fn one_neighbour_repeats_per_hop_and_the_others_abstain() {
    let mut everyone = Vec::new();
    for from in 0..4 {
        everyone.extend((0..4).filter(|&to| to != from).map(|to| (from, to, 0)));
    }
    let (mut radio, mut net) = (channel(3), Net::new(&everyone));
    // Le nœud 2 émet vers le nœud 0 : le premier à son tour après lui est le 3.
    let path = everyone
        .iter()
        .position(|&sense| sense == (2, 0, 0))
        .expect("sens");
    net.submit(&mut radio, path, 0, 61);
    let run = net.drain(&mut radio);
    assert_eq!(
        run.iter().map(|(_, sent)| sent.by.0).collect::<Vec<_>>(),
        [2, 3]
    );
}

#[test]
fn the_hop_limit_bounds_the_chain_of_repetitions() {
    // 0 - 2 - 3 - 4 - 5 - 6 en ligne, le destinataire 1 n'entendant que 0 et 5.
    let line = [
        (0, 1, LOST),
        (0, 2, 0),
        (2, 3, 0),
        (3, 4, 0),
        (4, 5, 0),
        (5, 6, 0),
        (5, 1, 0),
    ];
    for (hops, repeaters) in [(1, vec![2]), (2, vec![2, 3]), (3, vec![2, 3, 4])] {
        let (run, got) = flood(&line, hops);
        let expected: Vec<usize> = std::iter::once(0).chain(repeaters).collect();
        assert_eq!(run.iter().map(|sent| sent.0).collect::<Vec<_>>(), expected);
        assert!(run.last().expect("émission").3, "perdue après {hops} sauts");
        assert_eq!(got, 0);
    }
    let (run, got) = flood(&line, 4);
    assert_eq!(
        run.iter().map(|sent| sent.0).collect::<Vec<_>>(),
        [0, 2, 3, 4, 5]
    );
    assert_eq!(got, 1);
}

#[test]
fn the_hop_limit_goes_from_0_to_7_and_is_3_by_default() {
    assert_eq!(HopLimit::default().get(), 3);
    assert_eq!(HopLimit::try_from(0).map(HopLimit::get), Ok(0));
    assert_eq!(HopLimit::try_from(7).map(HopLimit::get), Ok(7));
    assert_eq!(HopLimit::try_from(8), Err(HopLimitError(8)));
}

#[test]
fn a_neighbour_that_does_not_listen_or_hears_outside_its_window_does_not_repeat() {
    let senses = [(0, 1, LOST), (0, 2, 0), (2, 1, 0)];
    let (mut radio, mut net) = (channel(3), Net::new(&senses));
    net.submit(&mut radio, 0, 0, 61);
    let mut paths: Vec<Path<'_>> = net
        .0
        .iter_mut()
        .enumerate()
        .map(|(id, (from, to, link))| Path {
            id: PathId(id),
            from: Station(*from),
            to: Station(*to),
            listening: *to != 2,
            link,
        })
        .collect();
    let sent = radio
        .start(Millis(0), &mut paths, &mut Fixed)
        .expect("émission");
    assert!(sent.lost);

    let (mut radio, mut net) = (channel(3), Net::new(&senses));
    // La fenêtre du sens 0 vers 2 se ferme pendant le paquet.
    let windows = vec![Window::new(Millis(0), Millis(50)).expect("fenêtre")];
    let profile = LinkProfile::default()
        .lora(SHORT)
        .windows(windows)
        .expect("fenêtres");
    net.0[1].2 = SimLink::with_profile(params(0), profile);
    net.submit(&mut radio, 0, 0, 61);
    assert_eq!(story(&net.drain(&mut radio)), [(0, false, None, true)]);
}

#[test]
fn a_repetition_waits_its_turn_behind_the_repeater_s_older_frames_and_delivers_in_order() {
    let (mut radio, mut net) = (channel(3), Net::new(&[(0, 1, LOST), (0, 2, 0), (2, 1, 0)]));
    net.submit(&mut radio, 2, 0, 0);
    net.submit(&mut radio, 2, 0, 0);
    net.submit(&mut radio, 0, 0, 61);
    let run = net.drain(&mut radio);
    assert_eq!(
        run.iter()
            .map(|(_, sent)| (sent.by.0, sent.kind == TransmissionKind::Repetition))
            .collect::<Vec<_>>(),
        [(0, false), (2, false), (2, false), (2, true)]
    );
    // La trame répétée, adressée par le sens 0 vers 1, y arrive une fois.
    assert_eq!(delivered(&mut net, 0), 1);
}

#[test]
fn a_late_repetition_takes_its_place_among_the_arrivals_of_the_addressee() {
    let (mut radio, mut net) = (channel(3), Net::new(&[(0, 1, 500), (0, 2, 0), (2, 1, 0)]));
    // La seconde trame passe en direct avec 1 s de latence ; la première, perdue en direct, est
    // répétée après elle mais arrive avant.
    net.0[0].2 = SimLink::with_profile(
        LinkParams {
            latency: Millis(1_000),
            ..params(500)
        },
        LinkProfile::default().lora(SHORT),
    );
    net.submit(&mut radio, 2, 0, 0);
    radio
        .submit(&mut net.0[0].2, Millis(0), frame(61), &mut Draw(0))
        .expect("lien radio");
    net.submit(&mut radio, 0, 0, 10);
    let run = net.drain(&mut radio);
    let arrivals: Vec<(usize, u64)> = run
        .iter()
        .filter(|(_, sent)| sent.path == PathId(0))
        .filter_map(|(_, sent)| Some((sent.len, sent.arrives?.0)))
        .collect();
    assert_eq!(arrivals.iter().map(|a| a.0).collect::<Vec<_>>(), [10, 61]);
    assert!(arrivals[1].1 < arrivals[0].1, "{arrivals:?}");
    let due = |net: &mut Net, at: u64| -> Vec<usize> {
        net.0[0]
            .2
            .deliver_due(Millis(at))
            .iter()
            .map(|frame| frame.bytes.len())
            .collect()
    };
    assert_eq!(net.0[0].2.next_delivery(), Some(Millis(arrivals[1].1)));
    assert_eq!(due(&mut net, arrivals[1].1), [61]);
    assert_eq!(due(&mut net, arrivals[0].1), [10]);
}

#[test]
fn cutting_a_link_drops_what_it_still_owes_and_returns_the_frames_never_delivered() {
    for (direct, owed) in [(LOST, 1), (0, 0)] {
        let (mut radio, mut net) = (
            channel(3),
            Net::new(&[(0, 1, direct), (0, 2, 0), (2, 1, 0)]),
        );
        net.submit(&mut radio, 0, 0, 61);
        net.start(&mut radio, Millis(0)).expect("première émission");
        assert_eq!(radio.cut(PathId(1)), []);
        assert_eq!(radio.cut(PathId(0)).len(), owed);
        assert_eq!(net.next(&radio), None, "la répétition est abandonnée");
        assert_eq!(radio.cut(PathId(0)), []);
    }
}

#[test]
fn a_repetition_waits_for_the_repeater_s_hourly_quota() {
    let (mut radio, mut net) = (channel(3), Net::new(&[(0, 1, LOST), (0, 2, 0), (2, 1, 0)]));
    for _ in 0..1_765 {
        net.submit(&mut radio, 2, 0, 233);
    }
    net.submit(&mut radio, 0, 0, 233);
    let run = net.drain(&mut radio);
    let (at, last) = run.last().expect("émissions");
    assert_eq!(
        (last.by, last.kind, *at),
        (Station(2), TransmissionKind::Repetition, 3_600_204)
    );
}

#[test]
fn a_frame_whose_window_closes_while_it_waits_is_lost_without_airtime() {
    let (mut radio, mut net) = (channel(3), Net::new(&[(0, 1, 0), (1, 0, 0)]));
    let windows = vec![Window::new(Millis(0), Millis(100)).expect("fenêtre")];
    let profile = LinkProfile::default()
        .lora(SHORT)
        .windows(windows)
        .expect("fenêtres");
    net.0[1].2 = SimLink::with_profile(params(0), profile);
    net.submit(&mut radio, 0, 0, 233);
    net.submit(&mut radio, 1, 0, 233);
    assert_eq!(story(&net.drain(&mut radio))[1], (1, false, None, true));
    assert_eq!(radio.usage(Station(1), Millis(300)), Default::default());
}

#[test]
fn a_radio_link_alone_serves_at_the_airtime_and_stays_off_a_rated_channel() {
    let mut alone = link(0);
    assert_eq!(
        alone.send(Millis(0), frame(233), &mut Fixed),
        Sent::Queued(Millis(209))
    );
    assert_eq!(
        Channel::default().submit(&mut link(0), Millis(0), frame(1), &mut Fixed),
        Err(ChannelError::NoRate)
    );
}

#[test]
fn a_packet_that_fills_the_quota_exactly_goes_and_the_next_one_waits() {
    let (mut radio, mut net) = (channel(0), Net::new(&[(0, 1, 0)]));
    // 1 762 × 203 904 µs et 18 × 40 064 µs font 360 000 000 µs.
    for len in std::iter::repeat_n(233, 1_762)
        .chain(std::iter::repeat_n(8, 18))
        .chain([0])
    {
        net.submit(&mut radio, 0, 0, len);
    }
    let run = net.drain(&mut radio);
    assert!(run[1_779].0 < 3_600_000);
    assert_eq!(run[1_780].0, 3_600_000);
    assert_eq!(radio.usage(Station(0), Millis(0)).peak_hour, QUOTA_PER_HOUR);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn a_radio_channel_stays_half_duplex_under_quota_and_settles_every_frame_once(
        losses in proptest::collection::vec(0u16..=1_000, 6),
        hops in 0u8..=7,
        frames in proptest::collection::vec((0usize..6, 0u64..2_000, 200usize..=233), 600..700),
    ) {
        // Trois nœuds et au moins 600 paquets de 1,9 s ou plus : l'un d'eux en émet 200, au-delà de
        // son quota.
        let senses: Vec<(usize, usize, u16)> = (0..3)
            .flat_map(|from| (0..3).filter(move |&to| to != from).map(move |to| (from, to)))
            .zip(&losses)
            .map(|((from, to), &loss)| (from, to, loss))
            .collect();
        let radio = Lora::new(LoraPreset::LongFast);
        let mut channel = LoraChannel::new(radio, HopLimit::try_from(hops).expect("au plus 7"));
        let mut net = Net(senses
            .iter()
            .map(|&(from, to, loss)| {
                let link =
                    SimLink::with_profile(params(loss), LinkProfile::default().lora(radio));
                (from, to, link)
            })
            .collect());
        let mut frames = frames;
        frames.sort_by_key(|&(_, at, _)| at);
        let mut rng = mx_transport_sim::SplitMix64::new(u64::from(hops));
        for (number, &(path, at, len)) in frames.iter().enumerate() {
            let mut bytes = vec![0; len];
            bytes[..2].copy_from_slice(&u16::try_from(number).expect("petit").to_le_bytes());
            channel
                .submit(&mut net.0[path].2, Millis(at), Frame { bytes }, &mut rng)
                .expect("lien radio");
        }
        let run = net.drain(&mut channel);
        prop_assert!(run.last().is_some_and(|(at, _)| *at >= 3_600_000), "quota atteint");

        for pair in run.windows(2) {
            let end = pair[0].0 + radio.airtime(pair[0].1.len).0 / 1_000;
            prop_assert!(pair[1].0 >= end, "deux paquets à l'antenne : {pair:?}");
        }
        for (at, sent) in &run {
            let hour: u64 = run
                .iter()
                .filter(|(other, held)| {
                    held.by == sent.by && *other <= *at && at - other < 3_599_999
                })
                .map(|(_, held)| radio.airtime(held.len).0)
                .sum();
            prop_assert!(hour <= QUOTA_PER_HOUR.0, "{hour} µs sur une heure");
        }
        let lost = run.iter().filter(|(_, sent)| sent.lost).count();
        let mut got = std::collections::BTreeSet::new();
        for (path, (_, _, link)) in net.0.iter_mut().enumerate() {
            for frame in link.deliver_due(Millis(u64::MAX)) {
                let number = u16::from_le_bytes([frame.bytes[0], frame.bytes[1]]);
                prop_assert_eq!(frames[usize::from(number)].0, path);
                prop_assert!(got.insert(number), "trame {number} livrée deux fois");
            }
        }
        prop_assert_eq!(got.len() + lost, frames.len());
    }
}
