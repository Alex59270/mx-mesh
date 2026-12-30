//! Trois hôtes A, B, C, un moteur chacun, liens A–B et B–C, à temps et fil simulés. Chaque hôte
//! applique la règle d'emploi de `Engine::is_revoked` : demander avant d'ouvrir un lien, avant
//! `LinkUp`, et après chaque événement traité ; fermer par `LinkDown` puis détruire le lien.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use mx_core::{Hlc, Millis, NodeId, OpId, Operation, Priority, PublicKey, UnixMillis};
use mx_crypto::{op_id, open, seal, Ed25519Signer};
use mx_crypto_link::{
    AeadPskLink, Entropy, EntropyError, Epoch, EpochError, EpochStore, HandshakeTiming, KeyId,
    LinkBudget, LinkEvent, LinkKey, LinkPeers, NoiseIdentity, NoiseLink, PacedTransport, Psk,
    ReleasedBytes,
};
use mx_custody::StaticPolicy;
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineConfig, Event, FrameBudget, HostTime, Ingestion,
    LinkId, Output,
};
use mx_ports::{AllowAll, Destination, Frame, LocalWrite, Signer, Transport, TransportError};
use mx_registry::Registry;
use mx_store_mem::MemStore;

pub(crate) const A: usize = 0;
pub(crate) const B: usize = 1;
pub(crate) const C: usize = 2;

/// Liaisons câblées.
const WIRES: [(usize, usize); 2] = [(A, B), (B, C)];
/// Temps simulé d'un tour.
const STEP: u64 = 100;
/// Appels de `poll_recv` par lien et par tour.
const READS_PER_TURN: usize = 32;
/// Charge utile d'un datagramme UDP qui passe sans fragmentation.
const INNER_BUDGET: usize = 1_232;
const EPOCH_MS: u64 = 1_800_000_000_000;
pub(crate) const HOUR_MS: u64 = 3_600_000;

#[derive(Default)]
struct Wire {
    queued: VecDeque<Vec<u8>>,
    released: usize,
    incoming: VecDeque<(NodeId, Vec<u8>)>,
}

/// Le bout d'un lien. Le détruire jette ce qui attendait d'être écoulé.
#[derive(Clone, Default)]
pub(crate) struct Air(Rc<RefCell<Wire>>);

impl Transport for Air {
    fn send(&mut self, _to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.0.borrow_mut().queued.push_back(frame.bytes);
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let (from, bytes) = self.0.borrow_mut().incoming.pop_front()?;
        Some((from, Frame { bytes }))
    }
}

impl PacedTransport for Air {
    fn released(&mut self, _now: Millis) -> ReleasedBytes {
        ReleasedBytes(std::mem::take(&mut self.0.borrow_mut().released))
    }
}

struct Draws(u64);

impl Entropy for Draws {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        for (slot, byte) in dest
            .iter_mut()
            .zip(self.0.to_le_bytes().into_iter().cycle())
        {
            *slot = byte;
        }
        self.0 += 1;
        Ok(())
    }
}

#[derive(Default)]
struct Epochs(u32);

impl EpochStore for Epochs {
    fn next_epoch(&mut self) -> Result<Epoch, EpochError> {
        self.0 += 1;
        Ok(Epoch(self.0))
    }
}

/// Chiffrement des liens d'un essai.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Noise,
    Psk,
}

enum Sealed {
    Noise(Box<NoiseLink<Air, Draws>>),
    Psk(Box<AeadPskLink<Air>>),
}

struct Port {
    link: Sealed,
    air: Air,
    /// `LinkUp` donné au moteur.
    up: bool,
}

impl Port {
    fn budget(&self) -> usize {
        match &self.link {
            Sealed::Noise(link) => link.budget().0,
            Sealed::Psk(link) => link.budget().0,
        }
    }

    fn send(&mut self, to: NodeId, frame: Frame) {
        let to = Destination::Peer(to);
        // Sans session de lien, l'envoi est refusé : le moteur le rattrapera.
        let _ = match &mut self.link {
            Sealed::Noise(link) => link.send(&to, frame),
            Sealed::Psk(link) => link.send(&to, frame),
        };
    }

    fn recv(&mut self) -> Option<(NodeId, Frame)> {
        match &mut self.link {
            Sealed::Noise(link) => link.poll_recv(),
            Sealed::Psk(link) => link.poll_recv(),
        }
    }

    fn event(&mut self) -> Option<LinkEvent> {
        match &mut self.link {
            Sealed::Noise(link) => link.poll_event(),
            Sealed::Psk(_) => None,
        }
    }

