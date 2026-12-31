//! Débit déclaré : ce que `release` rend, et quand. Le temps est celui que le test donne.

mod common;

use std::num::{NonZeroU64, NonZeroUsize};

use common::*;
use mx_core::Millis;
use mx_ports::{Destination, Frame, Transport, TransportError};
use mx_transport_zenoh::{BitsPerSecond, Endpoint, LinkConfig, ReleasedBytes, ZenohTransport};

/// Un lien qui joint une adresse où personne n'écoute : rien ne part, tout se compte.
fn lone(bits_per_second: Option<u64>) -> LinkConfig {
    let mut config = config(Endpoint::Connect(free_address()), A);
    config.rate = bits_per_second.map(|rate| BitsPerSecond(NonZeroU64::new(rate).expect("débit")));
    config
}

fn release(link: &mut ZenohTransport, at: u64) -> usize {
    link.release(Millis(at)).0
}

#[test]
fn without_a_declared_rate_nothing_is_released() {
    let mut link = open(lone(None));
    send(&mut link, vec![0; 200]);
    for at in [0, 1_000, u64::MAX] {
        assert_eq!(link.release(Millis(at)), ReleasedBytes(0));
    }
}

#[test]
fn bytes_come_back_at_the_declared_rate_without_the_zenoh_header() {
    let mut link = open(lone(Some(9_600)));
    send(&mut link, vec![0; 200]);
    send(&mut link, vec![0; 100]);
    let released: Vec<usize> = [1_000, 1_100, 1_200, 1_300, 1_400]
        .into_iter()
        .map(|at| release(&mut link, at))
        .collect();
    assert_eq!(released, [0, 120, 120, 60, 0]);
}

#[test]
fn a_refused_frame_counts_too() {
    let mut link = open(lone(Some(9_600)));
    let budget = link.budget().0;
    let elsewhere = Frame {
        bytes: vec![0; 100],
    };
    assert_eq!(
        link.send(&Destination::Broadcast, elsewhere),
        Err(TransportError::Unreachable)
    );
    let too_large = Frame {
        bytes: vec![0; budget + 1],
    };
    assert!(matches!(
        link.send(&Destination::Peer(A), too_large),
        Err(TransportError::FrameTooLarge { .. })
    ));
    assert_eq!(release(&mut link, 0), 0);
    assert_eq!(release(&mut link, 1_000_000), 100 + budget + 1);
}

#[test]
fn a_frame_lost_to_a_full_queue_counts_too() {
    let mut config = lone(Some(9_600));
    config.queue_frames = NonZeroUsize::MIN;
    let mut link = open(config);
    let mut sent = 0;
    until("une file pleine", || {
        for _ in 0..1_000 {
            send(&mut link, vec![0; 1_000]);
            sent += 1_000;
        }
        (link.stats().dropped_outbound >= 1).then_some(())
    });
    assert_eq!(release(&mut link, 0), 0);
    assert_eq!(release(&mut link, u64::MAX), sent);
}

#[test]
fn poll_released_names_the_neighbor_and_only_when_something_went() {
    let mut link = open(lone(Some(9_600)));
    send(&mut link, vec![0; 200]);
    assert_eq!(link.poll_released(Millis(1_000)), None);
    assert_eq!(
        link.poll_released(Millis(1_100)),
        Some((A, ReleasedBytes(120)))
    );
    assert_eq!(link.poll_released(Millis(1_100)), None);
}
