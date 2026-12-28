//! Budget mx utile : calcul, refus à l'ouverture et borne d'émission.

use std::net::{IpAddr, SocketAddr};

use mx_core::NodeId;
use mx_ports::{Destination, Frame, Transport, TransportError};
use mx_transport_udp::{
    ip_udp_headers, mx_budget, LinkBudget, MemSocket, Mtu, Overhead, UdpTransport,
};

const B: NodeId = NodeId([0xbb; 32]);
const V4: &str = "192.0.2.2:47000";
const V6: &str = "[2001:db8::2]:47000";

fn link(remote: &str) -> UdpTransport<MemSocket> {
    let remote: SocketAddr = remote.parse().expect("adresse");
    UdpTransport::with_datagrams(MemSocket::default(), remote, B)
}

fn send(link: &mut UdpTransport<MemSocket>, len: usize) -> Result<(), TransportError> {
    let frame = Frame {
        bytes: vec![0; len],
    };
    link.send(&Destination::Peer(B), frame)
}

#[test]
fn the_budget_is_the_mtu_less_each_overhead() {
    assert_eq!(
        mx_budget(Mtu(1_500), Overhead(48), Overhead(25)),
        Ok(LinkBudget(1_427))
    );
}

#[test]
fn a_budget_of_199_is_refused_with_each_term_and_200_is_accepted() {
    assert_eq!(
        mx_budget(Mtu(272), Overhead(48), Overhead(24)),
        Ok(LinkBudget(200))
    );
    let refused = mx_budget(Mtu(271), Overhead(48), Overhead(24)).expect_err("199 o");
    assert_eq!(
        (
            refused.mtu,
            refused.transport_headers,
            refused.encryption_overhead
        ),
        (Mtu(271), Overhead(48), Overhead(24))
    );
    assert_eq!(
        refused.to_string(),
        "budget mx sous 200 o : MTU 271 o - en-têtes de transport 48 o - chiffrement 24 o"
    );
}

#[test]
fn overheads_larger_than_the_mtu_are_refused() {
    for mtu in [0, 1, 47] {
        assert!(mx_budget(Mtu(mtu), Overhead(48), Overhead(u16::MAX)).is_err());
        assert!(mx_budget(Mtu(mtu), Overhead(48), Overhead(0)).is_err());
    }
}

#[test]
fn the_headers_follow_the_family_of_the_remote_address() {
    for (address, headers) in [
        ("192.0.2.2", 28),
        ("::ffff:192.0.2.2", 28),
        ("2001:db8::2", 48),
    ] {
        let address: IpAddr = address.parse().expect("adresse");
        assert_eq!(ip_udp_headers(address), Overhead(headers), "{address}");
    }
}

#[test]
fn without_a_declared_mtu_the_payload_is_1232_bytes() {
    for remote in [V4, V6] {
        let mut a = link(remote);
        assert_eq!(a.budget(), LinkBudget(1_232));
        assert_eq!(send(&mut a, 1_232), Ok(()));
        assert_eq!(
            send(&mut a, 1_233),
            Err(TransportError::FrameTooLarge {
                len: 1_233,
                max: 1_232
            })
        );
    }
}

#[test]
fn a_link_opens_from_a_budget_of_200_and_not_of_199() {
    for (remote, mtu, headers) in [(V4, 228, 28), (V6, 248, 48)] {
        let open = link(remote).with_mtu(Mtu(mtu)).expect("200 o");
        assert_eq!(open.budget(), LinkBudget(200));
        let refused = link(remote).with_mtu(Mtu(mtu - 1)).expect_err("199 o");
        assert_eq!(refused.transport_headers, Overhead(headers));
        assert_eq!(refused.encryption_overhead, Overhead(0));
    }
}

#[test]
fn the_frame_bound_follows_the_declared_mtu_below_and_above_the_default() {
    for (mtu, budget) in [(576, 548), (1_500, 1_472), (u16::MAX, 65_507)] {
        let mut a = link(V4).with_mtu(Mtu(mtu)).expect("lien");
        assert_eq!(a.budget(), LinkBudget(budget));
        assert_eq!(send(&mut a, budget), Ok(()));
        assert_eq!(
            send(&mut a, budget + 1),
            Err(TransportError::FrameTooLarge {
                len: budget + 1,
                max: budget
            })
        );
    }
}

#[test]
fn the_debug_form_of_a_link_shows_its_budget() {
    let a = link(V4).with_mtu(Mtu(228)).expect("200 o");
    assert!(format!("{a:?}").contains("budget: LinkBudget(200)"));
}
