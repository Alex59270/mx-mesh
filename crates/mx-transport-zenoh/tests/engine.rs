//! Deux moteurs complets reliés par l'adaptateur sur la boucle locale, sans routeur.

mod common;

use std::collections::BTreeSet;
use std::error::Error;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::num::NonZeroU64;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::*;
use mx_core::{Hlc, Millis, NodeId, Operation, Priority, UnixMillis};
use mx_crypto::{open as open_envelope, seal, Ed25519Signer};
use mx_custody::StaticPolicy;
use mx_engine::{
    Action, Engine, EngineConfig, Event, FrameBudget, HostTime, LinkId, Output, ReleasedBytes,
    DEFAULT_LINK_CREDIT_FRAMES,
};
use mx_ports::{AllowAll, Destination, EntityUpdate, LocalWrite, Signer, Transport};
use mx_registry::Registry;
use mx_store_mem::MemStore;
use mx_transport_zenoh::{BitsPerSecond, LinkConfig, Mtu, Protocol, ZenohTransport};

type AppResult<T> = Result<T, Box<dyn Error>>;

const LINK: LinkId = LinkId(0);
/// Trames lues au plus par tour.
const FRAMES_PER_STEP: usize = 64;
const SEEDS: [[u8; 32]; 2] = [[0x0a; 32], [0x0b; 32]];

fn identity(seed: [u8; 32]) -> NodeId {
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
        registry.admit(&open_envelope(seal(&op, &admin)?)?)?;
    }
    Ok(registry)
}

struct Node {
    engine: Engine<MemStore, Ed25519Signer, AllowAll>,
    link: ZenohTransport,
    start: Instant,
    /// Octets de trames remis au lien.
    sent: usize,
}

impl Node {
    /// L'hôte suit la règle du lien : sans débit déclaré, le moteur n'a pas de crédit.
    fn open(seed: [u8; 32], config: LinkConfig) -> AppResult<Self> {
        let rate = config.rate;
        Self::over(seed, open(config), rate)
    }

    /// Comme [`Node::open`], sur un lien déjà ouvert au débit `rate`.
    fn over(seed: [u8; 32], link: ZenohTransport, rate: Option<BitsPerSecond>) -> AppResult<Self> {
        let mut engine_config = EngineConfig::default();
        if rate.is_none() {
            engine_config.link_credit_frames = None;
        }
        let mut engine = Engine::with_access(
            MemStore::new(),
            Ed25519Signer::from_seed(seed),
            registry()?,
            engine_config,
            StaticPolicy::unsecured(),
            AllowAll,
        );
        engine.set_link_frame_budget(LINK, FrameBudget(link.budget().0));
        let mut node = Self {
            engine,
            link,
            start: Instant::now(),
            sent: 0,
        };
        let now = node.now()?;
        node.handle(Event::LinkUp { link: LINK, now })?;
        Ok(node)
    }

    fn now(&self) -> AppResult<HostTime> {
        let unix = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        Ok(HostTime::new(
            UnixMillis(u64::try_from(unix)?),
            self.monotonic()?,
        ))
    }

    fn monotonic(&self) -> AppResult<Millis> {
        Ok(Millis(u64::try_from(self.start.elapsed().as_millis())?))
    }

    fn handle(&mut self, event: Event) -> AppResult<Vec<EntityUpdate>> {
        let Output { actions, .. } = self.engine.handle(event)?;
        let mut updates = Vec::new();
        for action in actions {
            match action {
                Action::Send { frame, .. } => {
                    let to = Destination::Peer(self.link.neighbor());
                    self.sent += frame.bytes.len();
                    self.link.send(&to, frame)?;
                }
                Action::Publish(update) => updates.push(update),
                _ => {}
            }
        }
        Ok(updates)
    }

    fn write(&mut self, entity: &str, value: &[u8]) -> AppResult<Vec<EntityUpdate>> {
        let write = LocalWrite {
            entity: entity.parse()?,
            priority: Priority::Routine,
            payload: value.to_vec(),
        };
        let now = self.now()?;
        self.handle(Event::LocalWrite { write, now })
    }

    /// Rend au moteur ce que le lien a écoulé, lit les trames arrivées puis donne l'heure.
    fn step(&mut self) -> AppResult<Vec<EntityUpdate>> {
        let mut updates = Vec::new();
        let released = self.link.release(self.monotonic()?);
        if released.0 > 0 {
            let now = self.now()?;
            updates.extend(self.handle(Event::LinkReady {
                link: LINK,
                bytes: ReleasedBytes(released.0),
                now,
            })?);
        }
        for _ in 0..FRAMES_PER_STEP {
            let Some((peer, frame)) = self.link.poll_recv() else {
                break;
            };
            let now = self.now()?;
            updates.extend(self.handle(Event::FrameReceived {
                from: LINK,
                peer,
                frame,
                now,
            })?);
        }
        let now = self.now()?;
        updates.extend(self.handle(Event::Tick { now })?);
        Ok(updates)
    }
}

