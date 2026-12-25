use mx_core::Millis;
use mx_ports::Frame;
use mx_transport_sim::{LinkParams, Permille, Random, Sent, SimLink, SplitMix64};

struct Fixed(u64);

impl Random for Fixed {
    fn next_u64(&mut self) -> u64 {
        self.0
    }
}

fn frame(byte: u8) -> Frame {
    Frame { bytes: vec![byte] }
}

fn link(latency: u64, loss: u16) -> SimLink {
    SimLink::new(LinkParams {
        latency: Millis(latency),
        loss: Permille::try_from(loss).expect("au plus 1000"),
    })
}

#[test]
fn split_mix_64_reproduces_the_reference_sequence_of_seed_zero() {
    let mut rng = SplitMix64::new(0);
    assert_eq!(rng.next_u64(), 0xe220_a839_7b1d_cdaf);
    assert_eq!(rng.next_u64(), 0x6e78_9e6a_a1b9_65f4);
    assert_eq!(rng.next_u64(), 0x06c4_5d18_8009_454f);
}

#[test]
fn a_per_mille_above_one_thousand_is_refused() {
    assert!(Permille::try_from(1_000).is_ok());
    assert!(Permille::try_from(1_001).is_err());
}

#[test]
fn a_frame_is_delivered_after_the_latency_and_not_before() {
    let mut link = link(5, 0);
    let sent = link.send(Millis(10), frame(1), &mut Fixed(0));
    assert_eq!(sent, Sent::Queued(Millis(15)));
    assert_eq!(link.next_delivery(), Some(Millis(15)));
    assert!(link.deliver_due(Millis(14)).is_empty());
    assert_eq!(link.deliver_due(Millis(15)), vec![frame(1)]);
    assert_eq!(link.next_delivery(), None);
    assert!(link.deliver_due(Millis(100)).is_empty());
}

#[test]
fn frames_arrive_in_the_order_they_were_sent() {
    let mut link = link(5, 0);
    link.send(Millis(0), frame(1), &mut Fixed(0));
    link.send(Millis(0), frame(2), &mut Fixed(0));
    link.send(Millis(3), frame(3), &mut Fixed(0));
    assert_eq!(link.deliver_due(Millis(5)), vec![frame(1), frame(2)]);
    assert_eq!(link.deliver_due(Millis(8)), vec![frame(3)]);
}

#[test]
fn the_draw_decides_the_loss_at_the_per_mille_boundary() {
    let mut link = link(1, 300);
    assert_eq!(link.send(Millis(0), frame(1), &mut Fixed(299)), Sent::Lost);
    assert_eq!(
        link.send(Millis(0), frame(2), &mut Fixed(300)),
        Sent::Queued(Millis(1))
    );
    assert_eq!(link.deliver_due(Millis(1)), vec![frame(2)]);
}

#[test]
fn a_lossless_link_never_loses_and_a_dead_link_always_does() {
    let mut rng = SplitMix64::new(42);
    let mut lossless = link(1, 0);
    let mut dead = link(1, 1_000);
    for _ in 0..1_000 {
        assert!(matches!(
            lossless.send(Millis(0), frame(0), &mut rng),
            Sent::Queued(_)
        ));
        assert_eq!(dead.send(Millis(0), frame(0), &mut rng), Sent::Lost);
    }
}

#[test]
fn the_loss_rate_follows_the_parameter_and_the_seed_fixes_the_sequence() {
    let losses = |seed| {
        let mut rng = SplitMix64::new(seed);
        let mut link = link(1, 300);
        (0..10_000)
            .map(|_| link.send(Millis(0), frame(0), &mut rng) == Sent::Lost)
            .collect::<Vec<_>>()
    };
    let first = losses(7);
    assert_eq!(first, losses(7));
    assert_ne!(first, losses(8));
    let lost = first.iter().filter(|lost| **lost).count();
    assert!((2_800..=3_200).contains(&lost), "{lost} pertes sur 10000");
}

#[test]
fn serialization_end_is_reported_by_next_ready_and_drain_ready() {
    use mx_transport_sim::LinkProfile;
    use std::num::NonZeroU64;

    let mut rng = SplitMix64::new(1);
    let profile = LinkProfile::default()
        .rate_bps(NonZeroU64::new(8_000).expect("non nul"))
        .queue_bytes(200);
    let mut link = SimLink::with_profile(
        LinkParams {
            latency: Millis(50),
            loss: Permille::try_from(0).expect("valide"),
        },
        profile,
    );
    assert_eq!(link.next_ready(), None);
    assert_eq!(link.drain_ready(Millis(1_000)), 0);

    // 100 o à 8 000 bit/s = 100 ms de sérialisation (livraison à 150 ms).
    let sent = link.send(
        Millis(10),
        Frame {
            bytes: vec![1; 100],
        },
        &mut rng,
    );
    assert_eq!(sent, Sent::Queued(Millis(160)));
    assert_eq!(link.next_ready(), Some(Millis(110)));
    assert_eq!(link.drain_ready(Millis(109)), 0);
    assert_eq!(link.drain_ready(Millis(110)), 100);
    assert_eq!(link.next_ready(), None);

    // Une trame trop grande pour la file est refusée et immédiatement prête à t = now.
    let dropped = link.send(
        Millis(120),
        Frame {
            bytes: vec![2; 250],
        },
        &mut rng,
    );
    assert_eq!(dropped, Sent::Dropped);
    assert_eq!(link.next_ready(), Some(Millis(120)));
    assert_eq!(link.drain_ready(Millis(120)), 250);
    assert_eq!(link.next_ready(), None);
}