    fn more(&self) -> bool {
        match &self.link {
            Sealed::Noise(link) => link.more_to_read(),
            Sealed::Psk(_) => false,
        }
    }
}

/// L'hôte d'un nœud.
struct Host {
    engine: Engine<MemStore, Ed25519Signer, AllowAll>,
    /// Liens ouverts, sous le `LinkId` de l'indice du voisin.
    ports: BTreeMap<usize, Port>,
    /// Voisins dont le lien a été fermé pour révocation.
    closed: BTreeSet<usize>,
    /// Liens pour lesquels la demande après chaque événement est suspendue, jusqu'au retrait de
    /// leur `Opened`.
    unwatched: BTreeSet<usize>,
    ups: Vec<usize>,
    downs: Vec<usize>,
    events: Vec<(usize, LinkEvent)>,
    /// Trames mx reçues de chaque voisin et données au moteur.
    given: [usize; 3],
    /// Trames mx remises au lien de chaque voisin par le dernier événement traité.
    last_sends: [usize; 3],
    /// Ce que `last_sends` valait à la dernière fermeture de chaque voisin.
    closing_sends: [usize; 3],
    published: BTreeSet<Vec<u8>>,
    /// Opérations reçues et insérées.
    inserted: BTreeSet<OpId>,
}

/// Une trame écoulée sur le fil.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Crossing {
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) len: usize,
    /// Premier octet : le type en `noise`.
    pub(crate) kind: u8,
}

pub(crate) struct World {
    mode: Mode,
    seeds: [[u8; 32]; 3],
    hosts: [Host; 3],
    pub(crate) now: u64,
    /// Sens où le fil perd tout.
    pub(crate) cut: BTreeSet<(usize, usize)>,
    pub(crate) crossed: Vec<Crossing>,
    draws: u64,
    epochs: Epochs,
}

pub(crate) fn signer(seed: [u8; 32]) -> Ed25519Signer {
    Ed25519Signer::from_seed(seed)
}

