//! Deux moteurs de classe 0 reliés par des liens `noise`, sur un fil simulé à temps simulé : ce
//! que coûte et ce que sauve le relais d'un remplacement de session de lien.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::error::Error;
use std::rc::Rc;

use mx_core::{Hlc, Millis, NodeId, Operation, Priority, UnixMillis};
use mx_crypto::{open, seal, Ed25519Signer};
use mx_crypto_link::{
    Entropy, EntropyError, HandshakeTiming, LinkBudget, LinkEvent, LinkKey, NoiseIdentity,
    NoiseLink, PacedTransport, ReleasedBytes,
};
use mx_custody::StaticPolicy;
use mx_engine::{Action, Engine, EngineConfig, Event, FrameBudget, HostTime, LinkId, Output};
use mx_ports::{AllowAll, Destination, Frame, LocalWrite, Signer, Transport, TransportError};
use mx_registry::Registry;
use mx_store_mem::MemStore;

type AppResult<T> = Result<T, Box<dyn Error>>;

const LINK: LinkId = LinkId(0);
const SEEDS: [[u8; 32]; 2] = [[0x0a; 32], [0x0b; 32]];
/// Temps simulé d'un tour.
const STEP: u64 = 100;
/// Charge UDP de D-198.
const INNER_BUDGET: usize = 1_232;

/// Le fil d'un sens : ce qui attend d'être écoulé, puis ce qui est arrivé chez le voisin.
#[derive(Default)]
struct Wire {
    queued: VecDeque<Vec<u8>>,
    /// Octets déjà écoulés de la première trame en attente.
    started: usize,
    released: usize,
    incoming: VecDeque<(NodeId, Vec<u8>)>,
}

impl Wire {
    fn backlog(&self) -> usize {
        self.queued.iter().map(Vec::len).sum::<usize>() - self.started
    }
}

#[derive(Clone, Default)]
struct Air(Rc<RefCell<Wire>>);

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

fn id(side: usize) -> NodeId {
    NodeId(Ed25519Signer::from_seed(SEEDS[side]).public_key().0)
}

/// L'indice du nœud au plus petit `NodeId`.
fn smaller() -> usize {
    usize::from(id(1).0 < id(0).0)
}

