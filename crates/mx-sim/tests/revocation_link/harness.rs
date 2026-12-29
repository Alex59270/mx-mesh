//! Trois hôtes A, B, C, un moteur chacun, liens A–B et B–C, une [`SimLink`] par sens, temps
//! virtuel. Chaque hôte applique la règle d'emploi de `Engine::is_revoked` : demander avant
//! d'ouvrir un lien, avant `LinkUp` et après chaque événement traité ; exécuter les actions, puis
//! `LinkDown`, puis détruire le lien.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use mx_core::{Hlc, Millis, NodeId, OpId, Operation, Priority, PublicKey, UnixMillis};
use mx_crypto::{op_id, open, seal, Ed25519Signer};
use mx_crypto_link::{
    AeadPskLink, Entropy, EntropyError, Epoch, EpochError, EpochStore, HandshakeTiming, KeyId,
    LinkBudget, LinkEvent, LinkKey, LinkPeers, NoiseIdentity, NoiseLink, Psk,
};
use mx_custody::StaticPolicy;
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineConfig, Event, FrameBudget, HostTime, Ingestion,
    LinkId, Output,
};
use mx_ports::{
    AllowAll, Destination, Frame, LocalWrite, Signer, Store, Transport, TransportError,
};
use mx_registry::Registry;
use mx_store_mem::MemStore;
use mx_transport_sim::{LinkParams, Permille, Random, SimLink, SplitMix64};

pub(crate) const A: usize = 0;
pub(crate) const B: usize = 1;
pub(crate) const C: usize = 2;

/// Liaisons câblées.
const WIRES: [(usize, usize); 2] = [(A, B), (B, C)];
/// Signature d'A, B et C, trois nœuds enrôlés.
const SEEDS: [[u8; 32]; 3] = [[0x0a; 32], [0x0b; 32], [0x0c; 32]];
/// Un nœud enrôlé, absent de la chaîne.
const THIRD: [u8; 32] = [0x0d; 32];
/// La seule clé de l'ancre, hors de la chaîne.
const ADMIN: [u8; 32] = [0xad; 32];
/// Un lien qu'aucun hôte de la chaîne n'ouvre.
const OUTSIDE: LinkId = LinkId(9);
/// Un pas de temps virtuel.
pub(crate) const STEP: u64 = 100;
const LATENCY: Millis = Millis(20);
const LOSS_PERMILLE: u16 = 100;
const EPOCH_MS: u64 = 1_800_000_000_000;
const HOUR_MS: u64 = 3_600_000;
/// Appels de `poll_recv` par lien et par pas, en `noise`.
const READS_PER_STEP: usize = 32;
const INNER_BUDGET: LinkBudget = LinkBudget(1_232);

/// Chiffrement des liens d'un essai.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Noise,
    Psk,
}

/// Ce que le lien chiffré a remis à la radio, et ce qu'elle lui a livré.
#[derive(Default)]
struct Buffers {
    outgoing: Vec<Vec<u8>>,
    incoming: VecDeque<Vec<u8>>,
}

struct Port {
    buffers: Rc<RefCell<Buffers>>,
    neighbor: NodeId,
}

impl Transport for Port {
    fn send(&mut self, _to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.buffers.borrow_mut().outgoing.push(frame.bytes);
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let bytes = self.buffers.borrow_mut().incoming.pop_front()?;
        Some((self.neighbor, Frame { bytes }))
    }
}

struct Dice(SplitMix64);

impl Entropy for Dice {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        for chunk in dest.chunks_mut(8) {
            let drawn = self.0.next_u64().to_le_bytes();
            for (slot, byte) in chunk.iter_mut().zip(drawn) {
                *slot = byte;
            }
        }
        Ok(())
    }
}

/// L'époque AES-GCM d'un nœud, unique pour tous ses liens.
#[derive(Default)]
struct Epochs(u32);

impl EpochStore for Epochs {
    fn next_epoch(&mut self) -> Result<Epoch, EpochError> {
        self.0 += 1;
        Ok(Epoch(self.0))
    }
}

enum Sealed {
    Noise(Box<NoiseLink<Port, Dice>>),
    Psk(Box<AeadPskLink<Port>>),
}

/// Le lien d'un hôte vers un voisin.
struct Channel {
    link: Sealed,
    buffers: Rc<RefCell<Buffers>>,
    /// `LinkUp` donné au moteur.
    up: bool,
}

