//! Liens sur la boucle locale, ports attribués par le système, attentes bornées.

#![allow(
    dead_code,
    reason = "chaque binaire de test n'emploie qu'une partie de ce module"
)]

pub(crate) mod certs;

use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::thread;
use std::time::{Duration, Instant};

use mx_core::NodeId;
use mx_ports::{Destination, Frame, Transport};
use mx_transport_zenoh::{Endpoint, LinkConfig, LinkKey, Protocol, ZenohTransport};
use zenoh::Wait;

pub(crate) const A: NodeId = NodeId([0xaa; 32]);
pub(crate) const B: NodeId = NodeId([0xbb; 32]);
pub(crate) const KEY: &str = "mx/1";
pub(crate) const DEADLINE: Duration = Duration::from_secs(30);

pub(crate) fn free_address() -> SocketAddr {
    let socket = UdpSocket::bind("127.0.0.1:0").expect("port libre");
    socket.local_addr().expect("adresse")
}

/// Port UDP libre de la boucle locale IPv6.
pub(crate) fn free_address_v6() -> SocketAddr {
    let socket = UdpSocket::bind("[::1]:0").expect("port libre");
    socket.local_addr().expect("adresse")
}

/// Port libre du protocole de transport qui porte `protocol`.
pub(crate) fn free_address_for(protocol: Protocol) -> SocketAddr {
    match protocol {
        Protocol::Tcp => TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .expect("port libre"),
        _ => free_address(),
    }
}

pub(crate) fn config(endpoint: Endpoint, neighbor: NodeId) -> LinkConfig {
    LinkConfig::new(endpoint, neighbor, LinkKey::new(KEY).expect("clé"))
}

/// Réglages des deux bouts d'un lien de `protocol` : celui qui écoute en `address` (voisin `B`),
/// puis celui qui joint `dial` (voisin `A`).
pub(crate) fn ends(protocol: Protocol, address: SocketAddr, dial: SocketAddr) -> [LinkConfig; 2] {
    let mut ends = [
        config(Endpoint::Listen(address), B),
        config(Endpoint::Connect(dial), A),
    ];
    if protocol == Protocol::Quic {
        let (listener, dialer) = certs::Authority::new().ends(dial);
        ends[0].credentials = listener;
        ends[1].credentials = dialer;
    }
    for end in &mut ends {
        end.protocol = protocol;
    }
    ends
}

pub(crate) fn open(config: LinkConfig) -> ZenohTransport {
    ZenohTransport::open(config).expect("lien")
}

/// Le bout qui écoute (voisin `B`) et celui qui le joint (voisin `A`).
pub(crate) fn pair() -> (ZenohTransport, ZenohTransport) {
    let address = free_address();
    (
        open(config(Endpoint::Listen(address), B)),
        open(config(Endpoint::Connect(address), A)),
    )
}

/// Répète `step` jusqu'à ce qu'il rende une valeur.
pub(crate) fn until<T>(what: &str, mut step: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = step() {
            return value;
        }
        assert!(start.elapsed() < DEADLINE, "attendu en vain : {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

pub(crate) fn send(link: &mut ZenohTransport, bytes: Vec<u8>) {
    let to = Destination::Peer(link.neighbor());
    link.send(&to, Frame { bytes }).expect("envoi");
}

/// Renvoie `bytes` jusqu'à ce que `to` le reçoive ; les trames antérieures sont jetées.
pub(crate) fn exchange(from: &mut ZenohTransport, to: &mut ZenohTransport, bytes: &[u8]) -> NodeId {
    until("la trame du voisin", || {
        send(from, bytes.to_vec());
        thread::sleep(Duration::from_millis(20));
        std::iter::from_fn(|| to.poll_recv())
            .find(|(_, frame)| frame.bytes == bytes)
            .map(|(source, _)| source)
    })
}

/// Pair Zenoh nu, pour observer ou contrarier le lien : écoute en `listen`, ou joint `connect`.
pub(crate) fn raw_peer(listen: Option<SocketAddr>, connect: Option<SocketAddr>) -> zenoh::Session {
    let mut config = zenoh::Config::default();
    let endpoints = |address: Option<SocketAddr>| match address {
        Some(address) => format!(r#"["udp/{address}"]"#),
        None => "[]".to_owned(),
    };
    for (key, value) in [
        ("mode", r#""peer""#.to_owned()),
        ("scouting/multicast/enabled", "false".to_owned()),
        ("scouting/gossip/enabled", "false".to_owned()),
        ("listen/endpoints", endpoints(listen)),
        ("connect/endpoints", endpoints(connect)),
    ] {
        config.insert_json5(key, &value).expect(key);
    }
    zenoh::open(config).wait().expect("pair nu")
}
