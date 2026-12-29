//! Le port `Transport` entre deux voisins, et ce qu'un pair Zenoh nu en voit.

mod common;

use std::net::Ipv6Addr;
use std::thread;
use std::time::Duration;

use common::*;
use mx_ports::{Destination, Frame, Transport, TransportError};
use mx_transport_zenoh::{Endpoint, KeyError, LinkKey, Mtu, OpenError, Protocol};
use zenoh::qos::{CongestionControl, Priority, Reliability};
use zenoh::Wait;

#[test]
fn frames_cross_both_ways_and_name_the_neighbor() {
    let (mut listener, mut dialer) = pair();
    assert_eq!(exchange(&mut dialer, &mut listener, b"aller"), B);
    assert_eq!(exchange(&mut listener, &mut dialer, b"retour"), A);
}

#[test]
fn a_node_never_receives_its_own_frames() {
    let (mut listener, mut dialer) = pair();
    // Une remise locale est immédiate : quand le voisin a la trame, la copie propre serait déjà
    // en file.
    exchange(&mut dialer, &mut listener, b"aller");
    assert!(std::iter::from_fn(|| dialer.poll_recv()).all(|(_, f)| f.bytes != b"aller"));
    exchange(&mut listener, &mut dialer, b"retour");
    assert!(std::iter::from_fn(|| listener.poll_recv()).all(|(_, f)| f.bytes != b"retour"));
}

#[test]
fn a_neighbor_that_arrives_late_is_still_joined() {
    let (mut dialer, mut listener) = on_free_port(
        Protocol::Udp,
        |_| (),
        |address, ()| {
            let mut dialer = open(config(Endpoint::Connect(address), A));
            // `Ok` ne dit pas que la trame part : personne n'écoute, et rien ne la compte.
            send(&mut dialer, b"perdue".to_vec());
            assert_eq!(dialer.stats(), Default::default());
            try_open(config(Endpoint::Listen(address), B)).map(|listener| (dialer, listener))
        },
    );
    exchange(&mut dialer, &mut listener, b"aller");
}

#[test]
fn a_neighbor_that_restarts_is_joined_again() {
    let (address, mut dialer, mut listener) = on_free_port(
        Protocol::Udp,
        |_| (),
        |address, ()| {
            let dialer = open(config(Endpoint::Connect(address), A));
            try_open(config(Endpoint::Listen(address), B))
                .map(|listener| (address, dialer, listener))
        },
    );
    exchange(&mut dialer, &mut listener, b"avant");
    drop(listener);
    // Exception à `on_free_port` : le port est lâché par le lien détruit avant que le nouveau le
    // reprenne. Zenoh le lie lui-même, le test ne peut pas le tenir entre les deux, et le bout qui
    // joint, déjà réglé sur lui, interdit d'en changer.
    let mut listener = open(config(Endpoint::Listen(address), B));
    exchange(&mut dialer, &mut listener, b"apres");
    exchange(&mut listener, &mut dialer, b"retour");
}

#[test]
fn a_dialer_that_restarts_is_admitted_again() {
    let (address, mut listener) = listen_udp();
    let mut dialer = open(config(Endpoint::Connect(address), A));
    exchange(&mut dialer, &mut listener, b"avant");
    drop(dialer);
    let mut dialer = open(config(Endpoint::Connect(address), A));
    exchange(&mut dialer, &mut listener, b"apres");
}

#[test]
fn frames_cross_over_ipv6_with_its_default_payload() {
    let (address, mut listener) = on_free_port_at(
        Ipv6Addr::LOCALHOST.into(),
        Protocol::Udp,
        |address| config(Endpoint::Listen(address), B),
        |address, listening| try_open(listening).map(|listener| (address, listener)),
    );
    let mut dialer = open(config(Endpoint::Connect(address), A));
    let frame = vec![3; dialer.budget().0];
    exchange(&mut dialer, &mut listener, &frame);
}

#[test]
fn only_the_neighbor_can_be_addressed() {
    let (mut listener, _dialer) = pair();
    for to in [Destination::Peer(A), Destination::Broadcast] {
        let frame = Frame { bytes: vec![0] };
        assert_eq!(listener.send(&to, frame), Err(TransportError::Unreachable));
    }
}