impl Channel {
    fn budget(&self) -> usize {
        match &self.link {
            Sealed::Noise(link) => link.budget().0,
            Sealed::Psk(link) => link.budget().0,
        }
    }

    fn event(&mut self) -> Option<LinkEvent> {
        match &mut self.link {
            Sealed::Noise(link) => link.poll_event(),
            Sealed::Psk(_) => None,
        }
    }

    fn recv(&mut self) -> Option<(NodeId, Frame)> {
        match &mut self.link {
            Sealed::Noise(link) => link.poll_recv(),
            Sealed::Psk(link) => link.poll_recv(),
        }
    }

    fn more(&self) -> bool {
        match &self.link {
            Sealed::Noise(link) => link.more_to_read(),
            Sealed::Psk(_) => false,
        }
    }
}

/// La fermeture d'un lien pour révocation.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Closing {
    pub(crate) peer: usize,
    pub(crate) at: u64,
    /// Valeur de [`Tally::given`] à cet instant.
    pub(crate) given: usize,
    /// Valeur de [`Tally::asked`] à cet instant.
    pub(crate) asked: usize,
}

/// Ce qu'un hôte a fait avec un voisin.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) ups: usize,
    pub(crate) downs: usize,
    /// Trames reçues du voisin et données au moteur.
    pub(crate) given: usize,
    /// Envois que le moteur a demandés vers le voisin, lien présent ou non.
    pub(crate) asked: usize,
}

struct Host {
    engine: Engine<MemStore, Ed25519Signer, AllowAll>,
    channels: BTreeMap<usize, Channel>,
    /// Voisins sans lien parce que leur clé était révoquée.
    refused: BTreeSet<usize>,
    tallies: [Tally; 3],
    closings: Vec<Closing>,
    published: BTreeSet<Vec<u8>>,
    epochs: Epochs,
}

/// Une trame à l'entrée ou à la sortie d'une liaison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Crossing {
    pub(crate) at: u64,
    pub(crate) from: usize,
    pub(crate) to: usize,
    /// Premier octet : le type de message en `noise`.
    pub(crate) kind: u8,
}

pub(crate) struct World {
    mode: Mode,
    seed: u64,
    hosts: [Host; 3],
    radios: BTreeMap<(usize, usize), SimLink>,
    rng: SplitMix64,
    pub(crate) now: u64,
    /// Trames entrées dans une liaison, pertes comprises.
    pub(crate) emitted: Vec<Crossing>,
    /// Trames sorties d'une liaison, lien présent à l'arrivée ou non.
    pub(crate) arrived: Vec<Crossing>,
    /// Liens `noise` ouverts, pour ne jamais redonner le même aléa.
    openings: u64,
}

fn key(seed: [u8; 32]) -> PublicKey {
    Ed25519Signer::from_seed(seed).public_key()
}

fn node_id(seed: [u8; 32]) -> NodeId {
    NodeId(key(seed).0)
}

fn time(now: u64) -> HostTime {
    HostTime::new(UnixMillis(EPOCH_MS + now), Millis(now))
}

fn link_of(peer: usize) -> LinkId {
    LinkId(peer.try_into().expect("indice"))
}

fn registry() -> Registry {
    let admin = Ed25519Signer::from_seed(ADMIN);
    let mut registry = Registry::new("t1", [admin.public_key()]).expect("registre");
    for seed in [SEEDS[A], SEEDS[B], SEEDS[C], THIRD] {
        let (entity, payload) = mx_registry::enrolment("t1", &key(seed)).expect("enrôlement");
        let op = Operation::new(
            entity,
            Vec::new(),
            Hlc::from_raw(1_000),
            admin.public_key(),
            Priority::Flash,
            payload,
        )
        .expect("opération");
        registry
            .admit(&open(seal(&op, &admin).expect("scellée")).expect("ouverte"))
            .expect("admise");
    }
    registry
}

/// Une observation écrite par un nœud de la chaîne.
pub(crate) struct Written {
    pub(crate) value: Vec<u8>,
    pub(crate) id: OpId,
}

/// Qui l'administrateur révoque.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    C,
    Third,
}

impl Target {
    fn key(self) -> PublicKey {
        match self {
            Target::C => key(SEEDS[C]),
            Target::Third => key(THIRD),
        }
    }
}

