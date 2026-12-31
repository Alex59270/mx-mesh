//! Débit déclaré : ce que `release` rend, et quand. Le temps est celui que le test donne.

use std::io::ErrorKind;
use std::net::SocketAddr;
use std::num::NonZeroU64;

use mx_core::{Millis, NodeId};
use mx_ports::{Destination, Frame, Transport, TransportError};
use mx_transport_udp::{BitsPerSecond, MemSocket, ReleasedBytes, UdpTransport};
use proptest::prelude::*;

const A: NodeId = NodeId([0xaa; 32]);
const B: NodeId = NodeId([0xbb; 32]);

fn unpaced() -> UdpTransport<MemSocket> {
    let remote: SocketAddr = "192.0.2.2:47000".parse().expect("adresse");
    UdpTransport::with_datagrams(MemSocket::default(), remote, B)
}

fn link(bits_per_second: u64) -> UdpTransport<MemSocket> {
    let rate = NonZeroU64::new(bits_per_second).expect("débit non nul");
    unpaced().with_rate(BitsPerSecond(rate))
}

fn send(link: &mut UdpTransport<MemSocket>, len: usize) -> Result<(), TransportError> {
    let frame = Frame {
        bytes: vec![0; len],
    };
    link.send(&Destination::Peer(B), frame)
}

fn release(link: &mut UdpTransport<MemSocket>, at: u64) -> usize {
    link.release(Millis(at)).0
}

#[test]
fn without_a_declared_rate_nothing_is_released() {
    let mut a = unpaced();
    send(&mut a, 200).expect("envoi");
    for at in [0, 1_000, u64::MAX] {
        assert_eq!(a.release(Millis(at)), ReleasedBytes(0));
    }
}

#[test]
fn bytes_come_back_at_the_declared_rate_and_no_more_than_were_sent() {
    let mut a = link(9_600);
    send(&mut a, 200).expect("envoi");
    send(&mut a, 100).expect("envoi");
    let released: Vec<usize> = [1_000, 1_100, 1_200, 1_300, 1_400]
        .into_iter()
        .map(|at| release(&mut a, at))
        .collect();
    assert_eq!(released, [0, 120, 120, 60, 0]);
}

#[test]
fn an_idle_link_saves_nothing_for_later() {
    let mut a = link(9_600);
    send(&mut a, 120).expect("envoi");
    assert_eq!(release(&mut a, 0), 0);
    assert_eq!(release(&mut a, 100), 120);
    assert_eq!(release(&mut a, 200), 0);
    send(&mut a, 500).expect("envoi");
    assert_eq!(release(&mut a, 60_000), 0);
    assert_eq!(release(&mut a, 60_100), 120);
}

#[test]
fn a_frame_sent_on_the_release_that_emptied_the_link_is_counted_from_it() {
    let mut a = link(9_600);
    send(&mut a, 120).expect("envoi");
    release(&mut a, 0);
    assert_eq!(release(&mut a, 100), 120);
    send(&mut a, 120).expect("envoi");
    assert_eq!(release(&mut a, 200), 120);
}

#[test]
fn a_long_silence_without_a_release_counts_as_emission_time() {
    let mut a = link(9_600);
    send(&mut a, 120).expect("envoi");
    release(&mut a, 0);
    assert_eq!(release(&mut a, 100), 120);
    send(&mut a, 1_000).expect("envoi");
    assert_eq!(release(&mut a, 60_000), 1_000);
}

#[test]
fn the_remainder_is_kept_from_one_step_to_the_next() {
    let mut a = link(9_600);
    for _ in 0..20 {
        send(&mut a, 1_000).expect("envoi");
    }
    release(&mut a, 0);
    let total: usize = (1..=10_000).map(|at| release(&mut a, at)).sum();
    assert_eq!(total, 12_000);
}

#[test]
fn a_repeated_or_earlier_time_releases_nothing_and_is_not_counted_twice() {
    let mut a = link(8_000);
    send(&mut a, 1_000).expect("envoi");
    release(&mut a, 1_000);
    assert_eq!(release(&mut a, 1_100), 100);
    assert_eq!(release(&mut a, 1_100), 0);
    assert_eq!(release(&mut a, 500), 0);
    assert_eq!(release(&mut a, 1_200), 100);
}