#[test]
fn a_frame_over_the_budget_is_refused() {
    let (_listener, mut dialer) = pair();
    let budget = dialer.budget().0;
    assert_eq!(budget, 1_232 - 11 - KEY.len());
    let to = Destination::Peer(A);
    let mut frame = Frame {
        bytes: vec![0; budget],
    };
    assert_eq!(dialer.send(&to, frame.clone()), Ok(()));
    frame.bytes.push(0);
    assert_eq!(
        dialer.send(&to, frame),
        Err(TransportError::FrameTooLarge {
            len: budget + 1,
            max: budget
        })
    );
}

#[test]
fn a_link_that_cannot_carry_200_bytes_does_not_open() {
    let mut small = config(Endpoint::Connect(free_address()), A);
    // 243 - 28 d'IPv4 et UDP - 15 d'en-tête Zenoh pour une clé de 4 o = 200.
    small.mtu = Some(Mtu(242));
    let refused = mx_transport_zenoh::ZenohTransport::open(small.clone());
    assert!(
        matches!(refused, Err(OpenError::BudgetTooSmall(_))),
        "{refused:?}"
    );
    small.mtu = Some(Mtu(243));
    assert_eq!(open(small).budget().0, 200);
}

#[test]
fn the_smallest_link_carries_a_full_frame() {
    let narrow = |endpoint| {
        let mut config = config(endpoint, A);
        config.mtu = Some(Mtu(243));
        config
    };
    let (address, mut listener, ()) = listen(Protocol::Udp, |address| {
        (narrow(Endpoint::Listen(address)), ())
    });
    let mut dialer = open(narrow(Endpoint::Connect(address)));
    exchange(&mut dialer, &mut listener, &[7; 200]);
}

#[test]
fn an_address_nobody_could_join_is_refused() {
    for endpoint in [
        Endpoint::Listen("127.0.0.1:0".parse().expect("adresse")),
        Endpoint::Connect("127.0.0.1:0".parse().expect("adresse")),
        Endpoint::Connect("0.0.0.0:9".parse().expect("adresse")),
        Endpoint::Connect("[::]:9".parse().expect("adresse")),
    ] {
        let refused = mx_transport_zenoh::ZenohTransport::open(config(endpoint, A));
        assert!(
            matches!(refused, Err(OpenError::UnusableAddress(_))),
            "{endpoint:?} : {refused:?}"
        );
    }
}

#[test]
fn a_listening_port_already_taken_is_an_error() {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").expect("port");
    let address = socket.local_addr().expect("adresse");
    let refused = mx_transport_zenoh::ZenohTransport::open(config(Endpoint::Listen(address), B));
    assert!(matches!(refused, Err(OpenError::Session)), "{refused:?}");
}

#[test]
fn a_link_key_is_short_exact_and_without_wildcards() {
    assert_eq!(LinkKey::new("mx/l-1_a").expect("clé").as_str(), "mx/l-1_a");
    for generic in ["mx/*", "mx/**", "*", "mx/$*", "mx/a*"] {
        assert!(
            matches!(LinkKey::new(generic), Err(KeyError::Character(_))),
            "{generic}"
        );
    }
    for empty in ["", "/mx", "mx/", "mx//1"] {
        assert_eq!(
            LinkKey::new(empty),
            Err(KeyError::EmptySegment),
            "{empty:?}"
        );
    }
    assert_eq!(LinkKey::new("Mx"), Err(KeyError::Character('M')));
    assert!(LinkKey::new(&"a".repeat(32)).is_ok());
    assert_eq!(
        LinkKey::new(&"a".repeat(33)),
        Err(KeyError::TooLong { len: 33 })
    );
}

#[test]
fn frames_leave_best_effort_droppable_at_one_priority_without_timestamp() {
    let (address, peer) = on_free_port(
        Protocol::Udp,
        |_| (),
        |address, ()| try_raw_peer(Some(address), None).map(|peer| (address, peer)),
    );
    let seen = peer.declare_subscriber(KEY).wait().expect("abonnement");
    let mut dialer = open(config(Endpoint::Connect(address), A));
    let sample = until("la trame", || {
        send(&mut dialer, b"trame".to_vec());
        thread::sleep(Duration::from_millis(20));
        seen.try_recv().expect("canal ouvert")
    });
    assert_eq!(sample.reliability(), Reliability::BestEffort);
    assert_eq!(sample.congestion_control(), CongestionControl::Drop);
    assert_eq!(sample.priority(), Priority::Data);
    assert_eq!(sample.timestamp(), None);
}