impl World {
    /// Les trois hôtes, liens ouverts selon la règle, rien encore échangé.
    pub(crate) fn new(mode: Mode, seed: u64) -> Self {
        let hosts = SEEDS.map(|node| {
            let mut config = EngineConfig::default();
            config.link_credit_frames = None;
            Host {
                engine: Engine::with_access(
                    MemStore::new(),
                    Ed25519Signer::from_seed(node),
                    registry(),
                    config,
                    StaticPolicy::unsecured(),
                    AllowAll,
                ),
                channels: BTreeMap::new(),
                refused: BTreeSet::new(),
                tallies: [Tally::default(); 3],
                closings: Vec::new(),
                published: BTreeSet::new(),
                epochs: Epochs::default(),
            }
        });
        let radio = || {
            SimLink::new(LinkParams {
                latency: LATENCY,
                loss: Permille::try_from(LOSS_PERMILLE).expect("au plus 1000"),
            })
        };
        let radios = WIRES
            .into_iter()
            .flat_map(|(left, right)| [(left, right), (right, left)])
            .map(|direction| (direction, radio()))
            .collect();
        let mut world = Self {
            mode,
            seed,
            hosts,
            radios,
            rng: SplitMix64::new(seed),
            now: 0,
            emitted: Vec::new(),
            arrived: Vec::new(),
            openings: 0,
        };
        for (left, right) in WIRES {
            world.open(left, right);
            world.open(right, left);
        }
        world
    }

    /// Ouvre le lien de `side` vers `peer`, sauf si la clé de `peer` y est révoquée.
    fn open(&mut self, side: usize, peer: usize) {
        if self.revoked(side, peer) {
            self.hosts[side].refused.insert(peer);
            return;
        }
        let buffers = Rc::new(RefCell::new(Buffers::default()));
        let (seed, neighbor) = (SEEDS[side], node_id(SEEDS[peer]));
        let port = Port {
            buffers: Rc::clone(&buffers),
            neighbor,
        };
        let link = match self.mode {
            Mode::Noise => {
                let link_key = LinkKey::new([seed[0] ^ 0x40; 32]);
                let signer = Ed25519Signer::from_seed(seed);
                let identity = NoiseIdentity::new(link_key, &signer).expect("identité");
                self.openings += 1;
                let dice = Dice(SplitMix64::new((self.openings << 32) | self.seed));
                let link = NoiseLink::open(
                    port,
                    identity,
                    neighbor,
                    HandshakeTiming::default(),
                    dice,
                    INNER_BUDGET,
                )
                .expect("lien noise");
                Sealed::Noise(Box::new(link))
            }
            Mode::Psk => {
                let link = AeadPskLink::open(
                    port,
                    LinkPeers {
                        local: node_id(seed),
                        neighbor,
                    },
                    KeyId::try_from(1).expect("numéro de clé"),
                    &Psk::new([1; 32]),
                    INNER_BUDGET,
                    &mut self.hosts[side].epochs,
                )
                .expect("lien à clé partagée");
                Sealed::Psk(Box::new(link))
            }
        };
        let channel = Channel {
            link,
            buffers,
            up: false,
        };
        let host = &mut self.hosts[side];
        host.engine
            .set_link_frame_budget(link_of(peer), FrameBudget(channel.budget()));
        host.refused.remove(&peer);
        host.channels.insert(peer, channel);
        // Une clé partagée n'a pas de poignée de main : le lien sert dès son ouverture.
        if self.mode == Mode::Psk {
            self.set_up(side, peer, true);
        }
    }

    /// `side` détruit son lien vers `peer` et en ouvre un neuf, comme après un redémarrage.
    pub(crate) fn reopen(&mut self, side: usize, peer: usize) {
        self.set_up(side, peer, false);
        self.hosts[side].channels.remove(&peer);
        self.open(side, peer);
    }

    fn revoked(&self, side: usize, peer: usize) -> bool {
        self.hosts[side].engine.is_revoked(&key(SEEDS[peer]))
    }

    pub(crate) fn knows_revoked(&self, side: usize, target: Target) -> bool {
        self.hosts[side].engine.is_revoked(&target.key())
    }

    pub(crate) fn has_link(&self, side: usize, peer: usize) -> bool {
        self.hosts[side].channels.contains_key(&peer)
    }

    pub(crate) fn tally(&self, side: usize, peer: usize) -> Tally {
        self.hosts[side].tallies[peer]
    }

