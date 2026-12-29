//! Banc à deux nœuds : un nœud qui porte l'adaptateur CoT, un voisin, un journal gardé.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;

use matrix::mx_core::{
    EntityName, EntityPrefix, Hlc, Millis, NodeId, OpId, Operation, Priority, UnixMillis,
    VerifiedOp,
};
use matrix::mx_crypto::{open, seal, Ed25519Signer};
use matrix::mx_registry::{self, Registry};
use matrix::ports::{
    Adapter, Destination, EntityUpdate, Frame, Inserted, LocalWrite, Signer, Store, StoreError,
    SyncKey, Transport, TransportError,
};
use matrix::{HostTime, Node, NodeBuilder, NodeConfig, Notice};
use mx_adapter_cot::{CotAdapter, CotInput, CotLimits, CotObservation, EntityArea, Uid};
use mx_store_mem::MemStore;

pub(crate) const START: u64 = 1_700_000_000_000;
/// Graines des clés du nœud qui porte l'adaptateur et de son voisin.
pub(crate) const COT: u8 = 1;
pub(crate) const PEER: u8 = 2;

pub(crate) fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

pub(crate) fn node_of(seed: u8) -> NodeId {
    NodeId(signer(seed).public_key().0)
}

pub(crate) fn admin() -> Ed25519Signer {
    signer(0xad)
}

pub(crate) fn sealed(
    author: &Ed25519Signer,
    entity: EntityName,
    hlc: Hlc,
    priority: Priority,
    payload: Vec<u8>,
) -> VerifiedOp {
    let op = Operation::new(
        entity,
        Vec::new(),
        hlc,
        author.public_key(),
        priority,
        payload,
    )
    .expect("opération");
    open(seal(&op, author).expect("scellement")).expect("ouverture")
}

/// Enrôlement de la clé de `seed` et droit d'écrire tout le théâtre.
pub(crate) fn provisioning(seed: u8) -> [VerifiedOp; 2] {
    let target = signer(seed).public_key();
    let everything: EntityPrefix = "".parse().expect("préfixe");
    [
        mx_registry::enrolment("t1", &target).expect("enrôlement"),
        mx_registry::acl_grant("t1", &target, &everything).expect("octroi"),
    ]
    .map(|(entity, payload)| {
        sealed(
            &admin(),
            entity,
            Hlc::from_raw(1_000),
            Priority::Flash,
            payload,
        )
    })
}

pub(crate) fn registry(seeds: &[u8]) -> Registry {
    let mut registry = Registry::new("t1", [admin().public_key()]).expect("registre");
    for seed in seeds {
        for op in provisioning(*seed) {
            registry.admit(&op).expect("admission");
        }
    }
    registry
}

pub(crate) fn config(seed: u8, frame_bytes: usize) -> NodeConfig {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let thread = std::thread::current().name().unwrap_or("test").to_owned();
    let stem = format!("{}-{thread}-{seed}", std::process::id());
    let key = dir.join(format!("{stem}.key"));
    let toml = dir.join(format!("{stem}.toml"));
    std::fs::write(&key, [seed; 32]).expect("identité");
    let text = format!("[node]\nidentity = {key:?}\n[transport]\nframe_bytes = {frame_bytes}\n");
    std::fs::write(&toml, text).expect("configuration");
    NodeConfig::from_file(&toml).expect("configuration")
}

/// Journal dont le test garde une poignée, qui survit au nœud.
#[derive(Clone, Default)]
pub(crate) struct Journal {
    pub(crate) store: Rc<RefCell<MemStore>>,
    /// Identifiants passés à `insert`, retenus ou non.
    pub(crate) seen: Rc<RefCell<Vec<OpId>>>,
}

impl Journal {
    /// Auteur et contenu de l'observation présente sous le nom de `uid`.
    pub(crate) fn present(&self, uid: &str) -> Option<(NodeId, CotObservation)> {
        let op = self.latest_obs(&name(uid)).expect("journal")?;
        let content = CotObservation::decode(op.op().payload()).ok()?;
        Some((NodeId(op.op().author().0), content))
    }
}

impl Store for Journal {
    fn commit(&mut self) -> Result<(), StoreError> {
        self.store.borrow_mut().commit()
    }

    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
        self.store.borrow_mut().remove_obs(entity)
    }

    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        self.seen.borrow_mut().push(op.id());
        self.store.borrow_mut().insert(op)
    }
    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        self.store.borrow().get(id)
    }
    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.store.borrow().heads(entity)
    }
    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        self.store.borrow().latest_obs(entity)
    }
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        self.store.borrow().missing_parents()
    }
    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        self.store.borrow().sync_keys(after, limit)
    }
}

