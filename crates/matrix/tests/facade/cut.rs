//! Coupures d'un nœud au journal sur disque, par la façade : il est détruit sans `shutdown`,
//! entre deux tours ou au milieu des envois d'un tour, puis son journal est rouvert. Tout `state`
//! ou `_mx` qu'un voisin a reçu de lui s'y trouve, et les `obs` publiées depuis plus de 30 s aussi.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use matrix::mx_core::{splitmix64, DataClass, EntityName, Hlc, NodeId, Priority};
use matrix::mx_crypto::Ed25519Signer;
use matrix::mx_registry;
use matrix::ports::{Destination, Frame, LocalWrite, Signer, Store, Transport, TransportError};
use matrix::{Node, NodeBuilder, NodeConfig};
use mx_store_mem::MemStore;
use mx_store_redb::RedbStore;

use crate::common::*;
use crate::node::TestNode;
use crate::pas::{set, Failing, Faults};

const NODE: u8 = 1;
const WITNESS: u8 = 2;
const ADMIN: u8 = 0xad;
const ROUNDS: u64 = 60;
/// Nombre de tours au-delà duquel une attente est tenue pour sans fin : 50 s en demandent quelques
/// dizaines.
const WAIT_TURNS: u32 = 200;

/// Tirages reproductibles.
struct Draw(u64);

impl Draw {
    fn below(&mut self, bound: u64) -> u64 {
        let drawn = splitmix64(self.0);
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        drawn % bound
    }
}

/// Dossier propre à un test, supprimé à la fin.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static DIRS: AtomicUsize = AtomicUsize::new(0);
        let number = DIRS.fetch_add(1, Ordering::Relaxed);
        let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("cut-{}-{number}", std::process::id()));
        std::fs::create_dir_all(&path).expect("dossier");
        Self(path)
    }

    /// Configuration du nœud de graine `seed`, ses fichiers écrits dans ce dossier.
    fn config(&self, seed: u8) -> NodeConfig {
        let identity = self.0.join(format!("{seed}.key"));
        std::fs::write(&identity, [seed; 32]).expect("identité");
        let toml = format!("[node]\nidentity = {identity:?}\n");
        NodeConfig::from_toml(&toml).expect("configuration")
    }

    fn journal(&self) -> RedbStore {
        RedbStore::open(self.0.join("journal.redb"), "t1", key(NODE)).expect("journal")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Charge de la coupure, pour la distinguer d'une vraie panique.
struct Cut;

/// Transport du nœud coupé : une file par voisin, et la coupure après un nombre d'envois.
struct HubWire {
    witness: Wire,
    admin: Wire,
    /// Envois sans coupure qui restent : la coupure suit la remise de l'envoi d'après.
    sends_left: Rc<Cell<Option<u64>>>,
}

impl Transport for HubWire {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        if *to == Destination::Peer(neighbor(WITNESS)) {
            self.witness.send(to, frame)?;
        } else {
            self.admin.send(to, frame)?;
        }
        match self.sends_left.get() {
            Some(0) => resume_unwind(Box::new(Cut)),
            Some(left) => self.sends_left.set(Some(left - 1)),
            None => {}
        }
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        // Les deux voisins émettent dans la même file.
        self.witness.poll_recv()
    }
}

type Hub = Node<Host, HubWire, RedbStore>;

struct Peer<S: Store> {
    node: Node<Host, Wire, S>,
    host: Host,
    inbox: Queue,
}

struct World {
    seed: u64,
    round: u64,
    draw: Draw,
    scratch: Scratch,
    /// Celle de toutes les vies du nœud coupé.
    config: NodeConfig,
    now: u64,
    hub_inbox: Queue,
    witness: Peer<Failing>,
    /// Journal du témoin.
    received: Rc<RefCell<MemStore>>,
    admin: Peer<MemStore>,
    /// Instant du premier tour où le nœud a publié chaque `obs` que son journal doit encore.
    observations: BTreeMap<String, u64>,
    written: u64,
    /// Ce que les essais ont réellement éprouvé.
    mid_turn_cuts: u32,
    states_checked: BTreeSet<EntityName>,
    old_observations: u64,
}

fn peer_wire(seed: u8, hub_inbox: &Queue) -> Wire {
    Wire {
        outbox: Rc::clone(hub_inbox),
        ..Wire::alone(seed)
    }
}

