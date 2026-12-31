//! Un nœud complet sur un lien UDP : moteur, stockage en mémoire et boucle de pilotage.

use std::error::Error;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use mx_core::{Hlc, Millis, NodeId, Operation, Priority, UnixMillis};
use mx_crypto::{open, seal, Ed25519Signer};
use mx_custody::StaticPolicy;
use mx_engine::{Action, Engine, EngineConfig, Event, HostTime, LinkId, Output};
use mx_ports::{AllowAll, Destination, EntityUpdate, LocalWrite, Signer, Transport};
use mx_registry::Registry;
use mx_store_mem::MemStore;
use mx_transport_udp::UdpTransport;

pub(crate) type AppResult<T> = Result<T, Box<dyn Error>>;

const LINK: LinkId = LinkId(0);

/// Trames lues au plus par tour, pour que le `Tick` passe même sous un flot continu.
const FRAMES_PER_STEP: usize = 64;

/// Graines de démonstration, publiques : aucun secret n'est protégé par ces clés.
const ADMIN_SEED: [u8; 32] = [0xad; 32];

#[derive(Debug, Clone, Copy)]
pub(crate) enum Role {
    A,
    B,
}

impl Role {
    fn seed(self) -> [u8; 32] {
        match self {
            Self::A => [0x0a; 32],
            Self::B => [0x0b; 32],
        }
    }

    fn neighbor(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}

/// Registre du théâtre `t1` qui enrôle les deux nœuds.
fn registry() -> AppResult<Registry> {
    let admin = Ed25519Signer::from_seed(ADMIN_SEED);
    let mut registry = Registry::new("t1", [admin.public_key()])?;
    for role in [Role::A, Role::B] {
        let key = Ed25519Signer::from_seed(role.seed()).public_key();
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

pub(crate) struct Node {
    engine: Engine<MemStore, Ed25519Signer, AllowAll>,
    link: UdpTransport,
    start: Instant,
}

impl Node {
    pub(crate) fn open(role: Role, socket: UdpSocket, remote: SocketAddr) -> AppResult<Self> {
        let neighbor = NodeId(
            Ed25519Signer::from_seed(role.neighbor().seed())
                .public_key()
                .0,
        );
        let mut config = EngineConfig::default();
        // Sans débit déclaré, UDP n'annonce pas ses octets : un crédit ne serait jamais rendu.
        config.link_credit_frames = None;
        let mut node = Self {
            engine: Engine::with_access(
                MemStore::new(),
                Ed25519Signer::from_seed(role.seed()),
                registry()?,
                config,
                StaticPolicy::unsecured(),
                AllowAll,
            ),
            link: UdpTransport::from_socket(socket, remote, neighbor)?,
            start: Instant::now(),
        };
        let now = node.now()?;
        node.handle(Event::LinkUp { link: LINK, now })?;
        Ok(node)
    }

    fn now(&self) -> AppResult<HostTime> {
        let unix = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        let monotonic = self.start.elapsed().as_millis();
        Ok(HostTime::new(
            UnixMillis(u64::try_from(unix)?),
            Millis(u64::try_from(monotonic)?),
        ))
    }

    /// Passe un événement au moteur, émet les trames qu'il rend et rend les publications.
    fn handle(&mut self, event: Event) -> AppResult<Vec<EntityUpdate>> {
        let Output { actions, .. } = self.engine.handle(event)?;
        let mut updates = Vec::new();
        for action in actions {
            match action {
                Action::Send { frame, .. } => {
                    let to = Destination::Peer(self.link.neighbor());
                    if let Err(error) = self.link.send(&to, frame) {
                        eprintln!("trame non émise : {error}");
                    }
                }
                Action::Publish(update) => updates.push(update),
                _ => {}
            }
        }
        Ok(updates)
    }

    pub(crate) fn write(&mut self, entity: &str, value: &[u8]) -> AppResult<Vec<EntityUpdate>> {
        let write = LocalWrite {
            entity: entity.parse()?,
            priority: Priority::Routine,
            payload: value.to_vec(),
        };
        let now = self.now()?;
        self.handle(Event::LocalWrite { write, now })
    }

    /// Lit les trames arrivées puis donne l'heure au moteur.
    pub(crate) fn step(&mut self) -> AppResult<Vec<EntityUpdate>> {
        let mut updates = Vec::new();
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
