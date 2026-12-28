//! Liens à clés partagées entre deux moteurs, à travers des liaisons simulées à graine fixe.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use mx_core::{Hlc, Millis, NodeId, Operation, Priority, UnixMillis};
use mx_crypto::{open, seal, Ed25519Signer};
use mx_crypto_link::{
    AeadPskLink, Entropy, EntropyError, Epoch, EpochError, EpochStore, KeyId, LinkBudget,
    LinkPeers, LinkStats, Psk, XChaChaPskLink,
};
use mx_custody::StaticPolicy;
use mx_engine::{Action, Engine, EngineConfig, Event, FrameBudget, HostTime, LinkId, Output};
use mx_ports::{AllowAll, Destination, Frame, LocalWrite, Signer, Transport, TransportError};
use mx_registry::Registry;
use mx_store_mem::MemStore;
use mx_transport_sim::{LinkParams, Permille, SimLink, SplitMix64};

const LINK: LinkId = LinkId(0);
const SEEDS: [[u8; 32]; 2] = [[0x0a; 32], [0x0b; 32]];
const LOSS_SEEDS: [u64; 3] = [1, 2, 3];
/// Un pas de temps virtuel.
const STEP: u64 = 100;
/// Pas entre deux écritures de chaque nœud.
const WRITE_EVERY: u64 = 5;
/// Pas au plus pour que chacun publie une écriture de l'autre.
const STEPS: u64 = 3_000;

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

struct Once;

impl EpochStore for Once {
    fn next_epoch(&mut self) -> Result<Epoch, EpochError> {
        Ok(Epoch(1))
    }
}

/// Aléa d'essai : le préfixe répète le numéro de l'ouverture.
struct Opening(u8);

impl Entropy for Opening {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        dest.fill(self.0);
        Ok(())
    }
}

/// Ce que les scénarios demandent à un lien, dans l'un ou l'autre mode.
trait Psks: Transport + Sized {
    /// Ouvre avec la clé 1. `opening` distingue les préfixes ; l'époque AES-GCM reste 1.
    fn start(port: Port, peers: LinkPeers, opening: u8) -> Self;
    fn add(&mut self, number: u8);
    fn remove(&mut self, number: u8);
    fn counts(&self) -> LinkStats;
    fn frame_budget(&self) -> usize;
}

macro_rules! psks {
    ($link:ty, $open:expr) => {
        impl Psks for $link {
            fn start(port: Port, peers: LinkPeers, opening: u8) -> Self {
                let open: fn(Port, LinkPeers, u8) -> Self = $open;
                open(port, peers, opening)
            }

            fn add(&mut self, number: u8) {
                self.add_key(id(number), &Psk::new([number; 32]))
                    .expect("clé ajoutée");
            }

            fn remove(&mut self, number: u8) {
                self.remove_key(id(number)).expect("clé retirée");
            }

            fn counts(&self) -> LinkStats {
                self.stats()
            }

            fn frame_budget(&self) -> usize {
                self.budget().0
            }
        }
    };
}

psks!(AeadPskLink<Port>, |port, peers, _| {
    AeadPskLink::open(
        port,
        peers,
        id(1),
        &Psk::new([1; 32]),
        LinkBudget(1_232),
        &mut Once,
    )
    .expect("lien ouvert")
});

psks!(XChaChaPskLink<Port>, |port, peers, opening| {
    XChaChaPskLink::open(
        port,
        peers,
        id(1),
        &Psk::new([1; 32]),
        LinkBudget(1_232),
        &mut Opening(opening),
    )
    .expect("lien ouvert")
});

type AesGcm = AeadPskLink<Port>;
type XChaCha = XChaChaPskLink<Port>;

fn node_id(seed: [u8; 32]) -> NodeId {
    NodeId(Ed25519Signer::from_seed(seed).public_key().0)
}