impl World {
    fn new(seed: u64) -> Self {
        let scratch = Scratch::new();
        let hub_inbox = Queue::default();
        let received = Rc::new(RefCell::new(MemStore::new()));
        let witness = {
            let (host, wire) = (Host::default(), peer_wire(WITNESS, &hub_inbox));
            let store = Failing {
                watch: None,
                inner: Rc::clone(&received),
                faults: Faults::default(),
            };
            let node = NodeBuilder::new(scratch.config(WITNESS))
                .adapter(host.clone())
                .transport(wire.clone())
                .registry(registry(&[NODE, WITNESS]))
                .neighbor(neighbor(NODE))
                .store(store)
                .build()
                .expect("témoin");
            Peer {
                node,
                host,
                inbox: wire.inbox,
            }
        };
        let admin = {
            let (host, wire) = (Host::default(), peer_wire(ADMIN, &hub_inbox));
            let node: TestNode = NodeBuilder::new(scratch.config(ADMIN))
                .adapter(host.clone())
                .transport(wire.clone())
                .registry(registry(&[NODE, WITNESS]))
                .neighbor(neighbor(NODE))
                .build()
                .expect("administrateur");
            Peer {
                node,
                host,
                inbox: wire.inbox,
            }
        };
        Self {
            seed,
            round: 0,
            draw: Draw(seed),
            config: scratch.config(NODE),
            scratch,
            now: 0,
            hub_inbox,
            witness,
            received,
            admin,
            observations: BTreeMap::new(),
            written: 0,
            mid_turn_cuts: 0,
            states_checked: BTreeSet::new(),
            old_observations: 0,
        }
    }

    fn at_round(&self) -> String {
        format!("graine {}, tour {}", self.seed, self.round)
    }

    fn hub(&self, host: &Host, sends_left: &Rc<Cell<Option<u64>>>) -> Hub {
        let witness = Wire {
            inbox: Rc::clone(&self.hub_inbox),
            outbox: Rc::clone(&self.witness.inbox),
            ..Wire::alone(NODE)
        };
        let admin = Wire {
            outbox: Rc::clone(&self.admin.inbox),
            ..Wire::alone(NODE)
        };
        NodeBuilder::new(self.config.clone())
            .adapter(host.clone())
            .transport(HubWire {
                witness,
                admin,
                sends_left: Rc::clone(sends_left),
            })
            .registry(registry(&[NODE, WITNESS]))
            .neighbor(neighbor(WITNESS))
            .neighbor(neighbor(ADMIN))
            .store(self.scratch.journal())
            .build()
            .unwrap_or_else(|error| panic!("{} : {error}", self.at_round()))
    }

    /// Une écriture d'objet neuf, `state` ou `obs`, de priorité tirée au sort.
    fn write(&mut self, class: &str, priorities: &[Priority]) -> LocalWrite {
        self.written += 1;
        let index = usize::try_from(self.draw.below(priorities.len() as u64)).expect("indice");
        let value = u8::try_from(self.written % 256).expect("octet");
        // Contenu d'un `state` « poser » ; libre pour une `obs`.
        write(
            &format!("/t1/c42/{class}/track/{}", self.written),
            priorities[index],
            &set(value),
        )
    }

    fn revocation(&mut self) -> LocalWrite {
        self.written += 1;
        let mut bytes = [0x5a; 32];
        bytes[..8].copy_from_slice(&self.written.to_be_bytes());
        let target = Ed25519Signer::from_seed(bytes).public_key();
        let (entity, payload) =
            mx_registry::revocation("t1", &target, Hlc::from_raw(1)).expect("révocation");
        LocalWrite {
            entity,
            priority: Priority::Flash,
            payload,
        }
    }