#[test]
fn an_earlier_time_on_a_link_at_rest_does_not_count_a_millisecond_twice() {
    let mut a = link(1_076_000);
    send(&mut a, 1).expect("envoi");
    assert_eq!(release(&mut a, 0), 0);
    assert_eq!(release(&mut a, 1), 1);
    assert_eq!(release(&mut a, 0), 0);
    send(&mut a, 941).expect("envoi");
    assert_eq!(release(&mut a, 0), 0);
    assert_eq!(release(&mut a, 1), 0);
    assert_eq!(release(&mut a, 2), 134);
}

#[test]
fn the_largest_rate_and_jump_release_everything_without_overflow() {
    let mut a = link(u64::MAX);
    send(&mut a, 1_232).expect("envoi");
    release(&mut a, 0);
    assert_eq!(release(&mut a, u64::MAX), 1_232);
}

#[test]
fn a_frame_lost_or_refused_by_send_is_released_too() {
    let mut a = link(8_000);
    a.datagrams_mut().fail_send(ErrorKind::WouldBlock);
    assert_eq!(send(&mut a, 10), Ok(()));
    a.datagrams_mut().fail_send(ErrorKind::PermissionDenied);
    assert_eq!(send(&mut a, 20), Err(TransportError::Unreachable));
    assert!(send(&mut a, 2_000).is_err());
    let elsewhere = a.send(&Destination::Peer(A), Frame { bytes: vec![0; 40] });
    assert_eq!(elsewhere, Err(TransportError::Unreachable));
    assert!(a.datagrams_mut().take_sent().is_empty());
    release(&mut a, 0);
    assert_eq!(release(&mut a, 60_000), 2_070);
}

#[test]
fn after_ten_thousand_frames_the_released_bytes_equal_the_sent_bytes() {
    let mut a = link(9_600);
    let mut released = 0;
    let mut now = 0;
    for n in 0..10_000_usize {
        send(&mut a, n % 233).expect("envoi");
        now += 7;
        released += release(&mut a, now);
    }
    released += release(&mut a, now + 3_600_000);
    let sent: usize = a
        .datagrams_mut()
        .take_sent()
        .iter()
        .map(|(_, datagram)| datagram.len())
        .sum();
    assert_eq!(released, sent);
    assert_eq!(release(&mut a, now + 7_200_000), 0);
}

#[derive(Debug, Clone)]
enum Step {
    Send(usize),
    Forward(u64),
    Back(u64),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (0..1_400_usize).prop_map(Step::Send),
        prop_oneof![0..50_u64, 0..10_000_000_u64].prop_map(Step::Forward),
        (0..10_000_u64).prop_map(Step::Back),
    ]
}

proptest! {
    #[test]
    fn releases_never_outrun_the_rate_and_end_at_what_was_sent(
        rate in 1..10_000_000_u64,
        steps in prop::collection::vec(step(), 0..200),
    ) {
        let mut a = link(rate);
        let (mut sent, mut released, mut now, mut latest) = (0_usize, 0_usize, 0_u64, 0_u64);
        for step in steps {
            match step {
                Step::Send(len) => {
                    // Une trame trop grande est refusée et rendue quand même.
                    let _ = send(&mut a, len);
                    sent += len;
                }
                Step::Forward(delta) => now += delta,
                Step::Back(delta) => now = now.saturating_sub(delta),
            }
            released += release(&mut a, now);
            latest = latest.max(now);
            prop_assert!(released <= sent);
            prop_assert!(released as u128 * 8_000 <= u128::from(latest) * u128::from(rate));
        }
        released += release(&mut a, latest);
        let end = latest + 100_000_000_000;
        released += release(&mut a, end);
        released += release(&mut a, end + 100_000_000_000);
        prop_assert_eq!(released, sent);
    }
}

#[test]
fn poll_released_names_the_neighbor_and_only_when_something_went() {
    let mut a = link(9_600);
    send(&mut a, 200).expect("envoi");
    assert_eq!(a.poll_released(Millis(1_000)), None);
    assert_eq!(
        a.poll_released(Millis(1_100)),
        Some((B, ReleasedBytes(120)))
    );
    assert_eq!(a.poll_released(Millis(1_100)), None);
    let mut unpaced = unpaced();
    send(&mut unpaced, 200).expect("envoi");
    assert_eq!(unpaced.poll_released(Millis(1_000)), None);
}
