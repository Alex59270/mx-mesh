//! Deux moteurs de classe 0 reliés par des liens `noise`, sur un fil simulé à temps simulé : ce
//! que coûte et ce que sauve le relais d'un remplacement de session de lien. Deux essais de
//! synchronisation : mêmes valeurs finales après deux remplacements de suite, et une valeur perdue
//! avec une trame de la session remplacée, rattrapée par le moteur.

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

#[path = "noise_engine/measures.rs"]
mod measures;
#[path = "noise_engine/renewal.rs"]
mod renewal;
#[path = "noise_engine/udp.rs"]
mod udp;

const LINK: LinkId = LinkId(0);
const SEEDS: [[u8; 32]; 2] = [[0x0a; 32], [0x0b; 32]];
/// Temps simulé d'un tour.
const STEP: u64 = 100;
/// Appels de `poll_recv` par tour.
const READS_PER_TURN: usize = 32;
/// Charge utile d'un datagramme UDP qui passe sans fragmentation.
const INNER_BUDGET: usize = 1_232;

/// Le fil d'un sens : ce qui attend d'être écoulé, puis ce qui est arrivé chez le voisin.
#[derive(Default)]
struct Wire {
    queued: VecDeque<Vec<u8>>,
    /// Octets déjà écoulés de la première trame en attente.
    started: usize,
    released: usize,
    incoming: VecDeque<(NodeId, Vec<u8>)>,
    /// Longueur et octet de type de chaque trame remise au fil.
    sent: Vec<(usize, u8)>,
}

impl Wire {
    fn backlog(&self) -> usize {
        self.queued.iter().map(Vec::len).sum::<usize>() - self.started
    }

    /// Le lien interne perd sa file ; `counted` : et il compte ce qu'il a perdu, comme le
    /// demande `PacedTransport::released`.
    fn lose_queue(&mut self, counted: bool) -> usize {
        let lost = self.backlog();
        self.queued.clear();
        self.started = 0;
        if counted {
            self.released += lost;
        }
        lost
    }
}

#[derive(Clone, Default)]
struct Air(Rc<RefCell<Wire>>);