    pub(crate) fn closings(&self, side: usize) -> &[Closing] {
        &self.hosts[side].closings
    }

    fn handle(&mut self, side: usize, event: Event) -> Vec<Ingestion> {
        let Output {
            actions,
            ingestions,
        } = self.hosts[side].engine.handle(event).expect("moteur");
        for action in actions {
            match action {
                Action::Send { to, frame } => {
                    let peer = usize::try_from(to.0).expect("indice");
                    let host = &mut self.hosts[side];
                    let Some(tally) = host.tallies.get_mut(peer) else {
                        continue;
                    };
                    tally.asked += 1;
                    let Some(channel) = host.channels.get_mut(&peer) else {
                        continue;
                    };
                    let to = Destination::Peer(node_id(SEEDS[peer]));
                    // Sans session de lien, l'envoi est refusé : le moteur le rattrape.
                    let _ = match &mut channel.link {
                        Sealed::Noise(link) => link.send(&to, frame),
                        Sealed::Psk(link) => link.send(&to, frame),
                    };
                }
                Action::Publish(update) => {
                    self.hosts[side].published.insert(update.value);
                }
                _ => {}
            }
        }
        self.enforce(side);
        ingestions
    }

    /// Ferme chaque lien, poignée de main en cours comprise, dont le voisin est révoqué.
    fn enforce(&mut self, side: usize) {
        let peers: Vec<usize> = self.hosts[side].channels.keys().copied().collect();
        for peer in peers {
            if self.has_link(side, peer) && self.revoked(side, peer) {
                self.close(side, peer);
            }
        }
    }

    fn close(&mut self, side: usize, peer: usize) {
        let now = self.now;
        let host = &mut self.hosts[side];
        let channel = host.channels.remove(&peer);
        host.refused.insert(peer);
        host.closings.push(Closing {
            peer,
            at: now,
            given: host.tallies[peer].given,
            asked: host.tallies[peer].asked,
        });
        host.tallies[peer].downs += 1;
        self.handle(
            side,
            Event::LinkDown {
                link: link_of(peer),
            },
        );
        drop(channel);
    }

    fn set_up(&mut self, side: usize, peer: usize, up: bool) {
        let Some(channel) = self.hosts[side].channels.get_mut(&peer) else {
            return;
        };
        let was = std::mem::replace(&mut channel.up, up);
        let link = link_of(peer);
        let now = time(self.now);
        if up {
            self.hosts[side].tallies[peer].ups += 1;
            self.handle(side, Event::LinkUp { link, now });
        } else if was {
            self.hosts[side].tallies[peer].downs += 1;
            self.handle(side, Event::LinkDown { link });
        }
    }

    fn relay(&mut self, side: usize, peer: usize, event: LinkEvent) {
        let opening = matches!(event, LinkEvent::Opened(_) | LinkEvent::Replaced { .. });
        if opening && self.revoked(side, peer) {
            self.close(side, peer);
            return;
        }
        match event {
            LinkEvent::Opened(_) => self.set_up(side, peer, true),
            LinkEvent::Replaced { .. } => {
                self.set_up(side, peer, false);
                self.set_up(side, peer, true);
            }
            LinkEvent::Closed(_) => self.set_up(side, peer, false),
            _ => {}
        }
    }

    fn read(&mut self, side: usize, peer: usize) {
        for _ in 0..READS_PER_STEP {
            let Some(channel) = self.hosts[side].channels.get_mut(&peer) else {
                return;
            };
            if let Some(event) = channel.event() {
                self.relay(side, peer, event);
            } else if let Some((from, frame)) = channel.recv() {
                self.hosts[side].tallies[peer].given += 1;
                let now = time(self.now);
                self.handle(
                    side,
                    Event::FrameReceived {
                        from: link_of(peer),
                        peer: from,
                        frame,
                        now,
                    },
                );
            } else if let Some(event) = channel.event() {
                self.relay(side, peer, event);
            } else if !channel.more() {
                return;
            }
        }
    }

