//! Liens sur la boucle locale, ports attribués par le système, attentes bornées.

#![allow(
    dead_code,
    reason = "chaque binaire de test n'emploie qu'une partie de ce module"
)]

pub(crate) mod certs;

use std::any::Any;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use mx_core::NodeId;
use mx_ports::{Destination, Frame, Transport};
use mx_transport_zenoh::{Endpoint, LinkConfig, LinkKey, OpenError, Protocol, ZenohTransport};
use zenoh::Wait;

pub(crate) const A: NodeId = NodeId([0xaa; 32]);
pub(crate) const B: NodeId = NodeId([0xbb; 32]);
pub(crate) const KEY: &str = "mx/1";
pub(crate) const DEADLINE: Duration = Duration::from_secs(30);

/// Port lié par le test : aucun autre socket ne le reçoit avant qu'il soit lâché.
fn hold(protocol: Protocol, ip: IpAddr) -> std::io::Result<(SocketAddr, Box<dyn Any>)> {
    let any_port = SocketAddr::new(ip, 0);
    Ok(match protocol {
        Protocol::Tcp => {
            let listener = TcpListener::bind(any_port)?;
            (listener.local_addr()?, Box::new(listener))
        }
        _ => {
            let socket = UdpSocket::bind(any_port)?;
            (socket.local_addr()?, Box::new(socket))
        }
    })
}

/// Port UDP de la boucle locale, libre à l'instant du choix : pour un bout qui joint ou un lien
/// qui ne doit pas s'ouvrir. Un bout qui doit écouter passe par [`on_free_port`].
pub(crate) fn free_address() -> SocketAddr {
    free_address_for(Protocol::Udp)
}

/// Comme [`free_address`], dans le protocole de transport qui porte `protocol`.
pub(crate) fn free_address_for(protocol: Protocol) -> SocketAddr {
    let (address, _) = hold(protocol, Ipv4Addr::LOCALHOST.into()).expect("port libre");
    address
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

/// Ouvre `config` ; `Err` porte le refus de session, le seul qu'un port pris explique. Toute autre
/// erreur fait échouer le test.
pub(crate) fn try_open(config: LinkConfig) -> Result<ZenohTransport, String> {
    match ZenohTransport::open(config) {
        Ok(link) => Ok(link),
        Err(error @ OpenError::Session) => Err(format!("{error:?}")),
        Err(error) => panic!("lien : {error:?}"),
    }
}

/// Ports essayés au plus quand chacun est trouvé pris.
pub(crate) const ATTEMPTS: u32 = 5;

/// Lie puis lâche aussitôt `address`, dans le protocole de transport de `protocol`.
fn probe(protocol: Protocol, address: SocketAddr) -> std::io::Result<()> {
    match protocol {
        Protocol::Tcp => TcpListener::bind(address).map(drop),
        _ => UdpSocket::bind(address).map(drop),
    }
}

/// Tenu pendant tout appel de [`on_free_port_at`] : sans lui, un appel parallèle peut recevoir le
/// port lâché avant qu'`open` le lie, puis le rendre avant la sonde.
///
/// Il ne vaut que dans un même programme de test : `cargo test` les lance l'un après l'autre, un
/// lanceur à processus parallèles ne serait pas couvert. Et il n'exclut que les appels de l'aide :
/// [`free_address`], les bouts qui joignent, les relais, les pairs nus et les réouvertures au même
/// port lient des ports sans lui.
static OPENING: Mutex<()> = Mutex::new(());

/// [`on_free_port_at`] sur la boucle locale IPv4.
pub(crate) fn on_free_port<P, T>(
    protocol: Protocol,
    prepare: impl FnMut(SocketAddr) -> P,
    open: impl FnMut(SocketAddr, P) -> Result<T, String>,
) -> T {
    on_free_port_at(Ipv4Addr::LOCALHOST.into(), protocol, prepare, open)
}

/// Choisit un port de `ip` et y fait écouter `open`. `prepare` (relais, réglages) tourne pendant
/// que le port est tenu, `open` après qu'il est lâché. Si `open` rend `Err` et que le port est
/// pris, recommence avec un autre, [`ATTEMPTS`] essais en tout.
///
/// Le port est sondé après le refus : lâché entre les deux par son preneur, il paraît libre et le
/// test échoue au lieu de réessayer.
///
/// Un seul appel à la fois dans le programme ([`OPENING`]) : `prepare` et `open` ne rappellent pas
/// l'aide, ils l'attendraient sans fin.
///
/// # Panics
/// Au premier refus sur un port que la sonde ne trouve pas pris (`AddrInUse`), après [`ATTEMPTS`]
/// ports pris, ou si aucun port ne peut être choisi.
pub(crate) fn on_free_port_at<P, T>(
    ip: IpAddr,
    protocol: Protocol,
    mut prepare: impl FnMut(SocketAddr) -> P,
    mut open: impl FnMut(SocketAddr, P) -> Result<T, String>,
) -> T {
    // Des tests paniquent exprès sous le verrou : il ne garde aucune donnée qu'ils abîmeraient.
    let _one_at_a_time = OPENING.lock().unwrap_or_else(PoisonError::into_inner);
    for _ in 0..ATTEMPTS {
        let (address, held) = hold(protocol, ip).expect("port libre");
        let prepared = prepare(address);
        drop(held);
        let refusal = match open(address, prepared) {
            Ok(opened) => return opened,
            Err(refusal) => refusal,
        };
        match probe(protocol, address) {
            Err(error) if error.kind() == ErrorKind::AddrInUse => {}
            probed => panic!("{refusal} sur {address}, port non pris ({probed:?}) : autre panne"),
        }
    }
    panic!("port pris à chacun des {ATTEMPTS} essais");
}

/// Ouvre le bout qui écoute avec les réglages que rend `prepare`, sur un port libre de la boucle
/// locale IPv4. Rend l'adresse retenue, le lien, et ce que `prepare` a créé à côté.
pub(crate) fn listen<P>(
    protocol: Protocol,
    prepare: impl FnMut(SocketAddr) -> (LinkConfig, P),
) -> (SocketAddr, ZenohTransport, P) {
    on_free_port(protocol, prepare, |address, (config, rest)| {
        try_open(config).map(|listener| (address, listener, rest))
    })
}

/// [`listen`] en UDP, sans autre réglage : voisin `B`.
pub(crate) fn listen_udp() -> (SocketAddr, ZenohTransport) {
    let (address, listener, ()) = listen(Protocol::Udp, |address| {
        (config(Endpoint::Listen(address), B), ())
    });
    (address, listener)
}

/// Le bout qui écoute (voisin `B`) et celui qui le joint (voisin `A`), en `protocol`.
pub(crate) fn pair_over(protocol: Protocol) -> (ZenohTransport, ZenohTransport) {
    let (_, listener, dialing) = listen(protocol, |address| {
        let [listening, dialing] = ends(protocol, address, address);
        (listening, dialing)
    });
    (listener, open(dialing))
}

/// [`pair_over`] en UDP.
pub(crate) fn pair() -> (ZenohTransport, ZenohTransport) {
    pair_over(Protocol::Udp)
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
    try_raw_peer(listen, connect).expect("pair nu")
}

/// [`raw_peer`], qui rend le refus de Zenoh : pour un pair qui écoute, sous [`on_free_port`].
pub(crate) fn try_raw_peer(
    listen: Option<SocketAddr>,
    connect: Option<SocketAddr>,
) -> Result<zenoh::Session, String> {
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
    zenoh::open(config)
        .wait()
        .map_err(|error| error.to_string())
}
