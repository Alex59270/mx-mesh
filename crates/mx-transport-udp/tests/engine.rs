//! Le vrai moteur sur un lien à débit déclaré lent, au temps donné par le test.

use std::error::Error;
use std::net::SocketAddr;
use std::num::NonZeroU64;

use mx_core::{Hlc, Millis, NodeId, Operation, Priority, UnixMillis};
use mx_crypto::{open, seal, Ed25519Signer};
use mx_custody::StaticPolicy;
use mx_engine::{
    Action, Engine, EngineConfig, Event, FrameBudget, HostTime, LinkId, Output, ReleasedBytes,
};
use mx_ports::{AllowAll, Destination, LocalWrite, Signer, Transport};
use mx_registry::Registry;
use mx_store_mem::MemStore;
use mx_transport_udp::{BitsPerSecond, MemSocket, Mtu, UdpTransport};

type AppResult<T> = Result<T, Box<dyn Error>>;

const LINK: LinkId = LinkId(0);
const NEIGHBOR: NodeId = NodeId([0xbb; 32]);
const EPOCH: u64 = 1_800_000_000_000;
const ROUTINE: [u8; 24] = [0x52; 24];
const FLASH: [u8; 24] = [0x46; 24];
const ROUTINES: usize = 20;

struct Node {
    engine: Engine<MemStore, Ed25519Signer, AllowAll>,
    link: UdpTransport<MemSocket>,
    now: u64,
    /// Datagrammes émis, dans l'ordre.
    wire: Vec<Vec<u8>>,
}

fn registry() -> AppResult<Registry> {
    let admin = Ed25519Signer::from_seed([0xad; 32]);
    let mut registry = Registry::new("t1", [admin.public_key()])?;
    let key = Ed25519Signer::from_seed([0x0a; 32]).public_key();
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
    Ok(registry)
}

impl Node {
    /// Lien à 200 o par seconde, dont le budget est passé au moteur ; l'amorçage est terminé.
    fn open(mtu: Option<Mtu>) -> AppResult<Self> {
        let remote: SocketAddr = "[2001:db8::2]:47000".parse()?;
        let rate = BitsPerSecond(NonZeroU64::new(1_600).ok_or("débit nul")?);
        let mut link =
            UdpTransport::with_datagrams(MemSocket::default(), remote, NEIGHBOR).with_rate(rate);
        if let Some(mtu) = mtu {
            link = link.with_mtu(mtu)?;
        }
        let mut engine = Engine::with_access(
            MemStore::new(),
            Ed25519Signer::from_seed([0x0a; 32]),
            registry()?,
            EngineConfig::default(),
            StaticPolicy::unsecured(),
            AllowAll,
        );
        engine.set_link_frame_budget(LINK, FrameBudget(link.budget().0));
        let mut node = Self {
            engine,
            link,
            now: 0,
            wire: Vec::new(),
        };
        let now = node.time();
        node.handle(Event::LinkUp { link: LINK, now })?;
        // Le moteur ne vide pas un lien tant que son amorçage dure ; sans voisin, il finit seul.
        for _ in 0..1_200 {
            node.step()?;
        }
        Ok(node)
    }

    fn time(&self) -> HostTime {
        HostTime::new(UnixMillis(EPOCH + self.now), Millis(self.now))
    }

    fn handle(&mut self, event: Event) -> AppResult<()> {
        let Output { actions, .. } = self.engine.handle(event)?;
        for action in actions {
            if let Action::Send { frame, .. } = action {
                self.link.send(&Destination::Peer(NEIGHBOR), frame)?;
            }
        }
        let sent = self.link.datagrams_mut().take_sent();
        self.wire.extend(sent.into_iter().map(|(_, bytes)| bytes));
        Ok(())
    }

    /// Avance de 100 ms : rend au moteur ce que le lien a écoulé, puis donne l'heure.
    fn step(&mut self) -> AppResult<()> {
        self.now += 100;
        let released = self.link.release(Millis(self.now));
        let now = self.time();
        if released.0 > 0 {
            self.handle(Event::LinkReady {
                link: LINK,
                bytes: ReleasedBytes(released.0),
                now,
            })?;
        }
        self.handle(Event::Tick { now })
    }

    fn write(&mut self, entity: &str, priority: Priority, value: &[u8]) -> AppResult<()> {
        let write = LocalWrite {
            entity: entity.parse()?,
            priority,
            payload: value.to_vec(),
        };
        let now = self.time();
        self.handle(Event::LocalWrite { write, now })
    }

    /// Les marques des écritures, dans l'ordre où elles sont parties sur le fil.
    fn departures(&self) -> Vec<Priority> {
        let mut departures = Vec::new();
        for datagram in &self.wire {
            for window in datagram.windows(ROUTINE.len()) {
                if window == ROUTINE {
                    departures.push(Priority::Routine);
                } else if window == FLASH {
                    departures.push(Priority::Flash);
                }
            }
        }
        departures
    }
}

#[test]
fn a_flash_written_on_a_saturated_slow_link_leaves_before_the_queued_routines() -> AppResult<()> {
    // MTU 248 en IPv6 : 200 o de budget.
    let mut node = Node::open(Some(Mtu(248)))?;
    for n in 0..ROUTINES {
        let entity = format!("/t1/c42/obs/track/{n}");
        node.write(&entity, Priority::Routine, &ROUTINE)?;
    }
    for _ in 0..3 {
        node.step()?;
    }
    let before = node.departures().len();
    assert!(
        before < ROUTINES - 1,
        "le lien n'est pas saturé : {before} départs"
    );
    node.write("/t1/c42/obs/track/alerte", Priority::Flash, &FLASH)?;
    for _ in 0..600 {
        node.step()?;
    }
    let departures = node.departures();
    assert_eq!(departures.len(), ROUTINES + 1, "{departures:?}");
    assert_eq!(
        departures.get(before),
        Some(&Priority::Flash),
        "{departures:?}"
    );
    Ok(())
}

#[test]
fn a_write_larger_than_the_engine_default_leaves_on_the_budget_of_the_link() -> AppResult<()> {
    let mut node = Node::open(None)?;
    node.write("/t1/c42/obs/track/long", Priority::Flash, &[0x4c; 600])?;
    for _ in 0..100 {
        node.step()?;
    }
    assert!(node
        .wire
        .iter()
        .any(|datagram| datagram.windows(600).any(|bytes| bytes == [0x4c; 600])));
    Ok(())
}
