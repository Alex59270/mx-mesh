//! Deux moteurs sur deux sockets UDP de la boucle locale, en mode `noise` : de vrais
//! datagrammes, à temps injecté, sans attente réelle.

use std::net::{SocketAddr, UdpSocket};
use std::num::NonZeroU64;

use mx_transport_udp::{BitsPerSecond, UdpTransport};

use super::*;

/// Tours au plus pour se synchroniser : la boucle finit même si aucun datagramme ne passe.
const TURNS: usize = 2_000;

struct Udp(UdpTransport);

impl Transport for Udp {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.0.send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.0.poll_recv()
    }
}

impl PacedTransport for Udp {
    fn released(&mut self, now: Millis) -> ReleasedBytes {
        ReleasedBytes(self.0.release(now).0)
    }
}

fn socket() -> AppResult<(UdpSocket, SocketAddr)> {
    let socket = UdpSocket::bind("127.0.0.1:0")?;
    let address = socket.local_addr()?;
    Ok((socket, address))
}

fn udp_node(side: usize, socket: UdpSocket, remote: SocketAddr) -> AppResult<Node<Udp>> {
    let rate = BitsPerSecond(NonZeroU64::new(1_000_000).ok_or("débit nul")?);
    let transport = UdpTransport::from_socket(socket, remote, id(1 - side))?.with_rate(rate);
    let inner = LinkBudget(transport.budget().0);
    let link = NoiseLink::open(
        Udp(transport),
        identity(side)?,
        id(1 - side),
        HandshakeTiming::default(),
        Draws((1 << 32) + ((side as u64) << 16)),
        inner,
    )?;
    Node::new(side, link, Air::default(), &EngineConfig::class_0(), true)
}

#[test]
fn two_engines_over_udp_sockets_sync_in_noise_mode_with_no_link_up_before_a_session(
) -> AppResult<()> {
    let (first, first_address) = socket()?;
    let (second, second_address) = socket()?;
    let mut nodes = [
        udp_node(0, first, second_address)?,
        udp_node(1, second, first_address)?,
    ];
    let values = [b"du premier".to_vec(), b"du second".to_vec()];
    for (side, node) in nodes.iter_mut().enumerate() {
        node.put(
            &format!("u{side}"),
            Priority::Flash,
            values[side].clone(),
            0,
        )?;
    }
    // Le second ne tourne pas encore : 60 s simulées sans session, donc sans `LinkUp`.
    let mut now = 0;
    for _ in 0..600 {
        nodes[0].turn(now)?;
        now += STEP;
    }
    assert!(!nodes[0].up);
    assert!(nodes[0].events.is_empty(), "{:?}", nodes[0].events);

    let synced = |nodes: &[Node<Udp>; 2]| {
        nodes[0].published.contains_key(&values[1]) && nodes[1].published.contains_key(&values[0])
    };
    for _ in 0..TURNS {
        if synced(&nodes) {
            break;
        }
        for node in &mut nodes {
            node.turn(now)?;
            assert!(!node.up || node.link.session().is_some(), "à {now} ms");
        }
        now += STEP;
        std::thread::yield_now();
    }
    assert!(synced(&nodes), "pas synchronisés à {now} ms simulées");
    for node in &nodes {
        assert!(node.up);
        assert!(matches!(
            node.events.first(),
            Some((_, LinkEvent::Opened(_)))
        ));
    }
    assert_eq!(nodes[0].link.session(), nodes[1].link.session());
    Ok(())
}
