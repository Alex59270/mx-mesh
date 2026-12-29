//! Ce que le port `Transport` promet en TCP et en QUIC, sur la boucle locale.

mod common;
#[path = "common/relay.rs"]
mod relay;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use common::*;
use mx_ports::{Destination, Frame, Transport, TransportError};
use mx_transport_zenoh::{Mtu, OpenError, Protocol, ZenohTransport};

fn a_full_frame_crosses_and_one_byte_more_is_refused(protocol: Protocol) {
    let (mut listener, mut dialer) = pair_over(protocol);
    let budget = dialer.budget().0;
    exchange(&mut dialer, &mut listener, &vec![5; budget]);
    exchange(&mut listener, &mut dialer, &vec![6; budget]);
    let too_large = Frame {
        bytes: vec![0; budget + 1],
    };
    assert_eq!(
        dialer.send(&Destination::Peer(A), too_large),
        Err(TransportError::FrameTooLarge {
            len: budget + 1,
            max: budget
        })
    );
}

#[test]
fn a_full_frame_crosses_over_tcp() {
    a_full_frame_crosses_and_one_byte_more_is_refused(Protocol::Tcp);
}

#[test]
fn a_full_frame_crosses_over_quic() {
    a_full_frame_crosses_and_one_byte_more_is_refused(Protocol::Quic);
}

/// `mtu` est le plus petit qui laisse 200 o.
fn the_smallest_link(protocol: Protocol, mtu: u16) {
    let (_, mut listener, dialing) = listen(protocol, |address| {
        let mut links = ends(protocol, address, address);
        for link in &mut links {
            link.mtu = Some(Mtu(mtu - 1));
            let refused = ZenohTransport::open(link.clone());
            assert!(
                matches!(refused, Err(OpenError::BudgetTooSmall(_))),
                "{refused:?}"
            );
            link.mtu = Some(Mtu(mtu));
        }
        let [listening, dialing] = links;
        (listening, dialing)
    });
    let mut dialer = open(dialing);
    assert_eq!(dialer.budget().0, 200);
    exchange(&mut dialer, &mut listener, &[7; 200]);
    exchange(&mut listener, &mut dialer, &[8; 200]);
}

#[test]
fn the_smallest_udp_link_takes_an_mtu_of_243() {
    the_smallest_link(Protocol::Udp, 243);
}

#[test]
fn the_smallest_tcp_link_takes_an_mtu_of_269() {
    the_smallest_link(Protocol::Tcp, 269);
}

#[test]
fn the_smallest_quic_link_takes_an_mtu_of_286() {
    the_smallest_link(Protocol::Quic, 286);
}

fn an_absent_neighbor_is_joined_when_it_comes_and_comes_back(protocol: Protocol) {
    let (listening, mut dialer, mut listener) = on_free_port(
        protocol,
        |address| ends(protocol, address, address),
        |_, [listening, dialing]| {
            let mut dialer = open(dialing);
            send(&mut dialer, b"perdue".to_vec());
            try_open(listening.clone()).map(|listener| (listening, dialer, listener))
        },
    );
    exchange(&mut dialer, &mut listener, b"aller");
    exchange(&mut listener, &mut dialer, b"retour");
    drop(listener);
    // En QUIC, Zenoh rend le port d'écoute un instant après la destruction.
    // Exception à `on_free_port` : Zenoh lie lui-même le port, le test ne peut pas le tenir
    // jusqu'à la réouverture, et le bout qui joint, déjà réglé sur lui, interdit d'en changer.
    let mut listener = until("le port d'écoute rendu", || {
        ZenohTransport::open(listening.clone()).ok()
    });
    exchange(&mut dialer, &mut listener, b"apres");
    exchange(&mut listener, &mut dialer, b"retour encore");
}

#[test]
fn a_tcp_neighbor_absent_then_present_is_joined() {
    an_absent_neighbor_is_joined_when_it_comes_and_comes_back(Protocol::Tcp);
}

#[test]
fn a_quic_neighbor_absent_then_present_is_joined() {
    an_absent_neighbor_is_joined_when_it_comes_and_comes_back(Protocol::Quic);
}

/// Détruit `link` sur un autre thread : une destruction sans fin échoue au lieu de bloquer.
fn drops_in_bounded_time(link: ZenohTransport) {
    let (done, waiting) = mpsc::channel();
    thread::spawn(move || {
        drop(link);
        let _ = done.send(());
    });
    // 2 s de publication en cours, 10 s de fermeture, et de la marge.
    waiting
        .recv_timeout(Duration::from_secs(20))
        .expect("destruction trop longue");
}

#[test]
fn destroying_a_link_whose_neighbor_is_absent_is_bounded() {
    for protocol in [Protocol::Tcp, Protocol::Quic] {
        let address = free_address_for(protocol);
        let [_, dialing] = ends(protocol, address, address);
        let mut dialer = open(dialing);
        send(&mut dialer, b"perdue".to_vec());
        drops_in_bounded_time(dialer);
    }
}

/// Envoie pendant `time` ; aucun envoi ne doit retenir l'appelant.
fn flood(link: &mut ZenohTransport, time: Duration) {
    let frame = vec![0; link.budget().0];
    let start = Instant::now();
    while start.elapsed() < time {
        let before = Instant::now();
        for _ in 0..200 {
            send(link, frame.clone());
        }
        assert!(before.elapsed() < Duration::from_secs(1));
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_blocked_tcp_connection_neither_holds_send_nor_destruction() {
    let (_, mut listener, (dialing, flow)) = listen(Protocol::Tcp, |address| {
        let (front, flow) = relay::tcp(address);
        let [listening, dialing] = ends(Protocol::Tcp, address, front);
        (listening, (dialing, flow))
    });
    let mut dialer = open(dialing);
    exchange(&mut dialer, &mut listener, b"pret");
    flow.stalled.store(true, Ordering::Relaxed);
    flood(&mut dialer, Duration::from_secs(5));
    assert!(dialer.stats().dropped_outbound > 0);
    drops_in_bounded_time(dialer);
}

#[test]
fn a_blocked_quic_connection_neither_holds_send_nor_destruction() {
    let blocked = Arc::new(AtomicBool::new(false));
    let (_, mut listener, dialing) = listen(Protocol::Quic, |address| {
        let seen = Arc::clone(&blocked);
        let front = relay::udp(address, move |_, _| !seen.load(Ordering::Relaxed));
        let [listening, dialing] = ends(Protocol::Quic, address, front);
        (listening, dialing)
    });
    let mut dialer = open(dialing);
    exchange(&mut dialer, &mut listener, b"pret");
    blocked.store(true, Ordering::Relaxed);
    flood(&mut dialer, Duration::from_secs(5));
    assert!(dialer.stats().dropped_outbound > 0);
    drops_in_bounded_time(dialer);
}