#[test]
fn the_subscription_is_the_exact_key_alone() {
    let (address, mut listener) = listen_udp();
    let peer = raw_peer(None, Some(address));
    let got = until("la clé du lien", || {
        // Les voisines d'abord : un abonnement générique les recevrait avant la clé exacte.
        for key in ["mx", "mx/10", "mx/1/sous", "autre/1", KEY] {
            peer.put(key, key).wait().expect("publication");
        }
        thread::sleep(Duration::from_millis(20));
        let got: Vec<_> = std::iter::from_fn(|| listener.poll_recv())
            .map(|(_, frame)| frame.bytes)
            .collect();
        (!got.is_empty()).then_some(got)
    });
    assert!(got.iter().all(|bytes| bytes == KEY.as_bytes()), "{got:?}");
}

#[test]
fn a_second_peer_is_not_admitted() {
    let (address, mut listener) = listen_udp();
    let mut dialer = open(config(Endpoint::Connect(address), A));
    exchange(&mut dialer, &mut listener, b"voisin");
    let intruder = raw_peer(None, Some(address));
    for _ in 0..20 {
        intruder.put(KEY, "intrus").wait().expect("publication");
        thread::sleep(Duration::from_millis(50));
    }
    send(&mut dialer, b"encore".to_vec());
    until("le voisin, toujours", || {
        let (_, frame) = listener.poll_recv()?;
        assert_ne!(frame.bytes, b"intrus");
        (frame.bytes == b"encore").then_some(())
    });
}

#[test]
fn a_message_over_64_kib_is_discarded() {
    let (address, mut listener) = listen_udp();
    let peer = raw_peer(None, Some(address));
    let first = until("un petit message", || {
        peer.put(KEY, vec![1; 70_000]).wait().expect("publication");
        peer.put(KEY, vec![2; 2_000]).wait().expect("publication");
        thread::sleep(Duration::from_millis(20));
        listener.poll_recv()
    });
    assert_eq!(first.1.bytes, vec![2; 2_000]);
}

#[test]
fn a_full_reception_queue_drops_and_counts() {
    let (address, mut listener, ()) = listen(Protocol::Udp, |address| {
        let mut config_listener = config(Endpoint::Listen(address), B);
        config_listener.queue_frames = std::num::NonZeroUsize::MIN;
        (config_listener, ())
    });
    let mut dialer = open(config(Endpoint::Connect(address), A));
    assert_eq!(listener.stats().dropped_inbound, 0);
    until("deux pertes en réception", || {
        send(&mut dialer, b"trame".to_vec());
        (listener.stats().dropped_inbound >= 2).then_some(())
    });
    assert_eq!(listener.stats().dropped_outbound, 0);
    assert!(listener.poll_recv().is_some());
}

#[test]
fn a_full_emission_queue_drops_and_counts_without_blocking() {
    let mut config = config(Endpoint::Connect(free_address()), A);
    config.queue_frames = std::num::NonZeroUsize::MIN;
    let mut dialer = open(config);
    until("deux pertes en émission", || {
        for _ in 0..1_000 {
            send(&mut dialer, vec![0; 1_000]);
        }
        (dialer.stats().dropped_outbound >= 2).then_some(())
    });
    assert_eq!(dialer.stats().dropped_inbound, 0);
}

#[test]
fn an_unbounded_queue_depth_does_not_panic() {
    let mut config = config(Endpoint::Connect(free_address()), A);
    config.queue_frames = std::num::NonZeroUsize::MAX;
    open(config);
}

#[test]
fn a_caller_inside_a_current_thread_runtime_can_use_the_link() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let (mut listener, mut dialer) = pair();
        exchange(&mut dialer, &mut listener, b"aller");
        drop((listener, dialer));
    });
}