fn registry() -> Registry {
    let admin = Ed25519Signer::from_seed([0xad; 32]);
    let mut registry = Registry::new("t1", [admin.public_key()]).expect("registre");
    for seed in SEEDS {
        let key = Ed25519Signer::from_seed(seed).public_key();
        let (entity, payload) = mx_registry::enrolment("t1", &key).expect("enrôlement");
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

fn id(number: u8) -> KeyId {
    KeyId::try_from(number).expect("numéro de clé")
}

struct Node<L> {
    engine: Engine<MemStore, Ed25519Signer, AllowAll>,
    link: L,
    buffers: Rc<RefCell<Buffers>>,
    neighbor: NodeId,
    /// Valeurs publiées, dans l'ordre.
    published: Vec<Vec<u8>>,
    /// Clé utilisée par chaque trame émise.
    used: Vec<u8>,
    /// Trames que la radio lui a livrées.
    delivered: Vec<Vec<u8>>,
    /// Longueurs des trames mx remises au lien, puis des trames émises.
    plain: Vec<usize>,
    sealed: Vec<usize>,
}

/// Le lien neuf du nœud `side`, et ses tampons.
fn link<L: Psks>(side: usize, opening: u8) -> (L, Rc<RefCell<Buffers>>) {
    let (local, neighbor) = (node_id(SEEDS[side]), node_id(SEEDS[1 - side]));
    let buffers = Rc::new(RefCell::new(Buffers::default()));
    let port = Port {
        buffers: Rc::clone(&buffers),
        neighbor,
    };
    let link = L::start(port, LinkPeers { local, neighbor }, opening);
    (link, buffers)
}

impl<L: Psks> Node<L> {
    fn open(side: usize) -> Self {
        let (link, buffers) = link::<L>(side, u8::from(side == 1));
        let mut config = EngineConfig::default();
        config.link_credit_frames = None;
        let mut engine = Engine::with_access(
            MemStore::new(),
            Ed25519Signer::from_seed(SEEDS[side]),
            registry(),
            config,
            StaticPolicy::unsecured(),
            AllowAll,
        );
        engine.set_link_frame_budget(LINK, FrameBudget(link.frame_budget()));
        let mut node = Self {
            engine,
            link,
            buffers,
            neighbor: node_id(SEEDS[1 - side]),
            published: Vec::new(),
            used: Vec::new(),
            delivered: Vec::new(),
            plain: Vec::new(),
            sealed: Vec::new(),
        };
        node.handle(Event::LinkUp {
            link: LINK,
            now: time(0),
        });
        node
    }

    fn add(&mut self, number: u8) {
        self.link.add(number);
    }

    fn remove(&mut self, number: u8) {
        self.link.remove(number);
    }

    fn handle(&mut self, event: Event) {
        let Output { actions, .. } = self.engine.handle(event).expect("événement traité");
        for action in actions {
            match action {
                Action::Send { frame, .. } => {
                    self.plain.push(frame.bytes.len());
                    self.link
                        .send(&Destination::Peer(self.neighbor), frame)
                        .expect("émise");
                }
                Action::Publish(update) => self.published.push(update.value),
                _ => {}
            }
        }
    }

    fn step(&mut self, now: u64, write: Option<Vec<u8>>) {
        while let Some((peer, frame)) = self.link.poll_recv() {
            self.handle(Event::FrameReceived {
                from: LINK,
                peer,
                frame,
                now: time(now),
            });
        }
        if let Some(payload) = write {
            let entity = format!("/t1/c42/obs/track/{}-{now}", payload[0])
                .parse()
                .expect("nom");
            let write = LocalWrite {
                entity,
                priority: Priority::Routine,
                payload,
            };
            self.handle(Event::LocalWrite {
                write,
                now: time(now),
            });
        }
        self.handle(Event::Tick { now: time(now) });
    }
}

fn time(now: u64) -> HostTime {
    HostTime::new(UnixMillis(1_800_000_000_000 + now), Millis(now))
}

/// La valeur que le nœud `side` écrit pendant la phase `phase`.
fn value(side: usize, phase: u8) -> Vec<u8> {
    vec![u8::from(side == 1), phase]
}

struct Pair<L> {
    nodes: [Node<L>; 2],
    /// La liaison qui part de chaque nœud.
    radio: [SimLink; 2],
    rng: SplitMix64,
    now: u64,
    /// Faux : tout ce qui est émis se perd.
    linked: bool,
    phase: u8,
}

fn radio(loss: u16) -> SimLink {
    SimLink::new(LinkParams {
        latency: Millis(20),
        loss: Permille::try_from(loss).expect("au plus 1000"),
    })
}

impl<L: Psks> Pair<L> {
    fn new(seed: u64, loss: u16) -> Self {
        Self {
            nodes: [Node::open(0), Node::open(1)],
            radio: [radio(loss), radio(loss)],
            rng: SplitMix64::new(seed),
            now: 0,
            linked: true,
            phase: 0,
        }
    }

    fn step(&mut self) {
        self.now += STEP;
        for side in 0..2 {
            let node = &mut self.nodes[side];
            for frame in self.radio[1 - side].deliver_due(Millis(self.now)) {
                node.delivered.push(frame.bytes.clone());
                node.buffers.borrow_mut().incoming.push_back(frame.bytes);
            }
            let write = (self.now / STEP)
                .is_multiple_of(WRITE_EVERY)
                .then(|| value(side, self.phase));
            node.step(self.now, write);
            let outgoing = std::mem::take(&mut node.buffers.borrow_mut().outgoing);
            for bytes in outgoing {
                node.used.push(bytes[0] >> 4);
                node.sealed.push(bytes.len());
                if self.linked {
                    self.radio[side].send(Millis(self.now), Frame { bytes }, &mut self.rng);
                }
            }
        }
    }

    fn run(&mut self, steps: u64) {
        for _ in 0..steps {
            self.step();
        }
    }

    /// Vrai si chacun publie, en [`STEPS`] pas au plus, une écriture que l'autre fait à partir de
    /// maintenant.
    fn converges(&mut self) -> bool {
        self.phase += 1;
        for _ in 0..STEPS {
            self.step();
            if (0..2).all(|side| self.heard(side, self.phase)) {
                return true;
            }
        }
        false
    }

    fn heard(&self, side: usize, phase: u8) -> bool {
        self.nodes[side].published.contains(&value(1 - side, phase))
    }
}

fn missing_two_rotations_then_moving_to_the_latest_key<L: Psks>() {
    for seed in LOSS_SEEDS {
        let mut pair = Pair::<L>::new(seed, 50);
        assert!(pair.converges(), "graine {seed} : avant la coupure");
        pair.linked = false;
        pair.nodes[1].add(2);
        pair.nodes[1].add(3);
        pair.run(200);
        pair.linked = true;
        assert!(pair.converges(), "graine {seed} : au retour");
        pair.nodes[0].add(2);
        pair.nodes[0].add(3);
        assert!(pair.converges(), "graine {seed} : après les deux ajouts");
        // Le temps que la dernière annonce arrive, puis on ne regarde que la suite.
        pair.run(50);
        for node in &mut pair.nodes {
            node.used.clear();
        }
        pair.run(50);
        for (side, node) in pair.nodes.iter().enumerate() {
            assert!(!node.used.is_empty(), "graine {seed}, nœud {side}");
            assert!(
                node.used.iter().all(|&used| used == 3),
                "graine {seed}, nœud {side} : {:?}",
                node.used
            );
        }
    }
}

fn missing_three_rotations_and_a_removed_key_reads_nothing<L: Psks>() {
    for seed in LOSS_SEEDS {
        let mut pair = Pair::<L>::new(seed, 50);
        assert!(pair.converges(), "graine {seed} : avant la coupure");
        pair.linked = false;
        // Ce qui est en route arrive avant la rotation.
        pair.run(5);
        pair.nodes[1].add(2);
        pair.nodes[1].add(3);
        pair.nodes[1].remove(1);
        pair.nodes[1].add(4);
        pair.linked = true;
        let before: [(usize, LinkStats); 2] = [0, 1].map(|side| {
            let node = &pair.nodes[side];
            (node.delivered.len(), node.link.counts())
        });
        assert!(!pair.converges(), "graine {seed}");
        for (side, (received, stats)) in before.into_iter().enumerate() {
            let node = &pair.nodes[side];
            let delivered = node.delivered.len() - received;
            assert!(delivered > 0, "graine {seed}, nœud {side}");
            // Toutes les trames livrées sont refusées pour leur clé, et pour rien d'autre.
            let mut expected = stats;
            expected.unknown_key += u64::try_from(delivered).expect("peu de trames");
            assert_eq!(node.link.counts(), expected, "graine {seed}, nœud {side}");
            assert!(!pair.heard(side, pair.phase), "graine {seed}, nœud {side}");
        }
    }
}

/// A : K1, K2 ; B : K2, K3 ; chacun a suivi une annonce de K1. K2 est commune.
#[test]
fn two_nodes_sharing_only_a_key_neither_uses_find_it_despite_losses() {
    for seed in LOSS_SEEDS {
        let mut pair = Pair::<AesGcm>::new(seed, 300);
        assert!(pair.converges(), "graine {seed} : avant la coupure");
        pair.linked = false;
        pair.run(5);
        pair.nodes[0].add(2);
        pair.nodes[1].add(2);
        pair.nodes[1].add(3);
        pair.nodes[1].remove(1);
        pair.linked = true;
        assert!(pair.converges(), "graine {seed}");
        for (side, node) in pair.nodes.iter().enumerate() {
            assert!(node.link.counts().unknown_key > 0, "graine {seed}, {side}");
            assert!(node.used.contains(&2), "graine {seed}, nœud {side}");
        }
    }
}

#[test]
fn a_node_that_missed_two_rotations_resynchronises_then_moves_to_the_latest_key() {
    missing_two_rotations_then_moving_to_the_latest_key::<AesGcm>();
}

#[test]
fn in_xchacha20_a_node_that_missed_two_rotations_moves_to_the_latest_key() {
    missing_two_rotations_then_moving_to_the_latest_key::<XChaCha>();
}

#[test]
fn a_node_that_missed_three_rotations_reads_nothing_once_the_key_is_removed() {
    missing_three_rotations_and_a_removed_key_reads_nothing::<AesGcm>();
}

#[test]
fn in_xchacha20_a_node_that_missed_three_rotations_reads_nothing_once_the_key_is_removed() {
    missing_three_rotations_and_a_removed_key_reads_nothing::<XChaCha>();
}

#[test]
fn in_xchacha20_two_engines_synchronise_with_41_bytes_added_to_each_frame() {
    for seed in LOSS_SEEDS {
        let mut pair = Pair::<XChaCha>::new(seed, 50);
        assert!(pair.converges(), "graine {seed}");
        for (side, node) in pair.nodes.iter().enumerate() {
            assert_eq!(node.link.frame_budget(), 1_191);
            let expected: Vec<usize> = node.plain.iter().map(|len| len + 41).collect();
            assert!(!expected.is_empty(), "graine {seed}, nœud {side}");
            assert_eq!(node.sealed, expected, "graine {seed}, nœud {side}");
        }
    }
}

#[test]
fn in_xchacha20_a_restarted_node_is_accepted_at_once_by_a_neighbor_left_running() {
    for seed in LOSS_SEEDS {
        // Sans perte : la première trame après le redémarrage est la première livrée.
        let mut pair = Pair::<XChaCha>::new(seed, 0);
        assert!(pair.converges(), "graine {seed} : avant le redémarrage");
        pair.run(5);
        let (link, buffers) = link::<XChaCha>(1, 2);
        pair.nodes[1].link = link;
        pair.nodes[1].buffers = buffers;
        let before = pair.nodes[0].link.counts();
        let delivered = pair.nodes[0].delivered.len();
        assert!(pair.converges(), "graine {seed} : après le redémarrage");
        assert!(pair.nodes[0].delivered.len() > delivered, "graine {seed}");
        assert_eq!(pair.nodes[0].link.counts(), before, "graine {seed}");
    }
}

#[test]
fn in_xchacha20_every_frame_replayed_in_the_same_run_is_refused() {
    for seed in LOSS_SEEDS {
        let mut pair = Pair::<XChaCha>::new(seed, 50);
        assert!(pair.converges(), "graine {seed}");
        pair.run(5);
        for node in &mut pair.nodes {
            let mut expected = node.link.counts();
            let replayed = node.delivered.clone();
            assert!(!replayed.is_empty(), "graine {seed}");
            expected.replayed += u64::try_from(replayed.len()).expect("peu de trames");
            node.buffers.borrow_mut().incoming.extend(replayed);
            // Au plus 64 trames écartées par appel.
            for _ in 0..=expected.replayed / 64 {
                assert!(node.link.poll_recv().is_none(), "graine {seed}");
            }
            assert_eq!(node.link.counts(), expected, "graine {seed}");
        }
    }
}