impl Transport for Air {
    fn send(&mut self, _to: &Destination, frame: Frame) -> Result<(), TransportError> {
        let mut wire = self.0.borrow_mut();
        let kind = frame.bytes.first().copied().unwrap_or(0);
        wire.sent.push((frame.bytes.len(), kind));
        wire.queued.push_back(frame.bytes);
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let (from, bytes) = self.0.borrow_mut().incoming.pop_front()?;
        Some((from, Frame { bytes }))
    }

    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        let bytes = self.released(now);
        (bytes.0 > 0).then_some((NodeId([0; 32]), bytes))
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

fn identity(side: usize) -> AppResult<NoiseIdentity> {
    let signer = Ed25519Signer::from_seed(SEEDS[side]);
    let key = LinkKey::new([0x40 + SEEDS[side][0]; 32]);
    Ok(NoiseIdentity::new(key, &signer).ok_or("identité refusée")?)
}

fn link(side: usize, air: &Air, instance: u64, inner: usize) -> AppResult<NoiseLink<Air, Draws>> {
    Ok(NoiseLink::open(
        air.clone(),
        identity(side)?,
        id(1 - side),
        HandshakeTiming::default(),
        Draws((instance << 32) + ((side as u64) << 16)),
        LinkBudget(inner),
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

/// `T` : le lien interne. `air` ne sert qu'au fil simulé.
struct Node<T: PacedTransport = Air> {
    engine: Engine<MemStore, Ed25519Signer, AllowAll>,
    link: NoiseLink<T, Draws>,
    air: Air,
    neighbor: NodeId,
    /// Relayer un remplacement en `LinkDown` puis `LinkUp`.
    relays: bool,
    /// Rendre le crédit par `poll_released`, comme la façade, et non par `release`.
    announces: bool,
    /// Signaler au moteur le retour du lien à un renouvellement.
    restores: bool,
    up: bool,
    /// Les `LinkDown` donnés au moteur.
    downs: usize,
    now: u64,
    /// Chaque événement du lien, avec son instant.
    events: Vec<(u64, LinkEvent)>,
    /// Première publication de chaque valeur reçue.
    published: BTreeMap<Vec<u8>, u64>,
    /// Dernière valeur publiée de chaque entité.
    latest: BTreeMap<String, Vec<u8>>,
}

impl<T: PacedTransport> Node<T> {
    fn new(
        side: usize,
        link: NoiseLink<T, Draws>,
        air: Air,
        config: &EngineConfig,
        relays: bool,
    ) -> AppResult<Self> {
        let mut engine = Engine::with_access(
            MemStore::new(),
            Ed25519Signer::from_seed(SEEDS[side]),
            registry()?,
            *config,
            StaticPolicy::unsecured(),
            AllowAll,
        );
        engine.set_link_frame_budget(LINK, FrameBudget(link.budget().0));
        Ok(Self {
            engine,
            link,
            air,
            neighbor: id(1 - side),
            relays,
            announces: false,
            restores: true,
            up: false,
            downs: 0,
            now: 0,
            events: Vec::new(),
            published: BTreeMap::new(),
            latest: BTreeMap::new(),
        })
    }

    fn put(&mut self, name: &str, priority: Priority, value: Vec<u8>, now: u64) -> AppResult<()> {
        let write = LocalWrite {
            entity: format!("/t1/c42/obs/track/{name}").parse()?,
            priority,
            payload: value,
        };
        let now = host(now);
        self.handle(Event::LocalWrite { write, now })
    }

    fn handle(&mut self, event: Event) -> AppResult<()> {
        let Output { actions, .. } = self.engine.handle(event)?;
        for action in actions {
            match action {
                // Sans session de lien, l'envoi est refusé : le moteur le rattrapera.
                Action::Send { frame, .. } => {
                    let _ = self.link.send(&Destination::Peer(self.neighbor), frame);
                }
                Action::Publish(update) => {
                    let entity = update.entity.as_str().to_owned();
                    self.latest.insert(entity, update.value.clone());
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
            self.downs += 1;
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
            LinkEvent::Renewed { .. } if self.restores => self.handle(Event::LinkRestored {
                link: LINK,
                now: host(now),
            }),
            _ => Ok(()),
        }
    }

    fn relay_events(&mut self, now: u64) -> AppResult<()> {
        while let Some(event) = self.link.poll_event() {
            self.relay(event, now)?;
        }
        Ok(())
    }

    /// Lire, sonder, rendre le crédit.
    fn turn(&mut self, now: u64) -> AppResult<()> {
        self.now = now;
        for _ in 0..READS_PER_TURN {
            self.relay_events(now)?;
            if let Some((peer, frame)) = self.link.poll_recv() {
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
        self.relay_events(now)?;
        self.link.poll(Millis(now))?;
        self.handle(Event::Tick { now: host(now) })?;
        let bytes = if self.announces {
            let announced = self.link.poll_released(Millis(now));
            announced.map_or(ReleasedBytes(0), |(_, bytes)| bytes)
        } else {
            self.link.release(Millis(now))
        };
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
    /// Charge du lien interne.
    inner: usize,
}

impl Net {
    fn new(config: &EngineConfig, rate: Option<usize>, relays: bool) -> AppResult<Self> {
        Self::seeded(config, rate, relays, INNER_BUDGET, 0)
    }

    /// `seed` change les tirages des deux liens.
    fn seeded(
        config: &EngineConfig,
        rate: Option<usize>,
        relays: bool,
        inner: usize,
        seed: u64,
    ) -> AppResult<Self> {
        let node = |side: usize| -> AppResult<Node> {
            let air = Air::default();
            let link = link(side, &air, 1 + 2 * seed, inner)?;
            Node::new(side, link, air, config, relays)
        };
        Ok(Self {
            nodes: [node(0)?, node(1)?],
            now: 0,
            rate,
            inner,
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
        self.nodes[side].put(name, priority, value.clone(), self.now)?;
        Ok(value)
    }

    /// Tourne jusqu'au `count`-ième remplacement vu par le premier nœud.
    fn run_to_replacement(&mut self, count: usize) -> AppResult<()> {
        for _ in 0..1_000 {
            if self.count(0, replaced) >= count {
                break;
            }
            self.turn(&mut |_, _| false)?;
        }
        assert_eq!(self.count(0, replaced), count);
        Ok(())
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
        self.nodes[side].link = link(side, &self.nodes[side].air, instance, self.inner)?;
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
    queued_in(Net::new(config, Some(SLOW), relays)?)
}

/// [`queued_at_replacement`] sur un réseau déjà assemblé.
fn queued_in(mut net: Net) -> AppResult<(Net, Vec<Vec<u8>>, usize)> {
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
        assert!(config.reconcile);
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

/// Une limite : sans réconciliation ni garde, rien ne rattrape ce que `LinkDown` jette, comme à
/// une coupure de lien.
#[test]
fn without_reconciliation_a_relayed_replacement_loses_the_send_queue() -> AppResult<()> {
    for relays in [false, true] {
        let mut config = EngineConfig::class_0();
        config.reconcile = false;
        let (mut net, values, _) = queued_at_replacement(&config, relays)?;
        net.run(600_000)?;
        let missing = values.len() - net.arrived(&values);
        eprintln!(
            "sans réconciliation, relais {relays} : {missing}/{} perdues",
            values.len()
        );
        assert!(missing > values.len() / 2, "relais {relays} : {missing}");
    }
    Ok(())
}

/// Ce que l'hôte qui ne relaie pas un remplacement y perd : le moteur ne retrouve pas le crédit
/// des octets remis avant.
#[test]
fn a_host_that_does_not_relay_a_replacement_is_left_with_a_blocked_link() -> AppResult<()> {
    let (mut net, values, _) = queued_at_replacement(&EngineConfig::class_0(), false)?;
    net.run(1_800_000)?;
    let mut after = Vec::new();
    for n in 0..5 {
        after.push(net.write(0, &format!("apres{n}"), Priority::Flash, 400)?);
        net.run(2_000)?;
    }
    net.run(600_000)?;
    eprintln!(
        "sans relais : {}/{} avant, {}/{} après, {} o en attente",
        net.arrived(&values),
        values.len(),
        net.arrived(&after),
        after.len(),
        net.nodes[0].air.0.borrow().backlog()
    );
    // Plus rien ne part, sans erreur.
    assert!(net.arrived(&values) < values.len() / 2);
    assert_eq!(net.arrived(&after), 0);
    assert_eq!(net.nodes[0].air.0.borrow().backlog(), 0);
    Ok(())
}

/// Le réseau, les valeurs écrites avant la coupure et celles écrites après.
type Cut = (Net, Vec<Vec<u8>>, Vec<Vec<u8>>);

/// Juste après un remplacement, le lien interne du premier nœud perd sa file.
fn cut_after_a_replacement(counted: bool) -> AppResult<Cut> {
    let (mut net, values, _) = queued_at_replacement(&EngineConfig::class_0(), true)?;
    let lost = net.nodes[0].air.0.borrow_mut().lose_queue(counted);
    assert!(lost > INNER_BUDGET, "rien de perdu : {lost}");
    net.run(300_000)?;
    let mut after = Vec::new();
    for n in 0..20 {
        after.push(net.write(0, &format!("apres{n}"), Priority::Flash, 400)?);
        net.run(2_000)?;
    }
    net.run(300_000)?;
    eprintln!(
        "coupure comptée {counted} : perdu {lost} o ; {}/{} avant, {}/{} après, {} o en attente",
        net.arrived(&values),
        values.len(),
        net.arrived(&after),
        after.len(),
        net.nodes[0].air.0.borrow().backlog()
    );
    Ok((net, values, after))
}

#[test]
fn a_cut_after_a_replacement_loses_nothing_when_the_lost_bytes_are_counted() -> AppResult<()> {
    let (net, values, after) = cut_after_a_replacement(true)?;
    assert_eq!(net.arrived(&values), values.len());
    assert_eq!(net.arrived(&after), after.len());
    Ok(())
}

/// Une limite : un lien interne qui ne compte pas ce qu'il perd manque au contrat de
/// `PacedTransport::released`, et le lien se bloque sans erreur ni événement.
#[test]
fn a_cut_after_a_replacement_left_uncounted_blocks_the_link() -> AppResult<()> {
    let (net, _, after) = cut_after_a_replacement(false)?;
    assert_eq!(net.arrived(&after), 0);
    assert_eq!(net.count(0, closed), 0);
    Ok(())
}

/// Un lien saturé, et une trame illisible toutes les 5 s chez l'émetteur, qui rouvre quand la
/// règle du doute le permet.
///
/// Ce que le lien interne peut avoir en attente en trames mx : ce que le moteur avait en vol au
/// remplacement, au plus quatre trames du budget, puis autant après le `LinkUp`. Les premières ne
/// lui sont plus rendues : rien ne s'ajoute d'un remplacement à l'autre. Les messages de poignée
/// de main, hors crédit, s'y ajoutent : la borne vérifiée ici vaut pour ces réglages seulement.
#[test]
fn relayed_replacements_do_not_pile_up_bytes_in_a_saturated_link() -> AppResult<()> {
    let config = EngineConfig::class_0();
    // Deux fois le crédit du moteur, surcoûts compris.
    let bound = 2 * 4 * INNER_BUDGET;
    let mut peak = 0;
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
        peak = peak.max(backlog);
        assert!(
            backlog <= bound,
            "{backlog} o en attente à {} ms après {} remplacements",
            net.now,
            net.count(0, replaced)
        );
    }
    eprintln!("pic {peak} o, {} remplacements", net.count(0, replaced));
    assert!(net.count(0, replaced) >= 5, "trop peu de remplacements");
    Ok(())
}

#[test]
fn two_engines_hold_the_same_final_values_after_two_replacements_in_a_row() -> AppResult<()> {
    let mut net = Net::new(&EngineConfig::class_0(), None, true)?;
    net.run(35_000)?;
    let mut expected = BTreeMap::new();
    for (round, instance) in [2, 3].into_iter().enumerate() {
        net.restart_link(1, instance)?;
        // Écrites sans session chez le second nœud : seule la synchronisation les porte.
        for side in 0..2 {
            let own = format!("n{side}");
            for name in [own.as_str(), "shared"] {
                let value = format!("{name} de {side}, tour {round}").into_bytes();
                net.nodes[side].put(name, Priority::Routine, value.clone(), net.now)?;
                expected.insert(format!("/t1/c42/obs/track/{name}"), value);
            }
            // L'écriture de `shared` par le second nœud est la plus récente.
            net.run(STEP)?;
        }
        net.run_to_replacement(round + 1)?;
    }
    net.run(300_000)?;
    assert_eq!(net.count(0, replaced), 2);
    for (side, node) in net.nodes.iter().enumerate() {
        for (entity, value) in &expected {
            assert_eq!(
                node.latest.get(entity),
                Some(value),
                "nœud {side}, {entity}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_value_lost_in_a_frame_of_the_replaced_session_is_caught_up_by_the_engine() -> AppResult<()> {
    let mut net = Net::new(&EngineConfig::class_0(), None, true)?;
    net.run(35_000)?;
    let old = net.nodes[0].link.session().ok_or("pas de session")?;
    let value = net.write(0, "lost", Priority::Routine, 400)?;
    let mut dropped = 0;
    net.turn(&mut |from, bytes| {
        let lost = from == 0 && bytes[0] == 4 && bytes.len() > value.len();
        dropped += usize::from(lost);
        lost
    })?;
    assert_eq!(dropped, 1, "la trame de la valeur n'est pas partie");
    assert!(!net.nodes[1].published.contains_key(&value));
    net.restart_link(1, 2)?;
    net.run_to_replacement(1)?;
    assert_ne!(net.nodes[0].link.session(), Some(old));
    net.run(300_000)?;
    assert_eq!(net.arrived(&[value]), 1);
    Ok(())
}

/// Un hôte qui annonce le crédit par `poll_released` peut ne pas relayer un remplacement : ce qui
/// est annoncé ne doit rien oublier, sinon le lien reste bloqué.
#[test]
fn announced_bytes_leave_no_link_blocked_by_an_unrelayed_replacement() -> AppResult<()> {
    let mut net = Net::new(&EngineConfig::class_0(), Some(SLOW), false)?;
    for node in &mut net.nodes {
        node.announces = true;
    }
    let (mut net, values, _) = queued_in(net)?;
    net.run(1_800_000)?;
    let mut after = Vec::new();
    for n in 0..5 {
        after.push(net.write(0, &format!("apres{n}"), Priority::Flash, 400)?);
        net.run(2_000)?;
    }
    net.run(600_000)?;
    assert_eq!(net.arrived(&values), values.len());
    assert_eq!(net.arrived(&after), after.len());
    Ok(())
}

#[test]
fn a_frame_refused_without_a_session_is_announced() -> AppResult<()> {
    let air = Air::default();
    let mut link = link(0, &air, 1, INNER_BUDGET)?;
    let frame = Frame { bytes: vec![0; 12] };
    assert!(link.send(&Destination::Peer(id(1)), frame).is_err());
    assert_eq!(
        link.poll_released(Millis(0)),
        Some((id(1), ReleasedBytes(12)))
    );
    assert_eq!(link.poll_released(Millis(0)), None);
    Ok(())
}
