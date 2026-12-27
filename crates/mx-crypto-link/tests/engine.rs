//! Deux moteurs reliés par de vraies sockets UDP à travers le lien chiffré.

use std::cell::RefCell;
use std::error::Error;
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::num::NonZeroU64;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use mx_core::{Hlc, Millis, NodeId, Operation, Priority, UnixMillis};
use mx_crypto::{open, seal, Ed25519Signer};
use mx_crypto_link::{
    AeadPskLink, Epoch, EpochError, EpochStore, KeyId, LinkBudget, LinkPeers, LinkStats,
    PacedTransport, Psk, ReleasedBytes, MIN_BUDGET,
};
use mx_custody::StaticPolicy;
use mx_engine::{Action, Engine, EngineConfig, Event, FrameBudget, HostTime, LinkId, Output};
use mx_ports::{AllowAll, Destination, Frame, LocalWrite, Signer, Transport, TransportError};
use mx_registry::Registry;
use mx_store_mem::MemStore;
use mx_transport_udp::{BitsPerSecond, Datagrams, UdpTransport};

type AppResult<T> = Result<T, Box<dyn Error>>;
type Wire = Rc<RefCell<Vec<Vec<u8>>>>;

const LINK: LinkId = LinkId(0);
const SEEDS: [[u8; 32]; 2] = [[0x0a; 32], [0x0b; 32]];
const VALUES: [&[u8]; 2] = [&[0x41; 48], &[0x42; 48]];
const DEADLINE: Duration = Duration::from_secs(10);
/// Longueur d'un fragment de trame mx cherché dans les datagrammes.
const FRAGMENT: usize = 8;

/// Socket réelle qui garde une copie de ce qu'elle émet.
struct Tap {
    socket: UdpSocket,
    wire: Wire,
}

impl Datagrams for Tap {
    fn send_to(&mut self, datagram: &[u8], to: SocketAddr) -> io::Result<()> {
        self.wire.borrow_mut().push(datagram.to_vec());
        Datagrams::send_to(&mut self.socket, datagram, to)
    }

    fn receive(&mut self, buffer: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        self.socket.receive(buffer)
    }
}

/// Le lien UDP, avec l'heure qu'il attend pour dire ce qu'il a écoulé.
struct Udp(UdpTransport<Tap>);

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

struct Once(u32);

impl EpochStore for Once {
    fn next_epoch(&mut self) -> Result<Epoch, EpochError> {
        self.0 += 1;
        Ok(Epoch(self.0))
    }
}

struct Node {
    engine: Engine<MemStore, Ed25519Signer, AllowAll>,
    link: AeadPskLink<Udp>,
    neighbor: NodeId,
    /// Trames mx remises au lien, avant chiffrement.
    plain: Vec<Vec<u8>>,
    start: Instant,
}

fn id(seed: [u8; 32]) -> NodeId {
    NodeId(Ed25519Signer::from_seed(seed).public_key().0)
}

fn registry() -> AppResult<Registry> {
    let admin = Ed25519Signer::from_seed([0xad; 32]);
    let mut registry = Registry::new("t1", [admin.public_key()])?;
    for seed in SEEDS {
        let key = Ed25519Signer::from_seed(seed).public_key();
        let (entity, payload) = mx_registry::enrolment("t1", &key)?;
        let op = Operation::new(
            entity,
            Vec::new(),
            Hlc::from_raw(1_000),
            admin.public_key(),
            Priority::Flash,
            payload,
        )?;
        registry.admit(&open(seal(&op, &admin)?)?)?;
    }
    Ok(registry)
}

fn udp(socket: UdpSocket, remote: SocketAddr, neighbor: NodeId, wire: &Wire) -> UdpTransport<Tap> {
    let tap = Tap {
        socket,
        wire: Rc::clone(wire),
    };
    UdpTransport::with_datagrams(tap, remote, neighbor)
}

fn secure(
    inner: UdpTransport<Tap>,
    local: NodeId,
    neighbor: NodeId,
    epochs: &mut Once,
) -> AppResult<AeadPskLink<Udp>> {
    let budget = LinkBudget(inner.budget().0);
    Ok(AeadPskLink::open(
        Udp(inner),
        LinkPeers { local, neighbor },
        KeyId::try_from(1)?,
        &Psk::new([0x33; 32]),
        budget,
        epochs,
    )?)
}

fn socket() -> AppResult<(UdpSocket, SocketAddr)> {
    let socket = UdpSocket::bind("127.0.0.1:0")?;
    socket.set_nonblocking(true)?;
    let address = socket.local_addr()?;
    Ok((socket, address))
}

impl Node {
    fn open(side: usize, socket: UdpSocket, remote: SocketAddr, wire: &Wire) -> AppResult<Self> {
        let (local, neighbor) = (id(SEEDS[side]), id(SEEDS[1 - side]));
        let inner = udp(socket, remote, neighbor, wire);
        let link = secure(inner, local, neighbor, &mut Once(0))?;
        let mut config = EngineConfig::default();
        config.link_credit_frames = None;
        let mut engine = Engine::with_access(
            MemStore::new(),
            Ed25519Signer::from_seed(SEEDS[side]),
            registry()?,
            config,
            StaticPolicy::unsecured(),
            AllowAll,
        );
        engine.set_link_frame_budget(LINK, FrameBudget(link.budget().0));
        let mut node = Self {
            engine,
            link,
            neighbor,
            plain: Vec::new(),
            start: Instant::now(),
        };
        let now = node.time()?;
        node.handle(Event::LinkUp { link: LINK, now })?;
        Ok(node)
    }