    /// Le pas d'un hôte : recevoir, lire, sonder, `Tick`, émettre.
    fn step_of(&mut self, side: usize) {
        let now = self.now;
        for (&(from, to), radio) in &mut self.radios {
            if to != side {
                continue;
            }
            for frame in radio.deliver_due(Millis(now)) {
                let kind = frame.bytes.first().copied().unwrap_or(0);
                self.arrived.push(Crossing {
                    at: now,
                    from,
                    to,
                    kind,
                });
                if let Some(channel) = self.hosts[to].channels.get(&from) {
                    channel.buffers.borrow_mut().incoming.push_back(frame.bytes);
                }
            }
        }
        let peers: Vec<usize> = self.hosts[side].channels.keys().copied().collect();
        for &peer in &peers {
            self.read(side, peer);
        }
        for channel in self.hosts[side].channels.values_mut() {
            if let Sealed::Noise(link) = &mut channel.link {
                link.poll(Millis(now)).expect("aléa");
            }
        }
        self.handle(side, Event::Tick { now: time(now) });
        for (&peer, channel) in &self.hosts[side].channels {
            let outgoing = std::mem::take(&mut channel.buffers.borrow_mut().outgoing);
            let radio = self.radios.get_mut(&(side, peer)).expect("liaison câblée");
            for bytes in outgoing {
                self.emitted.push(Crossing {
                    at: now,
                    from: side,
                    to: peer,
                    kind: bytes.first().copied().unwrap_or(0),
                });
                radio.send(Millis(now), Frame { bytes }, &mut self.rng);
            }
        }
        // « Redemander de temps en temps » : rouvrir si la réponse est redevenue fausse.
        let refused: Vec<usize> = self.hosts[side].refused.iter().copied().collect();
        for peer in refused {
            self.open(side, peer);
        }
    }

    pub(crate) fn step(&mut self) {
        self.now += STEP;
        for side in [A, B, C] {
            self.step_of(side);
        }
    }

    pub(crate) fn run(&mut self, millis: u64) {
        for _ in 0..millis / STEP {
            self.step();
        }
    }

    /// Écrit une observation chez `side`.
    pub(crate) fn put(&mut self, side: usize, name: &str) -> Written {
        let value = name.as_bytes().to_vec();
        let write = LocalWrite {
            entity: format!("/t1/c42/obs/track/{name}").parse().expect("nom"),
            priority: Priority::Flash,
            payload: value.clone(),
        };
        let now = time(self.now);
        let ingestions = self.handle(side, Event::LocalWrite { write, now });
        let [Ingestion::Inserted(id)] = ingestions[..] else {
            panic!("écriture locale non insérée : {ingestions:?}");
        };
        Written { value, id }
    }

    /// Donne à `side` l'opération `op`, signée par `seed`, par un lien hors de la chaîne.
    fn hand_over(&mut self, side: usize, op: &Operation, seed: [u8; 32]) -> Vec<Ingestion> {
        let envelope = seal(op, &Ed25519Signer::from_seed(seed)).expect("auteur");
        let frame = encode_envelope_frame(&envelope, 400).expect("tient");
        let now = time(self.now);
        self.handle(
            side,
            Event::FrameReceived {
                from: OUTSIDE,
                peer: NodeId([0; 32]),
                frame,
                now,
            },
        )
    }

    /// L'administrateur révoque `target` depuis son poste : A seul reçoit l'opération. L'horizon
    /// est une heure après l'heure simulée.
    pub(crate) fn revoke(&mut self, target: Target) {
        let horizon = Hlc::from_raw((EPOCH_MS + self.now + HOUR_MS) << 16);
        let (entity, payload) =
            mx_registry::revocation("t1", &target.key(), horizon).expect("révocation");
        let op = Operation::new(
            entity,
            Vec::new(),
            Hlc::from_raw((EPOCH_MS + self.now) << 16),
            key(ADMIN),
            Priority::Flash,
            payload,
        )
        .expect("opération");
        let ingestions = self.hand_over(A, &op, ADMIN);
        assert_eq!(ingestions, [Ingestion::Inserted(op_id(&op))]);
    }

    /// Donne à `side` l'écriture `id` relue dans le journal de C, rescellée avec sa clé. Vrai si
    /// `side` l'insère sous cet identifiant.
    pub(crate) fn hand_over_from_c(&mut self, side: usize, id: OpId) -> bool {
        let store = self.hosts[C].engine.store();
        let op = store.get(&id).expect("journal de C").expect("écrite par C");
        let ingestions = self.hand_over(side, op.op(), SEEDS[C]);
        ingestions == [Ingestion::Inserted(id)]
    }

    pub(crate) fn published(&self, side: usize, value: &[u8]) -> bool {
        self.hosts[side].published.contains(value)
    }
}