    /// Les deux voisins font un pas, puis le nœud. `None` s'il est coupé pendant le sien.
    fn turn(&mut self, hub: Hub, host: &Host) -> Option<Hub> {
        let now = at(self.now);
        let context = self.at_round();
        for notices in [self.witness.node.step(now), self.admin.node.step(now)] {
            notices.unwrap_or_else(|error| panic!("{context} : voisin : {error}"));
        }
        let stepped = catch_unwind(AssertUnwindSafe(move || {
            // Détruit pendant le déroulement : `redb` n'écrit alors rien en fermant.
            let mut hub = hub;
            let notices = hub.step(now);
            (hub, notices)
        }));
        let published = host.published();
        for (entity, _) in published.iter().filter(|(e, _)| e.contains("/obs/")) {
            self.observations.entry(entity.clone()).or_insert(self.now);
        }
        host.0.borrow_mut().published.clear();
        match stepped {
            Ok((hub, notices)) => {
                notices.unwrap_or_else(|error| panic!("{context} : {error}"));
                Some(hub)
            }
            Err(payload) if payload.is::<Cut>() => {
                self.mid_turn_cuts += 1;
                None
            }
            Err(payload) => resume_unwind(payload),
        }
    }

    /// Avance l'horloge de 1 ms au moins et `step` au plus, sans passer l'échéance annoncée.
    fn advance(&mut self, hub: &Hub, step: u64) {
        let asked = self.now + step;
        let due = hub
            .next_deadline()
            .map_or(asked, |due| due.0.saturating_sub(START));
        self.now = asked.min(due).max(self.now + 1);
    }

    /// Des tours jusqu'à `target`, à intervalles tirés au sort.
    fn wait(&mut self, mut hub: Hub, host: &Host, target: u64) -> Option<Hub> {
        for _ in 0..WAIT_TURNS {
            if self.now >= target {
                return Some(hub);
            }
            let step = 1 + self.draw.below(9_000).min(target - self.now - 1);
            self.advance(&hub, step);
            hub = self.turn(hub, host)?;
        }
        panic!(
            "{} : l'horloge n'atteint pas {target}, elle est à {}",
            self.at_round(),
            self.now
        );
    }

    /// Une vie du nœud où tout le monde écrit : `state`, `obs` et révocations, coupée pendant
    /// les envois d'un tour ou entre deux tours.
    fn busy_life(
        &mut self,
        mut hub: Hub,
        host: &Host,
        sends_left: &Cell<Option<u64>>,
    ) -> Option<Hub> {
        use Priority::{Flash, Immediate, Routine};
        const ALL: [Priority; 3] = [Routine, Immediate, Flash];
        for _ in 0..4 + self.draw.below(8) {
            for _ in 0..self.draw.below(3) {
                let class = ["obs", "state"][usize::from(self.draw.below(2) == 0)];
                let write = self.write(class, &ALL);
                host.push(write);
            }
            if self.draw.below(3) == 0 {
                let class = ["obs", "state"][usize::from(self.draw.below(2) == 0)];
                let write = self.write(class, &ALL);
                self.witness.host.push(write);
            }
            if self.draw.below(20) == 0 {
                let revocation = self.revocation();
                self.admin.host.push(revocation);
            }
            sends_left.set((self.draw.below(3) == 0).then(|| self.draw.below(4)));
            hub = self.turn(hub, host)?;
            sends_left.set(None);
            let step = 1 + self.draw.below(1_500);
            self.advance(&hub, step);
        }
        Some(hub)
    }

    /// Une vie où seules des `obs` qui attendent sont écrites, ici et chez le témoin, puis
    /// de 20 à 50 s sans écriture.
    fn quiet_life(&mut self, hub: Hub, host: &Host) -> Option<Hub> {
        const WAITING: [Priority; 2] = [Priority::Routine, Priority::Immediate];
        let settled = self.now + 500;
        let mut hub = self.wait(hub, host, settled)?;
        for _ in 0..1 + self.draw.below(4) {
            let own = self.write("obs", &WAITING);
            host.push(own);
            if self.draw.below(2) == 0 {
                let remote = self.write("obs", &WAITING);
                self.witness.host.push(remote);
            }
            hub = self.turn(hub, host)?;
            let step = 1 + self.draw.below(3_000);
            self.advance(&hub, step);
        }
        let target = self.now + 20_000 + self.draw.below(30_000);
        self.wait(hub, host, target)
    }

    /// Une vie du nœud, sa coupure, et le contrôle du journal rouvert.
    fn life(&mut self, quiet: bool) {
        let host = Host::default();
        let sends_left = Rc::new(Cell::new(None));
        let hub = self.hub(&host, &sends_left);
        let alive = if quiet {
            self.quiet_life(hub, &host)
        } else {
            self.busy_life(hub, &host, &sends_left)
        };
        if let Some(hub) = alive {
            let _ = catch_unwind(AssertUnwindSafe(move || {
                let _killed = hub;
                resume_unwind(Box::new(Cut));
            }));
        }
        let cut = self.now;
        self.check(cut);
        // Ce qui était en route vers le nœud est perdu avec lui.
        self.hub_inbox.borrow_mut().clear();
        self.now += 500;
    }