    fn time(&self) -> AppResult<HostTime> {
        let monotonic = u64::try_from(self.start.elapsed().as_millis())?;
        Ok(HostTime::new(
            UnixMillis(1_800_000_000_000 + monotonic),
            Millis(monotonic),
        ))
    }

    fn handle(&mut self, event: Event) -> AppResult<Vec<Vec<u8>>> {
        let Output { actions, .. } = self.engine.handle(event)?;
        let mut published = Vec::new();
        for action in actions {
            match action {
                Action::Send { frame, .. } => {
                    self.plain.push(frame.bytes.clone());
                    self.link.send(&Destination::Peer(self.neighbor), frame)?;
                }
                Action::Publish(update) => published.push(update.value),
                _ => {}
            }
        }
        Ok(published)
    }

    fn write(&mut self, entity: &str, value: &[u8]) -> AppResult<()> {
        let write = LocalWrite {
            entity: entity.parse()?,
            priority: Priority::Routine,
            payload: value.to_vec(),
        };
        let now = self.time()?;
        self.handle(Event::LocalWrite { write, now })?;
        Ok(())
    }

    fn step(&mut self) -> AppResult<Vec<Vec<u8>>> {
        let mut published = Vec::new();
        for _ in 0..64 {
            let Some((peer, frame)) = self.link.poll_recv() else {
                break;
            };
            let now = self.time()?;
            published.extend(self.handle(Event::FrameReceived {
                from: LINK,
                peer,
                frame,
                now,
            })?);
        }
        let now = self.time()?;
        published.extend(self.handle(Event::Tick { now })?);
        Ok(published)
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[test]
fn two_engines_synchronise_and_no_mx_frame_fragment_is_readable_on_udp() -> AppResult<()> {
    let wire = Wire::default();
    let (first, first_address) = socket()?;
    let (second, second_address) = socket()?;
    let mut a = Node::open(0, first, second_address, &wire)?;
    let mut b = Node::open(1, second, first_address, &wire)?;
    let start = Instant::now();
    let mut seen = [false; 2];
    let mut written: Option<Instant> = None;
    while seen != [true; 2] {
        assert!(
            start.elapsed() < DEADLINE,
            "pas de synchronisation : {seen:?}"
        );
        if written.is_none_or(|at| at.elapsed() > Duration::from_millis(500)) {
            a.write("/t1/c42/obs/track/a", VALUES[0])?;
            b.write("/t1/c42/obs/track/b", VALUES[1])?;
            written = Some(Instant::now());
        }
        seen[1] |= b.step()?.iter().any(|value| value == VALUES[0]);
        seen[0] |= a.step()?.iter().any(|value| value == VALUES[1]);
        // Une trame écartée arrête le test sans attendre le délai.
        assert_eq!(a.link.stats(), LinkStats::default());
        assert_eq!(b.link.stats(), LinkStats::default());
        thread::sleep(Duration::from_millis(5));
    }

    let plain: Vec<&Vec<u8>> = a.plain.iter().chain(&b.plain).collect();
    for value in VALUES {
        assert!(plain.iter().any(|frame| contains(frame, value)));
    }
    let wire = wire.borrow();
    assert!(!wire.is_empty());
    // Après l'en-tête en clair (identifiant de clé, époque, compteur).
    let sealed: Vec<&[u8]> = wire.iter().map(|datagram| &datagram[9..]).collect();
    for frame in plain {
        for fragment in frame.windows(FRAGMENT) {
            assert!(
                !sealed.iter().any(|bytes| contains(bytes, fragment)),
                "fragment de trame mx lisible : {fragment:02x?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_declared_rate_returns_exactly_the_bytes_of_the_mx_frames() -> AppResult<()> {
    let (first, _) = socket()?;
    let (_second, second_address) = socket()?;
    let rate = BitsPerSecond(NonZeroU64::new(8_000).ok_or("débit nul")?);
    let inner = udp(first, second_address, id(SEEDS[1]), &Wire::default()).with_rate(rate);
    let mut link = secure(inner, id(SEEDS[0]), id(SEEDS[1]), &mut Once(0))?;
    let mut now = 0;
    assert_eq!(link.release(Millis(now)), ReleasedBytes(0));
    for len in [1, 100, 500] {
        let frame = Frame {
            bytes: vec![0; len],
        };
        link.send(&Destination::Peer(id(SEEDS[1])), frame)?;
    }
    let mut returned = 0;
    for _ in 0..100 {
        now += 7;
        returned += link.release(Millis(now)).0;
    }
    assert_eq!(returned, 601);
    Ok(())
}

#[test]
fn the_minimum_budget_is_the_one_of_the_udp_transport() {
    assert_eq!(MIN_BUDGET.0, mx_transport_udp::MIN_BUDGET.0);
}