pub(crate) type Queue = Rc<RefCell<VecDeque<(NodeId, Frame)>>>;

#[derive(Clone)]
pub(crate) struct Wire {
    pub(crate) me: NodeId,
    pub(crate) inbox: Queue,
    pub(crate) outbox: Queue,
}

pub(crate) fn wires() -> (Wire, Wire) {
    let (to_cot, to_peer) = (Queue::default(), Queue::default());
    let cot = Wire {
        me: node_of(COT),
        inbox: to_cot.clone(),
        outbox: to_peer.clone(),
    };
    let peer = Wire {
        me: node_of(PEER),
        inbox: to_peer,
        outbox: to_cot,
    };
    (cot, peer)
}

impl Transport for Wire {
    fn send(&mut self, _to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.outbox.borrow_mut().push_back((self.me, frame));
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.inbox.borrow_mut().pop_front()
    }
}

/// Système hôte du voisin : il écrit ce que le test lui donne.
#[derive(Clone, Default)]
pub(crate) struct Writer(pub(crate) Rc<RefCell<VecDeque<LocalWrite>>>);

impl Adapter for Writer {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        self.0.borrow_mut().pop_front()
    }

    fn publish(&mut self, _update: EntityUpdate) {}
}

pub(crate) type Clock = Box<dyn Fn() -> UnixMillis>;

/// Nœud qui porte l'adaptateur CoT, avec l'horloge que les deux partagent.
pub(crate) struct Cot {
    pub(crate) node: Node<CotAdapter<Clock>, Wire, Journal>,
    pub(crate) input: CotInput,
    pub(crate) journal: Journal,
    pub(crate) now: Rc<Cell<u64>>,
}

pub(crate) struct Setup {
    pub(crate) journal: Journal,
    pub(crate) wire: Wire,
    pub(crate) registry: Registry,
    pub(crate) frame_bytes: usize,
    pub(crate) limits: CotLimits,
    /// Millisecondes après le départ.
    pub(crate) at: u64,
}

impl Setup {
    pub(crate) fn new(journal: &Journal) -> Self {
        Self {
            journal: journal.clone(),
            wire: wires().0,
            registry: registry(&[COT, PEER]),
            frame_bytes: 1_200,
            limits: CotLimits::default(),
            at: 0,
        }
    }

    pub(crate) fn start(self) -> Cot {
        let now = Rc::new(Cell::new(START + self.at));
        let read = Rc::clone(&now);
        let clock: Clock = Box::new(move || UnixMillis(read.get()));
        let area = EntityArea::new("t1", "c42").expect("espace");
        let adapter = CotAdapter::new(area, clock, self.limits, &self.journal).expect("adaptateur");
        let input = adapter.input();
        let node = NodeBuilder::new(config(COT, self.frame_bytes))
            .adapter(adapter)
            .transport(self.wire)
            .registry(self.registry)
            .store(self.journal.clone())
            .neighbor(node_of(PEER))
            .build()
            .expect("nœud");
        Cot {
            node,
            input,
            journal: self.journal,
            now,
        }
    }
}

impl Cot {
    pub(crate) fn step(&mut self) -> Vec<Notice> {
        let ms = self.now.get() - START;
        let host = HostTime::new(UnixMillis(self.now.get()), Millis(ms));
        let notices = self.node.step(host).expect("pas");
        self.now.set(self.now.get() + 100);
        notices
    }
}

pub(crate) struct Peer {
    pub(crate) node: Node<Writer, Wire, Journal>,
    pub(crate) writer: Writer,
    pub(crate) journal: Journal,
}

pub(crate) fn peer(journal: Journal, wire: Wire) -> Peer {
    let writer = Writer::default();
    let node = NodeBuilder::new(config(PEER, 1_200))
        .adapter(writer.clone())
        .transport(wire)
        .registry(registry(&[COT, PEER]))
        .store(journal.clone())
        .neighbor(node_of(COT))
        .build()
        .expect("voisin");
    Peer {
        node,
        writer,
        journal,
    }
}

/// Un pas chacun, sur la même horloge, pendant 20 tours.
pub(crate) fn exchange(cot: &mut Cot, peer: &mut Peer) {
    for _ in 0..20 {
        let ms = cot.now.get() - START;
        let host = HostTime::new(UnixMillis(cot.now.get()), Millis(ms));
        peer.node.step(host).expect("pas du voisin");
        cot.step();
    }
}

pub(crate) fn name(uid: &str) -> EntityName {
    EntityArea::new("t1", "c42")
        .expect("espace")
        .entity(&Uid::new(uid).expect("UID"))
        .expect("nom")
}
