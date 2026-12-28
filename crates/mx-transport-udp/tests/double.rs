//! Le lien au-dessus de [`MemSocket`] : perte, désordre et erreurs du système, sans socket.

use std::io::ErrorKind;
use std::net::SocketAddr;

use mx_core::NodeId;
use mx_ports::{Destination, Frame, Transport, TransportError};
use mx_transport_udp::{MemSocket, UdpTransport, DEFAULT_PAYLOAD, MAX_READS_PER_POLL};

const A: NodeId = NodeId([0xaa; 32]);
const B: NodeId = NodeId([0xbb; 32]);

fn address(text: &str) -> SocketAddr {
    text.parse().expect("adresse")
}

fn link() -> UdpTransport<MemSocket> {
    UdpTransport::with_datagrams(MemSocket::default(), address("192.0.2.2:47000"), B)
}

fn frame(byte: u8) -> Frame {
    Frame { bytes: vec![byte] }
}

fn send(link: &mut UdpTransport<MemSocket>, byte: u8) -> Result<(), TransportError> {
    link.send(&Destination::Peer(B), frame(byte))
}

fn drain(link: &mut UdpTransport<MemSocket>) -> Vec<Frame> {
    std::iter::from_fn(|| link.poll_recv())
        .map(|(_, frame)| frame)
        .take(1_000)
        .collect()
}

#[test]
fn the_double_loses_and_reorders_what_the_test_chooses() {
    let mut a = link();
    let mut b = UdpTransport::with_datagrams(MemSocket::default(), address("192.0.2.1:47000"), A);
    for byte in [1, 2, 3, 4] {
        send(&mut a, byte).expect("envoi");
    }
    let mut wire = a.datagrams_mut().take_sent();
    assert!(wire.iter().all(|(to, _)| *to == address("192.0.2.2:47000")));
    assert!(a.datagrams_mut().take_sent().is_empty());
    wire.remove(1);
    wire.reverse();
    for (_, datagram) in wire {
        b.datagrams_mut()
            .deliver(address("192.0.2.1:47000"), &datagram);
    }
    assert_eq!(drain(&mut b), [frame(4), frame(3), frame(1)]);
}

#[test]
fn an_ipv4_mapped_source_is_the_neighbor() {
    let mut a = link();
    a.datagrams_mut()
        .deliver(address("[::ffff:192.0.2.2]:47000"), &[7]);
    a.datagrams_mut().deliver(address("192.0.2.2:47001"), &[8]);
    assert_eq!(drain(&mut a), [frame(7)]);
    assert_eq!(a.stats().foreign_datagrams, 1);
}

#[test]
fn a_datagram_of_the_neighbor_longer_than_the_maximum_is_returned_whole() {
    let mut a = link();
    let long = vec![3; DEFAULT_PAYLOAD + 1];
    a.datagrams_mut().deliver(address("192.0.2.2:47000"), &long);
    assert_eq!(a.neighbor(), B);
    assert_eq!(a.poll_recv(), Some((B, Frame { bytes: long })));
}

#[test]
fn one_poll_reads_a_bounded_number_of_datagrams() {
    let mut a = link();
    for _ in 0..MAX_READS_PER_POLL {
        a.datagrams_mut().deliver(address("198.51.100.9:9"), &[0]);
    }
    a.datagrams_mut().deliver(address("192.0.2.2:47000"), &[5]);
    assert_eq!(a.poll_recv(), None);
    assert_eq!(a.poll_recv(), Some((B, frame(5))));
}

#[test]
fn a_reset_reported_on_receive_does_not_hide_the_next_datagram() {
    for kind in [ErrorKind::ConnectionReset, ErrorKind::ConnectionRefused] {
        let mut a = link();
        a.datagrams_mut().fail_receive(kind);
        a.datagrams_mut().deliver(address("192.0.2.2:47000"), &[5]);
        assert_eq!(a.poll_recv(), Some((B, frame(5))));
        a.datagrams_mut().fail_receive(kind);
        assert_eq!(a.poll_recv(), None);
        assert_eq!(a.stats().receive_errors, 2);
        send(&mut a, 6).expect("le lien reste ouvert");
    }
}

#[test]
fn a_reset_reported_on_send_is_retried_once() {
    for kind in [ErrorKind::ConnectionReset, ErrorKind::ConnectionRefused] {
        let mut a = link();
        a.datagrams_mut().fail_send(kind);
        assert_eq!(send(&mut a, 1), Ok(()));
        assert_eq!(a.datagrams_mut().take_sent().len(), 1);
        assert_eq!(a.stats().lost_sends, 0);
    }
}

#[test]
fn a_frame_the_system_does_not_take_is_lost_and_counted() {
    for kinds in [
        &[ErrorKind::ConnectionReset, ErrorKind::ConnectionReset][..],
        &[ErrorKind::WouldBlock][..],
    ] {
        let mut a = link();
        for lost in 1..=2 {
            for kind in kinds {
                a.datagrams_mut().fail_send(*kind);
            }
            assert_eq!(send(&mut a, 1), Ok(()));
            assert!(a.datagrams_mut().take_sent().is_empty());
            assert_eq!(a.stats().lost_sends, lost);
        }
    }
}

#[test]
fn another_send_error_makes_the_neighbor_unreachable() {
    let mut a = link();
    a.datagrams_mut().fail_send(ErrorKind::PermissionDenied);
    assert_eq!(send(&mut a, 1), Err(TransportError::Unreachable));
    assert_eq!(a.stats().lost_sends, 0);
}

#[test]
fn a_link_local_source_of_another_interface_is_not_the_neighbor() {
    let mut a = UdpTransport::with_datagrams(MemSocket::default(), address("[fe80::2%3]:47000"), B);
    a.datagrams_mut()
        .deliver(address("[fe80::2%4]:47000"), &[8]);
    a.datagrams_mut()
        .deliver(address("[fe80::2%3]:47000"), &[7]);
    assert_eq!(drain(&mut a), [frame(7)]);
    assert_eq!(a.stats().foreign_datagrams, 1);
}