pub(crate) fn key(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn node_of(seed: [u8; 32]) -> NodeId {
    NodeId(key(seed).0)
}

fn time(now: u64) -> HostTime {
    HostTime::new(UnixMillis(EPOCH_MS + now), Millis(now))
}

/// Instant HLC situé `ms` millisecondes après le début de l'essai, avant s'il est négatif.
pub(crate) fn at(ms: i64) -> Hlc {
    Hlc::from_raw(EPOCH_MS.saturating_add_signed(ms) << 16)
}

/// L'opération `_mx` signée par `seed`.
pub(crate) fn admin_op(seed: [u8; 32], write: LocalWrite, hlc: Hlc) -> Operation {
    Operation::new(
        write.entity,
        Vec::new(),
        hlc,
        key(seed),
        write.priority,
        write.payload,
    )
    .expect("state sans parent")
}

pub(crate) fn revocation(target: PublicKey, horizon: Hlc) -> LocalWrite {
    let (entity, payload) = mx_registry::revocation("t1", &target, horizon).expect("révocation");
    LocalWrite {
        entity,
        priority: Priority::Flash,
        payload,
    }
}

pub(crate) fn enrolment(target: PublicKey) -> LocalWrite {
    let (entity, payload) = mx_registry::enrolment("t1", &target).expect("enrôlement");
    LocalWrite {
        entity,
        priority: Priority::Flash,
        payload,
    }
}

/// Registre du théâtre `t1` ancré sur `anchor`, puis les opérations `ops`, chacune signée.
pub(crate) fn registry(anchor: &[[u8; 32]], ops: &[([u8; 32], LocalWrite)]) -> Registry {
    let mut registry =
        Registry::new("t1", anchor.iter().map(|&seed| key(seed))).expect("théâtre valide");
    for (seed, write) in ops {
        let op = admin_op(*seed, write.clone(), Hlc::from_raw(1_000));
        let op = open(seal(&op, &signer(*seed)).expect("auteur")).expect("signature");
        registry.admit(&op).expect("opération de registre");
    }
    registry
}

impl World {
    /// Les trois hôtes, liens ouverts selon la règle mais encore rien d'échangé.
    pub(crate) fn new(mode: Mode, seeds: [[u8; 32]; 3], registries: [Registry; 3]) -> Self {
        let mut registries = registries.into_iter();
        let hosts = seeds.map(|seed| Host {
            engine: Engine::with_access(
                MemStore::new(),
                signer(seed),
                registries.next().expect("un registre par nœud"),
                EngineConfig::default(),
                StaticPolicy::unsecured(),
                AllowAll,
            ),
            ports: BTreeMap::new(),
            closed: BTreeSet::new(),
            unwatched: BTreeSet::new(),
            ups: Vec::new(),
            downs: Vec::new(),
            events: Vec::new(),
            given: [0; 3],
            last_sends: [0; 3],
            closing_sends: [0; 3],
            published: BTreeSet::new(),
            inserted: BTreeSet::new(),
        });
        let mut world = Self {
            mode,
            seeds,
            hosts,
            now: 0,
            cut: BTreeSet::new(),
            crossed: Vec::new(),
            draws: 0,
            epochs: Epochs::default(),
        };
        for (left, right) in WIRES {
            world.open(left, right);
            world.open(right, left);
        }
        world
    }

    /// Ouvre le lien de `side` vers `peer`, sauf si la clé de `peer` y est révoquée.
    pub(crate) fn open(&mut self, side: usize, peer: usize) {
        if self.revoked(side, key(self.seeds[peer])) {
            self.hosts[side].closed.insert(peer);
            return;
        }
        self.listen(side, peer);
    }

    /// Ouvre le lien sans la demande d'avant l'ouverture ; les suivantes s'appliquent.
    fn listen(&mut self, side: usize, peer: usize) {
        let air = Air::default();
        let (seed, neighbor) = (self.seeds[side], node_of(self.seeds[peer]));
        let link = match self.mode {
            Mode::Noise => {
                let link_key = LinkKey::new([seed[0] ^ 0x40; 32]);
                let identity = NoiseIdentity::new(link_key, &signer(seed)).expect("identité");
                self.draws += 1;
                let link = NoiseLink::open(
                    air.clone(),
                    identity,
                    neighbor,
                    HandshakeTiming::default(),
                    Draws(self.draws << 32),
                    LinkBudget(INNER_BUDGET),
                )
                .expect("lien noise");
                Sealed::Noise(Box::new(link))
            }
            Mode::Psk => {
                let link = AeadPskLink::open(
                    air.clone(),
                    LinkPeers {
                        local: node_of(seed),
                        neighbor,
                    },
                    KeyId::try_from(1).expect("numéro"),
                    &Psk::new([0x17; 32]),
                    LinkBudget(INNER_BUDGET),
                    &mut self.epochs,
                )
                .expect("lien à clé partagée");
                Sealed::Psk(Box::new(link))
            }
        };
        let port = Port {
            link,
            air,
            up: false,
        };
        let host = &mut self.hosts[side];
        host.engine
            .set_link_frame_budget(link_of(peer), FrameBudget(port.budget()));
        host.closed.remove(&peer);
        host.ports.insert(peer, port);
        // Une clé partagée n'a pas de poignée de main : le lien sert dès son ouverture.
        if self.mode == Mode::Psk {
            self.set_up(side, peer, true);
        }
    }

    /// Comme [`World::listen`], sans la demande après chaque événement jusqu'au retrait de
    /// `Opened` : un hôte qui a manqué ce premier contrôle, pour éprouver le second seul.
    pub(crate) fn listen_unwatched(&mut self, side: usize, peer: usize) {
        self.hosts[side].unwatched.insert(peer);
        self.listen(side, peer);
    }

    /// Détruit le lien de `side` vers `peer` sans rien dire au voisin, et `LinkDown`.
    pub(crate) fn drop_link(&mut self, side: usize, peer: usize) {
        self.set_up(side, peer, false);
        self.hosts[side].ports.remove(&peer);
    }

    pub(crate) fn has_link(&self, side: usize, peer: usize) -> bool {
        self.hosts[side].ports.contains_key(&peer)
    }

    pub(crate) fn is_up(&self, side: usize, peer: usize) -> bool {
        let port = self.hosts[side].ports.get(&peer);
        port.is_some_and(|port| port.up)
    }

    pub(crate) fn revoked(&self, side: usize, key: PublicKey) -> bool {
        self.hosts[side].engine.is_revoked(&key)
    }

    pub(crate) fn ups(&self, side: usize, peer: usize) -> usize {
        self.hosts[side].ups.iter().filter(|&&p| p == peer).count()
    }

    pub(crate) fn downs(&self, side: usize, peer: usize) -> usize {
        self.hosts[side]
            .downs
            .iter()
            .filter(|&&p| p == peer)
            .count()
    }

    /// Événements de lien `noise` que `side` a retirés du lien vers `peer`.
    pub(crate) fn events(&self, side: usize, peer: usize) -> Vec<LinkEvent> {
        let events = self.hosts[side].events.iter();
        events
            .filter(|(p, _)| *p == peer)
            .map(|(_, e)| *e)
            .collect()
    }

    pub(crate) fn given(&self, side: usize, peer: usize) -> usize {
        self.hosts[side].given[peer]
    }

    /// Trames que l'événement qui a précédé la fermeture avait remises au lien vers `peer`.
    pub(crate) fn closing_sends(&self, side: usize, peer: usize) -> usize {
        self.hosts[side].closing_sends[peer]
    }

    /// Trames écoulées de `from` vers `to` depuis le repère `since`.
    pub(crate) fn crossed_since(&self, since: usize, from: usize, to: usize) -> Vec<Crossing> {
        let crossed = self.crossed.iter().skip(since);
        crossed
            .filter(|c| c.from == from && c.to == to)
            .copied()
            .collect()
    }

    fn handle(&mut self, side: usize, event: Event) {
        let Output {
            actions,
            ingestions,
        } = self.hosts[side].engine.handle(event).expect("moteur");
        self.hosts[side].last_sends = [0; 3];
        for ingestion in ingestions {
            if let Ingestion::Inserted(id) = ingestion {
                self.hosts[side].inserted.insert(id);
            }
        }
        for action in actions {
            match action {
                Action::Send { to, frame } => {
                    let peer = usize::from(u8::try_from(to.0).expect("indice"));
                    let host = &mut self.hosts[side];
                    if let Some(port) = host.ports.get_mut(&peer) {
                        port.send(node_of(self.seeds[peer]), frame);
                        host.last_sends[peer] += 1;
                    }
                }
                Action::Publish(update) => {
                    self.hosts[side].published.insert(update.value);
                }
                _ => {}
            }
        }
        self.check(side);
    }

    /// Ferme chaque lien, poignée de main en cours comprise, dont le voisin est révoqué.
    fn check(&mut self, side: usize) {
        let peers: Vec<usize> = self.hosts[side].ports.keys().copied().collect();
        for peer in peers {
            if self.hosts[side].ports.contains_key(&peer)
                && !self.hosts[side].unwatched.contains(&peer)
                && self.revoked(side, key(self.seeds[peer]))
            {
                self.close(side, peer);
            }
        }
    }

    fn close(&mut self, side: usize, peer: usize) {
        let host = &mut self.hosts[side];
        host.closing_sends[peer] = host.last_sends[peer];
        let port = host.ports.remove(&peer);
        self.hosts[side].closed.insert(peer);
        self.hosts[side].downs.push(peer);
        self.handle(
            side,
            Event::LinkDown {
                link: link_of(peer),
            },
        );
        drop(port);
    }

    fn set_up(&mut self, side: usize, peer: usize, up: bool) {
        let Some(port) = self.hosts[side].ports.get_mut(&peer) else {
            return;
        };
        let was = std::mem::replace(&mut port.up, up);
        let link = link_of(peer);
        let now = time(self.now);
        if up {
            self.hosts[side].ups.push(peer);
            self.handle(side, Event::LinkUp { link, now });
        } else if was {
            self.hosts[side].downs.push(peer);
            self.handle(side, Event::LinkDown { link });
        }
    }

    fn relay(&mut self, side: usize, peer: usize, event: LinkEvent) {
        self.hosts[side].events.push((peer, event));
        if matches!(event, LinkEvent::Opened(_)) {
            self.hosts[side].unwatched.remove(&peer);
        }
        let opening = matches!(event, LinkEvent::Opened(_) | LinkEvent::Replaced { .. });
        if opening && self.revoked(side, key(self.seeds[peer])) {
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
        for _ in 0..READS_PER_TURN {
            while let Some(event) = self.hosts[side].ports.get_mut(&peer).and_then(Port::event) {
                self.relay(side, peer, event);
            }
            let Some(port) = self.hosts[side].ports.get_mut(&peer) else {
                return;
            };
            if let Some((from, frame)) = port.recv() {
                self.hosts[side].given[peer] += 1;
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
            } else if let Some(event) = port.event() {
                self.relay(side, peer, event);
            } else if !port.more() {
                return;
            }
        }
    }

    /// Le tour d'un hôte : lire, sonder, `Tick`, rendre le crédit.
    fn turn_of(&mut self, side: usize) {
        let peers: Vec<usize> = self.hosts[side].ports.keys().copied().collect();
        for &peer in &peers {
            self.read(side, peer);
        }
        let now = self.now;
        for &peer in &peers {
            if let Some(port) = self.hosts[side].ports.get_mut(&peer) {
                if let Sealed::Noise(link) = &mut port.link {
                    link.poll(Millis(now)).expect("aléa");
                }
            }
        }
        self.handle(side, Event::Tick { now: time(now) });
        // Le lien fermé par ce `Tick` n'est plus là.
        for &peer in &peers {
            let Some(port) = self.hosts[side].ports.get_mut(&peer) else {
                continue;
            };
            let bytes = match &mut port.link {
                Sealed::Noise(link) => link.release(Millis(now)),
                Sealed::Psk(link) => link.release(Millis(now)),
            };
            if bytes.0 > 0 {
                self.handle(
                    side,
                    Event::LinkReady {
                        link: link_of(peer),
                        bytes: mx_engine::ReleasedBytes(bytes.0),
                        now: time(now),
                    },
                );
            }
        }
        // La règle « redemander de temps en temps ».
        let closed: Vec<usize> = self.hosts[side].closed.iter().copied().collect();
        for peer in closed {
            self.open(side, peer);
        }
    }

    pub(crate) fn turn(&mut self) {
        for side in [A, B, C] {
            self.turn_of(side);
        }
        for (left, right) in WIRES {
            for (from, to) in [(left, right), (right, left)] {
                self.carry(from, to);
            }
        }
        self.now += STEP;
    }

    /// Écoule tout ce que `from` a en attente vers `to`.
    fn carry(&mut self, from: usize, to: usize) {
        let Some(port) = self.hosts[from].ports.get(&to) else {
            return;
        };
        let sent: Vec<Vec<u8>> = {
            let mut wire = port.air.0.borrow_mut();
            let sent: Vec<Vec<u8>> = wire.queued.drain(..).collect();
            wire.released += sent.iter().map(Vec::len).sum::<usize>();
            sent
        };
        let id = node_of(self.seeds[from]);
        for bytes in sent {
            self.crossed.push(Crossing {
                from,
                to,
                len: bytes.len(),
                kind: bytes.first().copied().unwrap_or(0),
            });
            if self.cut.contains(&(from, to)) {
                continue;
            }
            if let Some(port) = self.hosts[to].ports.get(&from) {
                port.air.0.borrow_mut().incoming.push_back((id, bytes));
            }
        }
    }

    pub(crate) fn run(&mut self, millis: u64) {
        for _ in 0..millis / STEP {
            self.turn();
        }
    }

    /// Le seul `Tick` de `side`, puis la demande qui suit tout événement.
    pub(crate) fn tick(&mut self, side: usize) {
        let now = time(self.now);
        self.handle(side, Event::Tick { now });
    }

    pub(crate) fn write(&mut self, side: usize, write: LocalWrite) {
        let now = time(self.now);
        self.handle(side, Event::LocalWrite { write, now });
    }

    /// Écrit une observation chez `side` et rend sa valeur.
    pub(crate) fn put(&mut self, side: usize, name: &str) -> Vec<u8> {
        let value = name.as_bytes().to_vec();
        let write = LocalWrite {
            entity: format!("/t1/c42/obs/track/{name}").parse().expect("nom"),
            priority: Priority::Flash,
            payload: value.clone(),
        };
        self.write(side, write);
        value
    }

    pub(crate) fn published(&self, side: usize, value: &[u8]) -> bool {
        self.hosts[side].published.contains(value)
    }

    pub(crate) fn received(&self, side: usize, id: OpId) -> bool {
        self.hosts[side].inserted.contains(&id)
    }

    /// Une opération signée par `seed` arrive à `side` par un lien que ces hôtes n'ont pas : le
    /// poste d'un administrateur. Rend son identifiant.
    pub(crate) fn inject(
        &mut self,
        side: usize,
        seed: [u8; 32],
        write: LocalWrite,
        hlc: Hlc,
    ) -> OpId {
        let op = admin_op(seed, write, hlc);
        let envelope = seal(&op, &signer(seed)).expect("auteur");
        let id = op_id(&op);
        let frame = encode_envelope_frame(&envelope, 400).expect("tient");
        let now = time(self.now);
        self.handle(
            side,
            Event::FrameReceived {
                from: LinkId(9),
                peer: NodeId([0; 32]),
                frame,
                now,
            },
        );
        id
    }
}

fn link_of(peer: usize) -> LinkId {
    LinkId(peer.try_into().expect("indice"))
}
