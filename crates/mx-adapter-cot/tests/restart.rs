//! L'adaptateur dans un vrai nœud, avec un voisin et un journal gardé d'un nœud à l'autre.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::num::NonZeroUsize;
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
use matrix::{EngineError, HostTime, Node, NodeBuilder, NodeConfig, Notice};
use mx_adapter_cot::{
    ConnectionId, CotAdapter, CotInput, CotLimits, CotObservation, CotType, EntityArea, Latitude,
    Longitude, Refusals, Uid,
};
use mx_store_mem::MemStore;

const START: u64 = 1_700_000_000_000;
const MINUTES_10: u64 = 600_000;
/// Graines des clés du nœud qui porte l'adaptateur et de son voisin.
const COT: u8 = 1;
const PEER: u8 = 2;

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

fn node_of(seed: u8) -> NodeId {
    NodeId(signer(seed).public_key().0)
}

fn admin() -> Ed25519Signer {
    signer(0xad)
}

fn sealed(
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
fn provisioning(seed: u8) -> [VerifiedOp; 2] {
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

fn registry(seeds: &[u8]) -> Registry {
    let mut registry = Registry::new("t1", [admin().public_key()]).expect("registre");
    for seed in seeds {
        for op in provisioning(*seed) {
            registry.admit(&op).expect("admission");
        }
    }
    registry
}

fn config(seed: u8, frame_bytes: usize) -> NodeConfig {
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
struct Journal {
    store: Rc<RefCell<MemStore>>,
    /// Identifiants passés à `insert`, retenus ou non.
    seen: Rc<RefCell<Vec<OpId>>>,
}

impl Journal {
    fn holding(ops: impl IntoIterator<Item = VerifiedOp>) -> Self {
        let mut journal = Self::default();
        for op in ops {
            journal.insert(op).expect("insertion");
        }
        journal
    }

    /// Auteur et contenu de l'observation présente sous le nom de `uid`.
    fn present(&self, uid: &str) -> Option<(NodeId, CotObservation)> {
        let op = self.latest_obs(&name(uid)).expect("journal")?;
        let content = CotObservation::decode(op.op().payload()).ok()?;
        Some((NodeId(op.op().author().0), content))
    }

    fn time(&self, uid: &str) -> Option<u64> {
        self.present(uid).map(|(_, content)| content.time.0)
    }
}

impl Store for Journal {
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

type Queue = Rc<RefCell<VecDeque<(NodeId, Frame)>>>;

#[derive(Clone)]
struct Wire {
    me: NodeId,
    inbox: Queue,
    outbox: Queue,
}

fn wires() -> (Wire, Wire) {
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
struct Writer(Rc<RefCell<VecDeque<LocalWrite>>>);

impl Adapter for Writer {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        self.0.borrow_mut().pop_front()
    }

    fn publish(&mut self, _update: EntityUpdate) {}
}

type Clock = Box<dyn Fn() -> UnixMillis>;

/// Nœud qui porte l'adaptateur CoT, avec l'horloge que les deux partagent.
struct Cot {
    node: Node<CotAdapter<Clock>, Wire, Journal>,
    input: CotInput,
    journal: Journal,
    now: Rc<Cell<u64>>,
}

struct Setup {
    journal: Journal,
    wire: Wire,
    registry: Registry,
    frame_bytes: usize,
    limits: CotLimits,
    /// Millisecondes après le départ.
    at: u64,
}

impl Setup {
    fn new(journal: &Journal) -> Self {
        Self {
            journal: journal.clone(),
            wire: wires().0,
            registry: registry(&[COT, PEER]),
            frame_bytes: 1_200,
            limits: CotLimits::default(),
            at: 0,
        }
    }

    fn start(self) -> Cot {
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
    fn step(&mut self) -> Vec<Notice> {
        let ms = self.now.get() - START;
        let host = HostTime::new(UnixMillis(self.now.get()), Millis(ms));
        let notices = self.node.step(host).expect("pas");
        self.now.set(self.now.get() + 100);
        notices
    }

    /// Offre `observation` et fait un pas. Vrai si le pas a inséré une opération et qu'elle est
    /// alors l'observation présente.
    fn accept(&mut self, observation: &CotObservation) -> bool {
        self.input.offer(observation.clone()).expect("file");
        let before = self.journal.seen.borrow().len();
        assert_eq!(self.step(), Vec::new());
        let present = self.journal.present(observation.uid.as_str());
        self.journal.seen.borrow().len() > before
            && present.is_some_and(|(_, content)| content == *observation)
    }
}

struct Peer {
    node: Node<Writer, Wire, Journal>,
    writer: Writer,
    journal: Journal,
}

fn peer(journal: Journal, wire: Wire) -> Peer {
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
fn exchange(cot: &mut Cot, peer: &mut Peer) {
    for _ in 0..20 {
        let ms = cot.now.get() - START;
        let host = HostTime::new(UnixMillis(cot.now.get()), Millis(ms));
        peer.node.step(host).expect("pas du voisin");
        cot.step();
    }
}

fn event(uid: &str, time: u64) -> CotObservation {
    CotObservation {
        uid: Uid::new(uid).expect("UID"),
        connection: ConnectionId::new("tak").expect("connexion"),
        cot_type: CotType::new("a-f-G-U-C").expect("type"),
        time: UnixMillis(time),
        stale: UnixMillis(START + 3_600_000),
        lat: Latitude::from_e7(450_000_000).expect("latitude"),
        lon: Longitude::from_e7(50_000_000).expect("longitude"),
        hae: None,
        ce: None,
        le: None,
    }
}

fn name(uid: &str) -> EntityName {
    EntityArea::new("t1", "c42")
        .expect("espace")
        .entity(&Uid::new(uid).expect("UID"))
        .expect("nom")
}

/// Observation de `author` sous le nom de `uid`, au HLC de l'instant `ms` après le départ.
fn held(author: u8, uid: &str, ms: u64, payload: Vec<u8>) -> VerifiedOp {
    sealed(
        &signer(author),
        name(uid),
        Hlc::from_raw((START + ms) << 16),
        Priority::Routine,
        payload,
    )
}

fn content(uid: &str, time: u64) -> Vec<u8> {
    event(uid, time).encode().expect("contenu")
}

#[test]
fn the_operation_is_signed_by_the_adapter_key_and_keeps_uid_and_connection() {
    let journal = Journal::default();
    let mut cot = Setup::new(&journal).start();
    let observation = event("ANDROID-1", START);
    assert!(cot.accept(&observation));
    assert_eq!(
        journal.present("ANDROID-1"),
        Some((node_of(COT), observation))
    );
}

#[test]
fn each_write_is_published_before_the_next_event_is_judged() {
    let mut cot = Setup::new(&Journal::default()).start();
    for _ in 0..2 {
        cot.input.offer(event("a", START)).expect("file");
    }
    assert_eq!(cot.step(), Vec::new());
    assert_eq!(cot.journal.seen.borrow().len(), 1);
    assert_eq!(cot.input.refusals().not_newer, 1);
}

#[test]
fn a_write_the_engine_refuses_does_not_move_the_reference() {
    let journal = Journal::default();
    let (wire, peer_wire) = wires();
    let mut setup = Setup::new(&journal);
    setup.wire = wire;
    setup.registry = registry(&[PEER]);
    let mut cot = setup.start();
    let observation = event("a", START);
    cot.input.offer(observation.clone()).expect("file");
    let notices = cot.step();
    assert!(
        notices.iter().any(|notice| matches!(
            notice,
            Notice::WriteRejected {
                error: EngineError::AccessDenied { .. },
                ..
            }
        )),
        "{notices:?}"
    );
    // Le voisin relaie le droit manquant.
    let mut peer = peer(Journal::holding(provisioning(COT)), peer_wire);
    exchange(&mut cot, &mut peer);
    cot.input.offer(observation.clone()).expect("file");
    cot.step();
    assert_eq!(journal.present("a"), Some((node_of(COT), observation)));
    assert_eq!(cot.input.refusals(), Refusals::default());
}

#[test]
fn a_content_too_big_for_the_frame_comes_back_in_the_notices() {
    let journal = Journal::default();
    let mut setup = Setup::new(&journal);
    setup.frame_bytes = 200;
    let mut cot = setup.start();
    let mut big = event(&"u".repeat(64), START);
    big.connection = ConnectionId::new(&"c".repeat(32)).expect("connexion");
    for _ in 0..2 {
        cot.input.offer(big.clone()).expect("file");
        let notices = cot.step();
        assert!(
            matches!(notices.as_slice(), [Notice::WriteRejected { .. }]),
            "{notices:?}"
        );
    }
    assert_eq!(cot.input.refusals(), Refusals::default());
}

#[test]
fn a_write_outranked_by_a_newer_hlc_changes_nothing_and_says_nothing() {
    let journal = Journal::holding([held(PEER, "a", 3_600_000, content("a", START - 10))]);
    let mut cot = Setup::new(&journal).start();
    for _ in 0..2 {
        cot.input.offer(event("a", START)).expect("file");
        assert_eq!(cot.step(), Vec::new());
    }
    assert_eq!(journal.time("a"), Some(START - 10));
    assert_eq!(cot.input.refusals(), Refusals::default());
}

/// Un nœud accepte un événement de `time` T = `START`, puis s'arrête.
fn before_the_restart() -> Journal {
    let journal = Journal::default();
    let mut cot = Setup::new(&journal).start();
    assert!(cot.accept(&event("a", START)));
    journal
}

fn refuses_up_to_and_accepts_after(cot: &mut Cot, reference: u64) {
    assert!(!cot.accept(&event("a", reference - 1)));
    assert!(!cot.accept(&event("a", reference)));
    assert_eq!(cot.input.refusals().not_newer, 2);
    assert!(cot.accept(&event("a", reference + 1)));
}

#[test]
fn restart_with_the_journal_kept_resumes_from_its_time() {
    let journal = before_the_restart();
    let mut setup = Setup::new(&journal);
    setup.at = 1_000;
    refuses_up_to_and_accepts_after(&mut setup.start(), START);
}

#[test]
fn restart_with_the_state_lost_resumes_from_what_the_neighbor_returns() {
    let kept_by_the_neighbor = before_the_restart();
    let journal = Journal::default();
    let (wire, peer_wire) = wires();
    let mut setup = Setup::new(&journal);
    setup.wire = wire;
    setup.at = 1_000;
    let mut cot = setup.start();
    let mut peer = peer(kept_by_the_neighbor, peer_wire);
    exchange(&mut cot, &mut peer);
    assert_eq!(journal.time("a"), Some(START));
    refuses_up_to_and_accepts_after(&mut cot, START);
}

/// Cas 3 et 4 de la reprise : aucune référence lisible.
fn resumes_from_the_first_unexpired_event(journal: &Journal) {
    let mut setup = Setup::new(journal);
    setup.at = 1_000;
    let mut cot = setup.start();
    let mut expired = event("a", START + 500);
    expired.stale = UnixMillis(START + 1_000);
    assert!(!cot.accept(&expired));
    assert_eq!(cot.input.refusals().expired, 1);
    assert!(cot.accept(&event("a", START - 500)));
    refuses_up_to_and_accepts_after(&mut cot, START - 500);
}

#[test]
fn restart_with_the_state_lost_and_no_neighbor_takes_the_first_unexpired_event() {
    before_the_restart();
    resumes_from_the_first_unexpired_event(&Journal::default());
}

#[test]
fn restart_with_an_unreadable_content_takes_the_first_unexpired_event() {
    let journal = Journal::holding([held(COT, "a", 0, vec![0xff, 0x00])]);
    resumes_from_the_first_unexpired_event(&journal);
}

/// Trames d'une écriture du voisin, faite à l'heure `START + 2 s`, obtenues face à un jumeau
/// du nœud pour que le vrai n'ait rien échangé avant.
fn older_write_of_the_neighbor(payload: Vec<u8>) -> (OpId, VecDeque<(NodeId, Frame)>) {
    let (twin_wire, peer_wire) = wires();
    let frames = twin_wire.inbox.clone();
    let mut setup = Setup::new(&Journal::default());
    setup.wire = twin_wire;
    let mut twin = setup.start();
    let mut peer = peer(Journal::default(), peer_wire);
    exchange(&mut twin, &mut peer);
    frames.borrow_mut().clear();
    peer.writer.0.borrow_mut().push_back(LocalWrite {
        entity: name("a"),
        priority: Priority::Flash,
        payload,
    });
    let now = twin.now.get();
    let host = HostTime::new(UnixMillis(now), Millis(now - START));
    peer.node.step(host).expect("pas du voisin");
    let op = peer.journal.latest_obs(&name("a")).expect("journal");
    (op.expect("observation").id(), frames.take())
}

#[test]
fn an_observation_of_an_older_hlc_from_a_neighbor_does_not_move_the_reference_back() {
    let journal = Journal::default();
    let (wire, _) = wires();
    let inbox = wire.inbox.clone();
    let mut setup = Setup::new(&journal);
    setup.wire = wire;
    setup.at = 10_000;
    let mut cot = setup.start();
    assert!(cot.accept(&event("a", START)));
    let (older_id, frames) = older_write_of_the_neighbor(content("a", START - 100));
    inbox.borrow_mut().extend(frames);
    cot.step();
    assert!(journal.seen.borrow().contains(&older_id), "jamais reçue");
    assert_eq!(journal.time("a"), Some(START));
    assert!(!cot.accept(&event("a", START - 99)));
    assert_eq!(cot.input.refusals().not_newer, 1);
}

#[test]
fn a_far_time_read_back_from_the_journal_does_not_block_the_uid() {
    for (time, blocks) in [
        (START + MINUTES_10, true),
        (START + MINUTES_10 + 1, false),
        (u64::MAX, false),
    ] {
        let journal = Journal::holding([held(PEER, "a", 0, content("a", time))]);
        let mut cot = Setup::new(&journal).start();
        // Premier pas à `START` : la borne est exacte.
        assert_eq!(cot.accept(&event("a", START)), !blocks, "{time}");
        if !blocks {
            assert_eq!(journal.time("a"), Some(START));
            assert!(!cot.accept(&event("a", START)), "{time}");
        }
    }
}

#[test]
fn a_far_time_returned_by_a_neighbor_does_not_block_the_uid() {
    let journal = Journal::default();
    let (wire, peer_wire) = wires();
    let mut setup = Setup::new(&journal);
    setup.wire = wire;
    let mut cot = setup.start();
    let mut peer = peer(Journal::default(), peer_wire);
    exchange(&mut cot, &mut peer);
    peer.writer.0.borrow_mut().push_back(LocalWrite {
        entity: name("a"),
        priority: Priority::Flash,
        payload: content("a", u64::MAX),
    });
    exchange(&mut cot, &mut peer);
    assert_eq!(journal.time("a"), Some(u64::MAX));
    let now = cot.now.get();
    assert!(cot.accept(&event("a", now)));
    assert_eq!(journal.time("a"), Some(now));
    assert!(!cot.accept(&event("a", now)));
}

fn limits(tracked_uids: usize) -> CotLimits {
    let mut limits = CotLimits::default();
    limits.tracked_uids = NonZeroUsize::new(tracked_uids).expect("borne");
    limits
}

#[test]
fn the_journal_is_read_back_up_to_the_uid_limit() {
    let journal = Journal::holding(
        ["a", "b", "c"]
            .into_iter()
            .zip(0..)
            .map(|(uid, ms)| held(PEER, uid, ms, content(uid, START - 100))),
    );
    let mut setup = Setup::new(&journal);
    setup.limits = limits(2);
    let mut cot = setup.start();
    assert_eq!(cot.input.refusals().too_many_uids, 1);
    assert!(!cot.accept(&event("c", START)));
    assert_eq!(cot.input.refusals().too_many_uids, 2);
    assert!(cot.accept(&event("a", START)));
    assert!(cot.accept(&event("b", START)));
}

#[test]
fn the_journal_is_read_back_past_its_first_page_of_256_keys() {
    for count in [255_u64, 256, 257, 513] {
        let journal = Journal::holding((0..count).map(|index| {
            let uid = format!("u{index}");
            held(PEER, &uid, index, content(&uid, START))
        }));
        let mut cot = Setup::new(&journal).start();
        let last = format!("u{}", count - 1);
        assert!(!cot.accept(&event(&last, START)), "{count}");
        assert_eq!(cot.input.refusals().not_newer, 1);
    }
}

/// Contenu d'une observation de `uid` à `START - 100`, qui expire à `stale`.
fn expiring(uid: &str, stale: u64) -> Vec<u8> {
    let mut observation = event(uid, START - 100);
    observation.stale = UnixMillis(stale);
    observation.encode().expect("contenu")
}

#[test]
fn the_journal_read_back_gives_the_places_of_expired_observations_to_active_ones() {
    let live = START + 3_600_000;
    let journal = Journal::holding(
        [
            ("a", START - 1),
            ("b", START),
            ("c", START + 1),
            ("d", live),
        ]
        .into_iter()
        .zip(0..)
        .map(|((uid, stale), ms)| held(PEER, uid, ms, expiring(uid, stale))),
    );
    let mut setup = Setup::new(&journal);
    setup.limits = limits(2);
    let mut cot = setup.start();
    assert_eq!(cot.input.refusals().too_many_uids, 0);
    assert!(!cot.accept(&event("c", START - 101)));
    assert!(!cot.accept(&event("d", START - 101)));
    assert_eq!(cot.input.refusals().not_newer, 2);
}

#[test]
fn an_expired_observation_read_back_past_the_limit_is_neither_tracked_nor_counted() {
    let live = START + 3_600_000;
    let journal = Journal::holding(
        [("a", live), ("x", START), ("b", live)]
            .into_iter()
            .zip(0..)
            .map(|((uid, stale), ms)| held(PEER, uid, ms, expiring(uid, stale))),
    );
    let mut setup = Setup::new(&journal);
    setup.limits = limits(1);
    let mut cot = setup.start();
    assert_eq!(cot.input.refusals().too_many_uids, 1);
    assert!(!cot.accept(&event("a", START - 101)));
    assert_eq!(cot.input.refusals().not_newer, 1);
}

#[test]
fn a_write_the_engine_refuses_at_the_uid_limit_frees_no_place() {
    let journal = Journal::holding([held(PEER, "a", 0, expiring("a", START))]);
    let mut setup = Setup::new(&journal);
    setup.limits = limits(1);
    setup.registry = registry(&[PEER]);
    let mut cot = setup.start();
    cot.input.offer(event("b", START)).expect("file");
    let notices = cot.step();
    assert!(
        matches!(notices.as_slice(), [Notice::WriteRejected { .. }]),
        "{notices:?}"
    );
    assert!(!cot.accept(&event("a", START - 101)));
    assert_eq!(cot.input.refusals().not_newer, 1);
    assert_eq!(cot.input.refusals().too_many_uids, 0);
}