fn link(side: usize, air: &Air, instance: u64) -> AppResult<NoiseLink<Air, Draws>> {
    let signer = Ed25519Signer::from_seed(SEEDS[side]);
    let identity = NoiseIdentity::new(LinkKey::new([0x40 + SEEDS[side][0]; 32]), &signer)
        .ok_or("identité refusée")?;
    Ok(NoiseLink::open(
        air.clone(),
        identity,
        id(1 - side),
        HandshakeTiming::default(),
        Draws((instance << 32) + ((side as u64) << 16)),
        LinkBudget(INNER_BUDGET),
    )?)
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

struct Node {
    engine: Engine<MemStore, Ed25519Signer, AllowAll>,
    link: NoiseLink<Air, Draws>,
    air: Air,
    neighbor: NodeId,
    /// Relayer un remplacement en `LinkDown` puis `LinkUp`.
    relays: bool,
    up: bool,
    now: u64,
    /// Chaque événement du lien, avec son instant.
    events: Vec<(u64, LinkEvent)>,
    /// Première publication de chaque valeur reçue.
    published: BTreeMap<Vec<u8>, u64>,
}

impl Node {
    fn handle(&mut self, event: Event) -> AppResult<()> {
        let Output { actions, .. } = self.engine.handle(event)?;
        for action in actions {
            match action {
                // Sans session de lien, l'envoi est refusé : le moteur le rattrapera.
                Action::Send { frame, .. } => {
                    let _ = self.link.send(&Destination::Peer(self.neighbor), frame);
                }
                Action::Publish(update) => {
                    self.published.entry(update.value).or_insert(self.now);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn set_up(&mut self, up: bool, now: u64) -> AppResult<()> {
        if up {
            self.handle(Event::LinkUp {
                link: LINK,
                now: host(now),
            })?;
        } else if self.up {
            self.handle(Event::LinkDown { link: LINK })?;
        }
        self.up = up;
        Ok(())
    }

    fn relay(&mut self, event: LinkEvent, now: u64) -> AppResult<()> {
        self.events.push((now, event));
        match event {
            LinkEvent::Opened(_) => self.set_up(true, now),
            LinkEvent::Replaced { .. } if self.relays => {
                self.set_up(false, now)?;
                self.set_up(true, now)
            }
            LinkEvent::Closed(_) => self.set_up(false, now),
            _ => Ok(()),
        }
    }

    /// Lire, sonder, rendre le crédit.
    fn turn(&mut self, now: u64) -> AppResult<()> {
        self.now = now;
        for _ in 0..10_000 {
            if let Some(event) = self.link.poll_event() {
                self.relay(event, now)?;
            } else if let Some((peer, frame)) = self.link.poll_recv() {
                self.handle(Event::FrameReceived {
                    from: LINK,
                    peer,
                    frame,
                    now: host(now),
                })?;
            } else if let Some(event) = self.link.poll_event() {
                self.relay(event, now)?;
            } else if !self.link.more_to_read() {
                break;
            }
        }
        self.link.poll(Millis(now))?;
        self.handle(Event::Tick { now: host(now) })?;
        let bytes = self.link.release(Millis(now));
        if bytes.0 > 0 {
            self.handle(Event::LinkReady {
                link: LINK,
                bytes: mx_engine::ReleasedBytes(bytes.0),
                now: host(now),
            })?;
        }
        Ok(())
    }
}

fn host(now: u64) -> HostTime {
    HostTime::new(UnixMillis(1_800_000_000_000 + now), Millis(now))
}

struct Net {
    nodes: [Node; 2],
    now: u64,
    /// Octets écoulés par tour et par sens ; `None` : sans limite.
    rate: Option<usize>,
}

impl Net {
    fn new(config: &EngineConfig, rate: Option<usize>, relays: bool) -> AppResult<Self> {
        let node = |side: usize| -> AppResult<Node> {
            let air = Air::default();
            let link = link(side, &air, 1)?;
            let mut engine = Engine::with_access(
                MemStore::new(),
                Ed25519Signer::from_seed(SEEDS[side]),
                registry()?,
                *config,
                StaticPolicy::unsecured(),
                AllowAll,
            );
            engine.set_link_frame_budget(LINK, FrameBudget(link.budget().0));
            Ok(Node {
                engine,
                link,
                air,
                neighbor: id(1 - side),
                relays,
                up: false,
                now: 0,
                events: Vec::new(),
                published: BTreeMap::new(),
            })
        };
        Ok(Self {
            nodes: [node(0)?, node(1)?],
            now: 0,
            rate,
        })
    }

    /// Un tour ; `lost` désigne, par l'émetteur, ce que le fil perd une fois écoulé.
    fn turn(&mut self, lost: &mut impl FnMut(usize, &[u8]) -> bool) -> AppResult<()> {
        for node in &mut self.nodes {
            node.turn(self.now)?;
        }
        for from in 0..2 {
            let mut left = self.rate.unwrap_or(usize::MAX);
            let mut arrived = Vec::new();
            {
                let mut wire = self.nodes[from].air.0.borrow_mut();
                while let Some(len) = wire.queued.front().map(Vec::len) {
                    let step = left.min(len - wire.started);
                    wire.started += step;
                    wire.released += step;
                    left -= step;
                    if wire.started < len {
                        break;
                    }
                    wire.started = 0;
                    arrived.extend(wire.queued.pop_front());
                }
            }
            for bytes in arrived {
                if !lost(from, &bytes) {
                    let peer = id(from);
                    let to = &self.nodes[1 - from].air;
                    to.0.borrow_mut().incoming.push_back((peer, bytes));
                }
            }
        }
        self.now += STEP;
        Ok(())
    }

    fn run(&mut self, millis: u64) -> AppResult<()> {
        for _ in 0..millis / STEP {
            self.turn(&mut |_, _| false)?;
        }
        Ok(())
    }

    fn write(
        &mut self,
        side: usize,
        name: &str,
        priority: Priority,
        len: usize,
    ) -> AppResult<Vec<u8>> {
        let mut value = name.as_bytes().to_vec();
        value.resize(len, b'.');
        let write = LocalWrite {
            entity: format!("/t1/c42/obs/track/{name}").parse()?,
            priority,
            payload: value.clone(),
        };
        let now = host(self.now);
        self.nodes[side].handle(Event::LocalWrite { write, now })?;
        Ok(value)
    }

    fn inject(&mut self, to: usize) {
        let mut frame = vec![0x5a; 40];
        frame[0] = 4;
        let peer = id(1 - to);
        self.nodes[to]
            .air
            .0
            .borrow_mut()
            .incoming
            .push_back((peer, frame));
    }

    /// Le voisin repart avec un lien neuf, son moteur gardant son état.
    fn restart_link(&mut self, side: usize, instance: u64) -> AppResult<()> {
        self.nodes[side].air = Air::default();
        self.nodes[side].link = link(side, &self.nodes[side].air, instance)?;
        self.nodes[side].set_up(false, self.now)
    }

    /// Combien de `values` le second nœud a publiées.
    fn arrived(&self, values: &[Vec<u8>]) -> usize {
        let published = &self.nodes[1].published;
        values
            .iter()
            .filter(|value| published.contains_key(*value))
            .count()
    }

    fn count(&self, side: usize, pick: fn(&LinkEvent) -> bool) -> usize {
        let events = self.nodes[side].events.iter();
        events.filter(|(_, event)| pick(event)).count()
    }
}

fn replaced(event: &LinkEvent) -> bool {
    matches!(event, LinkEvent::Replaced { .. })
}

fn closed(event: &LinkEvent) -> bool {
    matches!(event, LinkEvent::Closed(_))
}

/// Deux moteurs au repos : leurs trames périodiques se perdent, puis chacun reçoit une trame
/// illisible et les troisièmes messages du plus petit se perdent. Le plus petit remplace alors sa
/// session sans que rien ne l'ait encore prouvée. Rend le réseau 100 s après.
fn replaced_at_rest(relays: bool) -> AppResult<Net> {
    let mut net = Net::new(&EngineConfig::class_0(), None, relays)?;
    net.run(20_000)?;
    assert!(net.nodes.iter().all(|node| node.up), "liens pas ouverts");
    // Jusqu'à la trame périodique de chacun, perdue.
    let mut dropped = [false; 2];
    while dropped != [true; 2] {
        assert!(net.now < 200_000, "pas de trame périodique");
        let late = net.now > 60_000;
        net.turn(&mut |from, bytes| {
            dropped[from] |= late && bytes[0] == 4;
            true
        })?;
    }
    for side in 0..2 {
        net.inject(side);
    }
    let small = smaller();
    for _ in 0..1_000 {
        net.turn(&mut |from, bytes| from == small && bytes[0] == 3)?;
    }
    assert!(net.count(small, replaced) > 0, "pas de remplacement");
    Ok(net)
}

#[test]
fn a_replacement_at_rest_is_proven_in_time_once_relayed() -> AppResult<()> {
    let net = replaced_at_rest(true)?;
    let small = smaller();
    assert_eq!(net.count(small, closed), 0, "{:?}", net.nodes[small].events);
    assert_eq!(net.nodes[0].link.session(), net.nodes[1].link.session());
    Ok(())
}

/// Ce que le relais évite.
#[test]
fn a_replacement_at_rest_left_unrelayed_closes_a_good_session() -> AppResult<()> {
    let net = replaced_at_rest(false)?;
    let small = smaller();
    assert_eq!(net.count(small, closed), 1, "{:?}", net.nodes[small].events);
    Ok(())
}

/// Débit d'environ 10 kbit/s.
const SLOW: usize = 120;

/// 30 écritures de routine remplissent la file, le voisin repart avec un lien neuf, puis une
/// écriture `Flash` et une de routine s'ajoutent. Rend le réseau, ces valeurs, et ce que le voisin
/// en avait au remplacement.
fn queued_at_replacement(
    config: &EngineConfig,
    relays: bool,
) -> AppResult<(Net, Vec<Vec<u8>>, usize)> {
    let mut net = Net::new(config, Some(SLOW), relays)?;
    net.run(35_000)?;
    let mut values = Vec::new();
    for n in 0..30 {
        values.push(net.write(0, &format!("r{n}"), Priority::Routine, 400)?);
    }
    net.run(1_000)?;
    net.restart_link(1, 2)?;
    values.push(net.write(0, "flash", Priority::Flash, 400)?);
    values.push(net.write(0, "last", Priority::Routine, 400)?);
    for _ in 0..1_000 {
        if net.count(0, replaced) > 0 {
            break;
        }
        net.turn(&mut |_, _| false)?;
    }
    assert_eq!(net.count(0, replaced), 1);
    let arrived = net.arrived(&values);
    assert!(
        !net.nodes[1].published.contains_key(&values[30]),
        "Flash déjà arrivée"
    );
    Ok((net, values, arrived))
}

#[test]
fn the_queued_operations_of_a_relayed_replacement_still_arrive() -> AppResult<()> {
    for config in [EngineConfig::class_0(), EngineConfig::default()] {
        let (mut net, values, before) = queued_at_replacement(&config, true)?;
        let at = net.now;
        for _ in 0..6_000 {
            if net.arrived(&values) == values.len() {
                break;
            }
            net.turn(&mut |_, _| false)?;
        }
        assert_eq!(net.arrived(&values), values.len());
        let delay = |value: &Vec<u8>| net.nodes[1].published[value].saturating_sub(at);
        eprintln!(
            "arrivées avant le remplacement : {before} ; après, Flash {} ms, routine {} ms",
            delay(&values[30]),
            delay(&values[31])
        );
    }
    Ok(())
}

/// Sans réconciliation ni garde, rien ne rattrape ce que `LinkDown` jette.
#[test]
#[ignore = "ARRÊT : le relais d'un remplacement perd la file d'envoi avec reconcile = false"]
fn a_relayed_replacement_loses_no_more_than_an_unrelayed_one_without_reconciliation(
) -> AppResult<()> {
    let mut missing = Vec::new();
    for relays in [false, true] {
        let mut config = EngineConfig::class_0();
        config.reconcile = false;
        let (mut net, values, _) = queued_at_replacement(&config, relays)?;
        net.run(600_000)?;
        missing.push(values.len() - net.arrived(&values));
    }
    assert!(
        missing[1] <= missing[0],
        "perdues sans puis avec relais : {missing:?}"
    );
    Ok(())
}

/// Un lien saturé, et une trame illisible toutes les 5 s chez l'émetteur, qui rouvre quand la
/// règle du doute le permet.
#[test]
#[ignore = "ARRÊT : chaque remplacement relayé ajoute jusqu'à une fenêtre de crédit au lien saturé"]
fn relayed_replacements_do_not_pile_up_bytes_in_a_saturated_link() -> AppResult<()> {
    let config = EngineConfig::class_0();
    // Quatre trames du budget, plus une de marge.
    let window = 5 * INNER_BUDGET;
    let mut net = Net::new(&config, Some(SLOW), true)?;
    net.run(35_000)?;
    for turn in 0..36_000u64 {
        if turn % 2 == 0 {
            net.write(0, &format!("s{turn}"), Priority::Routine, 400)?;
        }
        if turn % 50 == 7 {
            net.inject(0);
        }
        net.turn(&mut |_, _| false)?;
        let backlog = net.nodes[0].air.0.borrow().backlog();
        assert!(
            backlog <= 2 * window,
            "{backlog} o en attente à {} ms après {} remplacements",
            net.now,
            net.count(0, replaced)
        );
    }
    Ok(())
}
