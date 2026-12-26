//! Le lien sur de vraies sockets, en boucle locale.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use mx_core::NodeId;
use mx_ports::{Destination, Frame, Transport, TransportError};
use mx_transport_udp::{UdpTransport, DEFAULT_PAYLOAD};

const A: NodeId = NodeId([0xaa; 32]);
const B: NodeId = NodeId([0xbb; 32]);
const DEADLINE: Duration = Duration::from_secs(5);

/// Port fermé, sur une adresse de boucle propre à ce processus : le système ne peut le redonner
/// ni à un test voisin, qui lie `127.0.0.1`, ni à une autre exécution de ce binaire.
fn closed_port() -> SocketAddr {
    let [_, high, middle, low] = std::process::id().to_be_bytes();
    let loopback = Ipv4Addr::new(127, high | 0x80, middle, low);
    let socket = UdpSocket::bind((loopback, 0)).expect("port libre");
    socket.local_addr().expect("adresse")
}

fn socket() -> (UdpSocket, SocketAddr) {
    let socket = UdpSocket::bind("127.0.0.1:0").expect("port libre");
    let address = socket.local_addr().expect("adresse");
    (socket, address)
}

/// Deux liens, chacun voisin de l'autre.
fn pair() -> (UdpTransport, UdpTransport) {
    let (first, first_address) = socket();
    let (second, second_address) = socket();
    (
        UdpTransport::from_socket(first, second_address, B).expect("lien de A"),
        UdpTransport::from_socket(second, first_address, A).expect("lien de B"),
    )
}

fn frame(bytes: &[u8]) -> Frame {
    Frame {
        bytes: bytes.to_vec(),
    }
}

fn receive(link: &mut UdpTransport) -> (NodeId, Frame) {
    let start = Instant::now();
    while start.elapsed() < DEADLINE {
        if let Some(received) = link.poll_recv() {
            return received;
        }
        thread::sleep(Duration::from_millis(1));
    }
    panic!("aucune trame reçue avant l'échéance");
}

#[test]
fn frames_cross_loopback_in_both_directions_and_name_the_neighbor() {
    let (mut a, mut b) = pair();
    a.send(&Destination::Peer(B), frame(b"vers b"))
        .expect("envoi");
    assert_eq!(receive(&mut b), (A, frame(b"vers b")));
    b.send(&Destination::Peer(A), frame(b"vers a"))
        .expect("envoi");
    assert_eq!(receive(&mut a), (B, frame(b"vers a")));
}

#[test]
fn poll_recv_returns_at_once_when_nothing_arrived() {
    let (done, result) = mpsc::channel();
    thread::spawn(move || {
        let (mut a, _b) = pair();
        done.send(a.poll_recv()).expect("résultat");
    });
    assert_eq!(result.recv_timeout(DEADLINE), Ok(None));
}

#[test]
fn bind_takes_the_local_address_it_is_given() {
    let (_peer, peer_address) = socket();
    let local: SocketAddr = "127.0.0.1:0".parse().expect("adresse");
    let link = UdpTransport::bind(local, peer_address, B).expect("lien");
    let bound = link.local_addr().expect("adresse liée");
    assert_eq!(bound.ip(), local.ip());
    assert_ne!(bound.port(), 0);
}

#[test]
fn a_datagram_from_another_source_is_ignored_and_counted() {
    let (mut a, mut b) = pair();
    let (stranger, _) = socket();
    let target = b.local_addr().expect("adresse");
    for _ in 0..2 {
        stranger.send_to(b"intrus", target).expect("envoi");
    }
    a.send(&Destination::Peer(B), frame(b"voisin"))
        .expect("envoi");
    assert_eq!(receive(&mut b), (A, frame(b"voisin")));
    assert_eq!(b.stats().foreign_datagrams, 2);
    assert_eq!(a.stats().foreign_datagrams, 0);
}

#[test]
fn a_frame_of_the_maximum_size_crosses_the_link_whole() {
    let (mut a, mut b) = pair();
    for len in [0, DEFAULT_PAYLOAD] {
        let sent = frame(&vec![0x5a; len]);
        a.send(&Destination::Peer(B), sent.clone()).expect("envoi");
        assert_eq!(receive(&mut b), (A, sent));
    }
}

#[test]
fn a_larger_frame_is_refused_with_its_size_and_the_maximum() {
    let (mut a, _b) = pair();
    assert_eq!(DEFAULT_PAYLOAD, 1_232);
    assert_eq!(
        a.send(&Destination::Peer(B), frame(&[0; 1_233])),
        Err(TransportError::FrameTooLarge {
            len: 1_233,
            max: 1_232
        })
    );
}

#[test]
fn only_the_neighbor_of_the_link_is_reachable() {
    let (mut a, _b) = pair();
    for to in [Destination::Peer(A), Destination::Broadcast] {
        assert_eq!(a.send(&to, frame(b"x")), Err(TransportError::Unreachable));
    }
}

#[test]
fn an_absent_neighbor_does_not_close_the_link() {
    let (first, first_address) = socket();
    let absent_address = closed_port();
    let mut a = UdpTransport::from_socket(first, absent_address, B).expect("lien");
    for _ in 0..20 {
        assert_eq!(a.send(&Destination::Peer(B), frame(b"perdue")), Ok(()));
        thread::sleep(Duration::from_millis(1));
        assert_eq!(a.poll_recv(), None);
    }
    let late = UdpSocket::bind(absent_address).expect("le voisin démarre");
    let mut b = UdpTransport::from_socket(late, first_address, A).expect("lien");
    a.send(&Destination::Peer(B), frame(b"arrivee"))
        .expect("envoi");
    assert_eq!(receive(&mut b), (A, frame(b"arrivee")));
}

#[test]
fn an_unspecified_remote_address_is_refused_at_construction() {
    for remote in ["0.0.0.0:47000", "[::]:47000", "[::ffff:0.0.0.0]:47000"] {
        let (local, _) = socket();
        let refused = UdpTransport::from_socket(local, remote.parse().expect("adresse"), B);
        assert_eq!(
            refused.map(|_| ()).map_err(|error| error.kind()),
            Err(ErrorKind::InvalidInput),
            "{remote}"
        );
    }
}