    fn check(&mut self, cut: u64) {
        // Le témoin finit de ranger ce qui lui est parvenu avant la coupure.
        for _ in 0..3 {
            self.now += 100;
            let context = self.at_round();
            self.witness
                .node
                .step(at(self.now))
                .unwrap_or_else(|error| panic!("{context} : témoin : {error}"));
        }
        let journal = self.scratch.journal();
        let received = self.received.borrow();
        for found in received.sync_keys(None, usize::MAX).expect("lecture") {
            let op = received
                .get(&found.id)
                .expect("lecture")
                .expect("opération");
            if op.op().class() != DataClass::State || op.op().author() == key(WITNESS) {
                continue;
            }
            assert!(
                journal.get(&found.id).expect("lecture").is_some(),
                "{} : le témoin a reçu {}, absent du journal rouvert",
                self.at_round(),
                op.op().id().as_str()
            );
            self.states_checked.insert(op.op().id().clone());
        }
        let context = self.at_round();
        let mut old = 0;
        self.observations.retain(|entity, seen| {
            let name = entity.parse().expect("nom");
            let held = journal.latest_obs(&name).expect("lecture").is_some();
            let age = cut - *seen;
            assert!(
                held || age <= 30_000,
                "{context} : {entity}, vieille de {age} ms à la coupure, est perdue"
            );
            old += u64::from(age > 30_000);
            held
        });
        self.old_observations += old;
    }
}

/// Essai dirigé : la coupure suit la remise de la première trame que le nœud
/// émet dans le tour où il la reçoit.
#[test]
fn a_relayed_revocation_the_witness_received_is_on_disk_after_a_cut() {
    let mut world = World::new(0);
    let host = Host::default();
    let sends_left = Rc::new(Cell::new(None));
    let hub = world.hub(&host, &sends_left);
    // Les liens ouverts et l'échange initial fini, la réconciliation périodique pas encore due.
    let hub = world.wait(hub, &host, 5_000).expect("sans coupure");
    let revocation = world.revocation();
    let revoked = revocation.entity.clone();
    world.admin.host.push(revocation);
    sends_left.set(Some(0));
    assert!(world.turn(hub, &host).is_none(), "le nœud n'a rien émis");
    world.check(world.now);
    assert!(
        world.states_checked.contains(&revoked),
        "le témoin n'a pas reçu la révocation"
    );
}

fn neighbour_never_ahead(seed: u64) {
    let mut world = World::new(seed);
    for round in 0..ROUNDS {
        world.round = round;
        world.life(false);
    }
    let revocations = world
        .states_checked
        .iter()
        .filter(|name| name.cell() == "_mx")
        .count();
    let states = world.states_checked.len() - revocations;
    assert!(
        states > 0 && revocations > 0 && world.mid_turn_cuts > 0,
        "graine {seed} : essai à vide ({states} state, {revocations} révocations, {} coupures \
         en plein tour)",
        world.mid_turn_cuts
    );
}

fn observations_bounded(seed: u64) {
    let mut world = World::new(seed);
    for round in 0..ROUNDS {
        world.round = round;
        // Une vie chargée sur quatre : les coupures ne suivent pas que le calme.
        world.life(round % 4 != 3);
    }
    assert!(
        world.old_observations > 0,
        "graine {seed} : aucune obs de plus de 30 s"
    );
}

macro_rules! seeds {
    ($name:ident, $run:ident) => {
        mod $name {
            seeds!(@each $run: seed_0 = 0, seed_1 = 1, seed_2 = 2, seed_3 = 3,
                seed_4 = 4, seed_5 = 5, seed_6 = 6, seed_7 = 7);
        }
    };
    (@each $run:ident: $($test:ident = $seed:literal),*) => {$(
        #[test]
        fn $test() {
            super::$run($seed);
        }
    )*};
}

seeds!(
    no_state_or_mx_a_neighbour_received_is_missing_after_a_cut,
    neighbour_never_ahead
);
seeds!(
    a_cut_loses_at_most_thirty_seconds_of_observations,
    observations_bounded
);