/// Le nœud qui écoute et celui qui le joint.
fn nodes(mtu: Option<Mtu>, rate: Option<BitsPerSecond>) -> AppResult<(Node, Node)> {
    nodes_over(Protocol::Udp, mtu, rate)
}

fn nodes_over(
    protocol: Protocol,
    mtu: Option<Mtu>,
    rate: Option<BitsPerSecond>,
) -> AppResult<(Node, Node)> {
    nodes_at(protocol, Ipv4Addr::LOCALHOST.into(), mtu, rate)
}

fn nodes_at(
    protocol: Protocol,
    ip: IpAddr,
    mtu: Option<Mtu>,
    rate: Option<BitsPerSecond>,
) -> AppResult<(Node, Node)> {
    let [a, b] = SEEDS;
    let (listener, dialing) = on_free_port_at(
        ip,
        protocol,
        |address| {
            let [mut listening, mut dialing] = ends(protocol, address, address);
            for (end, neighbor) in [(&mut listening, b), (&mut dialing, a)] {
                end.neighbor = identity(neighbor);
                end.mtu = mtu;
                end.rate = rate;
            }
            [listening, dialing]
        },
        |_, [listening, dialing]| try_open(listening).map(|listener| (listener, dialing)),
    );
    Ok((Node::over(a, listener, rate)?, Node::open(b, dialing)?))
}

/// Fait tourner les deux nœuds jusqu'à ce que `to` publie `value`, que `from` réécrit à
/// intervalle régulier.
fn publishes(from: &mut Node, to: &mut Node, entity: &str, value: &[u8]) -> AppResult<bool> {
    let start = Instant::now();
    let mut written: Option<Instant> = None;
    while start.elapsed() < DEADLINE {
        if written.is_none_or(|at| at.elapsed() > Duration::from_millis(500)) {
            from.write(entity, value)?;
            written = Some(Instant::now());
        }
        from.step()?;
        let updates = to.step()?;
        if updates
            .iter()
            .any(|update| update.entity.as_str() == entity && update.value == value)
        {
            return Ok(true);
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(false)
}

#[test]
fn a_write_on_one_engine_is_published_by_the_other_both_ways() -> AppResult<()> {
    let (mut a, mut b) = nodes(None, None)?;
    assert!(publishes(&mut a, &mut b, "/t1/c42/obs/track/a", b"de a")?);
    assert!(publishes(&mut b, &mut a, "/t1/c42/obs/track/b", b"de b")?);
    Ok(())
}

fn syncs_both_ways((mut a, mut b): (Node, Node)) -> AppResult<()> {
    assert!(publishes(&mut a, &mut b, "/t1/c42/obs/track/a", b"de a")?);
    assert!(publishes(&mut b, &mut a, "/t1/c42/obs/track/b", b"de b")?);
    Ok(())
}

#[test]
fn two_engines_sync_over_tcp() -> AppResult<()> {
    syncs_both_ways(nodes_over(Protocol::Tcp, None, None)?)
}

#[test]
fn two_engines_sync_over_quic() -> AppResult<()> {
    syncs_both_ways(nodes_over(Protocol::Quic, None, None)?)
}

#[test]
fn two_engines_sync_over_quic_on_ipv6() -> AppResult<()> {
    let ip = Ipv6Addr::LOCALHOST.into();
    syncs_both_ways(nodes_at(Protocol::Quic, ip, None, None)?)
}

/// Douze écritures d'un coup, plusieurs fois le crédit par défaut, arrivent toutes.
fn emission_goes_past_the_default_credit(rate: Option<BitsPerSecond>) -> AppResult<()> {
    // MTU 243 en IPv4 : 200 o de budget, donc 800 o de crédit.
    let (mut a, mut b) = nodes(Some(Mtu(243)), rate)?;
    let credit = rate.map(|_| DEFAULT_LINK_CREDIT_FRAMES);
    assert_eq!(a.engine.link_credit_frames(LINK), credit);
    assert!(publishes(&mut a, &mut b, "/t1/c42/obs/track/a", b"ouvert")?);
    let entities: BTreeSet<String> = (0..12).map(|n| format!("/t1/c42/obs/track/{n}")).collect();
    let before = a.sent;
    for entity in &entities {
        a.write(entity, &[0x33; 100])?;
    }
    let mut missing = entities;
    let start = Instant::now();
    while !missing.is_empty() && start.elapsed() < DEADLINE {
        a.step()?;
        for update in b.step()? {
            missing.remove(update.entity.as_str());
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(missing, BTreeSet::new());
    let credit_bytes = DEFAULT_LINK_CREDIT_FRAMES.get() * a.link.budget().0;
    assert!(a.sent - before > credit_bytes, "{}", a.sent - before);
    Ok(())
}

#[test]
fn emission_goes_on_past_the_default_credit_with_a_declared_rate() -> AppResult<()> {
    let rate = NonZeroU64::new(80_000).ok_or("débit nul")?;
    emission_goes_past_the_default_credit(Some(BitsPerSecond(rate)))
}

#[test]
fn emission_goes_on_past_the_default_credit_without_a_declared_rate() -> AppResult<()> {
    emission_goes_past_the_default_credit(None)
}
