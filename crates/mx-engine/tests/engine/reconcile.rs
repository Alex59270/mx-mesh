use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::num::{NonZeroU32, NonZeroUsize};
use std::rc::Rc;

use mx_core::{Millis, NodeId, OpId, Operation, ParentPrefix, Priority, PublicKey, UnixMillis};
use mx_crypto::{open, open_compressed, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_parents_request_frame, encode_sync_frame, Action,
    Engine, EngineConfig, EngineError, Event, FrameBody, FrameBudget, FrameError, HostTime,
    Ingestion, LinkId, Output, ParentsRequest, Refusal, ReleasedBytes, RetryLimit,
    DEFAULT_SYNC_FRAMES_PER_TICK, DEFAULT_SYNC_MESSAGES_PER_TICK, DEFAULT_SYNC_PERIOD,
    DEFAULT_SYNC_REFILL, DEFAULT_SYNC_REQUESTS_PER_TICK,
};
use mx_ports::{
    AllowAll, Frame, LocalWrite, Outgoing, ReconcileError, ReconcileStep, Reconciler, Scheduler,
    Signer, Store, StoreError, SyncMessage,
};
use mx_sched::{LinkScheduler, TYPE_COMPOSITE, TYPE_ENVELOPE, TYPE_NAME_HINT, TYPE_SYNC};
use mx_store_mem::MemStore;
use mx_sync::{is_request, message_priority, NaiveHeads, NaiveIds, RangeReconciler};

use crate::support::{
    enrolment_op, host, name, obs_at, open_link_at, registry_enrolling, sealed, set, signer,
    state_at, stored_ops, verified, Observer, ADMIN_SEED, REFERENCE_HLC,
};

type Node<R> =
    Engine<MemStore, Ed25519Signer, AllowAll, LinkScheduler, mx_custody::StaticPolicy, R>;

const LINK: LinkId = LinkId(4);
const A_SEED: [u8; 32] = [0x11; 32];
const B_SEED: [u8; 32] = [0x22; 32];
const FIRST: &str = "/t1/c42/state/track/7f3a";
const SECOND: &str = "/t1/c42/state/track/7f3b";
const ENTITY_PREFIX: &str = "/t1/c42/state/track/";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
/// Durée de remplissage complet des seaux par défaut.
const REFILL: u64 = DEFAULT_SYNC_REFILL.0;

fn key(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn id_of(seed: [u8; 32]) -> NodeId {
    NodeId(key(seed).0)
}

fn node<R: Reconciler>(seed: [u8; 32], reconciler: R) -> Node<R> {
    node_with(seed, reconciler, EngineConfig::default())
}

fn node_with<R: Reconciler>(seed: [u8; 32], reconciler: R, config: EngineConfig) -> Node<R> {
    let registry = registry_enrolling(&[key(A_SEED), key(B_SEED)]);
    node_in(registry, seed, reconciler, config)
}

fn node_in<R: Reconciler>(
    registry: mx_registry::Registry,
    seed: [u8; 32],
    reconciler: R,
    config: EngineConfig,
) -> Node<R> {
    Engine::with_access(
        MemStore::new(),
        signer(seed),
        registry,
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
    .with_reconciler(reconciler)
}

fn at(millis: u64) -> UnixMillis {
    UnixMillis(NOW.0 + millis)
}

fn sends(output: &Output) -> Vec<Frame> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame.clone()),
            _ => None,
        })
        .collect()
}

fn items(frame: &Frame) -> Vec<FrameBody> {
    match decode_frame(frame).expect("trame valide") {
        FrameBody::Composite(items) => items,
        body => vec![body],
    }
}

fn write<R: Reconciler>(
    engine: &mut Node<R>,
    entity: &str,
    priority: Priority,
    payload: u8,
    now: UnixMillis,
) -> Output {
    write_bytes(engine, entity, priority, &[payload], now)
}

fn write_bytes<R: Reconciler>(
    engine: &mut Node<R>,
    entity: &str,
    priority: Priority,
    payload: &[u8],
    now: UnixMillis,
) -> Output {
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority,
                payload: set(payload),
            },
            now: host(now),
        })
        .expect("écriture locale");
    // Une écriture ne republie pas le journal : au mutant qui le ferait à chaque événement, les
    // tests à milliers d'entités échouent ici au lieu de durer.
    let published = output
        .actions
        .iter()
        .filter(|action| matches!(action, Action::Publish(_)));
    assert!(published.count() <= 1, "{entity} : {:?}", output.actions);
    output
}

fn tick<R: Reconciler>(engine: &mut Node<R>, now: UnixMillis) -> Output {
    engine.handle(Event::Tick { now: host(now) }).expect("Tick")
}

fn ids<R: Reconciler>(engine: &Node<R>) -> BTreeSet<OpId> {
    stored_ops(engine.store())
        .iter()
        .map(mx_core::VerifiedOp::id)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    A,
    B,
}

type Transcript = Vec<(Side, Frame)>;

fn exchange<RA: Reconciler, RB: Reconciler>(
    a: &mut Node<RA>,
    b: &mut Node<RB>,
    mut from_a: Vec<Frame>,
    mut from_b: Vec<Frame>,
    now: UnixMillis,
) -> Transcript {
    let mut log = Vec::new();
    for _ in 0..200 {
        if from_a.is_empty() && from_b.is_empty() {
            return log;
        }
        let (mut next_a, mut next_b) = (Vec::new(), Vec::new());
        for frame in from_a {
            let len = frame.bytes.len();
            log.push((Side::A, frame.clone()));
            let ready = a
                .handle(Event::LinkReady {
                    link: LINK,
                    bytes: ReleasedBytes(len),
                    now: host(now),
                })
                .expect("LinkReady de A");
            next_a.extend(sends(&ready));
            let output = b
                .handle(Event::FrameReceived {
                    from: LINK,
                    peer: id_of(A_SEED),
                    frame,
                    now: host(now),
                })
                .expect("réception par B");
            next_b.extend(sends(&output));
        }
        for frame in from_b {
            let len = frame.bytes.len();
            log.push((Side::B, frame.clone()));
            let ready = b
                .handle(Event::LinkReady {
                    link: LINK,
                    bytes: ReleasedBytes(len),
                    now: host(now),
                })
                .expect("LinkReady de B");
            next_b.extend(sends(&ready));
            let output = a
                .handle(Event::FrameReceived {
                    from: LINK,
                    peer: id_of(B_SEED),
                    frame,
                    now: host(now),
                })
                .expect("réception par A");
            next_a.extend(sends(&output));
        }
        from_a = next_a;
        from_b = next_b;
    }
    panic!("la réconciliation ne se termine pas");
}

fn link_up<RA: Reconciler, RB: Reconciler>(
    a: &mut Node<RA>,
    b: &mut Node<RB>,
    now: UnixMillis,
) -> Transcript {
    let up = |engine: &mut dyn FnMut(Event) -> Output| {
        sends(&engine(Event::LinkUp {
            link: LINK,
            now: host(now),
        }))
    };
    let from_a = up(&mut |event| a.handle(event).expect("LinkUp de A"));
    let from_b = up(&mut |event| b.handle(event).expect("LinkUp de B"));
    exchange(a, b, from_a, from_b, now)
}

fn tick_both<RA: Reconciler, RB: Reconciler>(
    a: &mut Node<RA>,
    b: &mut Node<RB>,
    now: UnixMillis,
) -> Transcript {
    let from_a = sends(&tick(a, now));
    let from_b = sends(&tick(b, now));
    exchange(a, b, from_a, from_b, now)
}

fn disjoint_writes<RA: Reconciler, RB: Reconciler>(a: &mut Node<RA>, b: &mut Node<RB>) {
    write(a, FIRST, Priority::Flash, 1, NOW);
    write(a, FIRST, Priority::Flash, 2, NOW);
    write(b, SECOND, Priority::Routine, 3, NOW);
}

#[test]
fn two_nodes_written_apart_converge_through_range_reconciliation_after_link_up() {
    let mut a = node(A_SEED, RangeReconciler::default());
    let mut b = node(B_SEED, RangeReconciler::default());
    disjoint_writes(&mut a, &mut b);
    assert_ne!(ids(&a), ids(&b));

    link_up(&mut a, &mut b, NOW);

    assert_eq!(ids(&a).len(), 3);
    assert_eq!(ids(&a), ids(&b));
}

#[test]
fn the_injected_naive_reconciler_converges_the_same_nodes() {
    let mut a = node(A_SEED, NaiveIds::new(4));
    let mut b = node(B_SEED, NaiveIds::new(4));
    disjoint_writes(&mut a, &mut b);

    link_up(&mut a, &mut b, NOW);

    assert_eq!(ids(&a).len(), 3);
    assert_eq!(ids(&a), ids(&b));
}

#[test]
fn a_last_write_lost_without_descendant_is_recovered_by_the_periodic_reconciliation() {
    let mut a = node(A_SEED, RangeReconciler::default());
    let mut b = node(B_SEED, RangeReconciler::default());
    write(&mut a, FIRST, Priority::Flash, 1, NOW);
    link_up(&mut a, &mut b, NOW);
    assert_eq!(ids(&a), ids(&b));

    let written = a
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(FIRST),
                priority: Priority::Flash,
                payload: set(&[2]),
            },
            now: host(at(1)),
        })
        .expect("écriture Flash");
    let lost = sends(&written);
    assert!(!lost.is_empty(), "la trame de l'écriture part et se perd");
    assert_ne!(ids(&a), ids(&b));
    let early = tick_both(&mut a, &mut b, at(DEFAULT_SYNC_PERIOD.0 - 1));
    assert!(
        early.is_empty(),
        "aucune réconciliation avant la période : {early:?}"
    );
    assert_ne!(ids(&a), ids(&b));

    tick_both(&mut a, &mut b, at(DEFAULT_SYNC_PERIOD.0));

    assert_eq!(ids(&a).len(), 2);
    assert_eq!(ids(&a), ids(&b));
}

#[test]
fn the_flash_pass_runs_before_the_routine_one() {
    let mut a = node(A_SEED, RangeReconciler::default());
    let mut b = node(B_SEED, RangeReconciler::default());
    write(&mut a, SECOND, Priority::Routine, 1, NOW);
    write(&mut a, FIRST, Priority::Flash, 2, NOW);

    let transcript = link_up(&mut a, &mut b, NOW);

    let order: Vec<Priority> = transcript
        .iter()
        .filter(|(side, _)| *side == Side::A)
        .flat_map(|(_, frame)| items(frame))
        .filter_map(|body| match body {
            FrameBody::Sync(message) => Some(message_priority(&message).expect("canonique")),
            _ => None,
        })
        .collect();
    assert_eq!(order.first(), Some(&Priority::Flash));
    let first_rest = order.iter().position(|p| *p != Priority::Flash);
    assert!(first_rest.is_some(), "la passe suivante existe : {order:?}");
    let flash_after_rest = order
        .iter()
        .skip(first_rest.unwrap_or(0))
        .any(|p| *p == Priority::Flash);
    assert!(
        !flash_after_rest,
        "aucune passe Flash après le reste : {order:?}"
    );
    assert_eq!(ids(&a), ids(&b));
}

#[derive(Debug, Default)]
struct Probe {
    initiated: Vec<NodeId>,
    handled: Vec<NodeId>,
    closed: Vec<NodeId>,
}

#[derive(Clone)]
struct Handles {
    probe: Rc<RefCell<Probe>>,
    inner: Rc<RefCell<RangeReconciler>>,
    scripted: Rc<RefCell<Option<Result<ReconcileStep, ReconcileError>>>>,
}

#[derive(Debug)]
struct Spy {
    probe: Rc<RefCell<Probe>>,
    inner: Rc<RefCell<RangeReconciler>>,
    scripted: Rc<RefCell<Option<Result<ReconcileStep, ReconcileError>>>>,
}

fn spy() -> (Spy, Handles) {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let inner = Rc::new(RefCell::new(RangeReconciler::default()));
    let scripted = Rc::new(RefCell::new(None));
    let handles = Handles {
        probe: probe.clone(),
        inner: inner.clone(),
        scripted: scripted.clone(),
    };
    (
        Spy {
            probe,
            inner,
            scripted,
        },
        handles,
    )
}

impl Reconciler for Spy {
    fn initiate(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        budget_bytes: usize,
    ) -> Result<SyncMessage, StoreError> {
        self.probe.borrow_mut().initiated.push(*peer);
        self.inner.borrow_mut().initiate(store, peer, budget_bytes)
    }

    fn handle(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        msg: &SyncMessage,
        budget_bytes: usize,
    ) -> Result<ReconcileStep, ReconcileError> {
        self.probe.borrow_mut().handled.push(*peer);
        match self.scripted.borrow().clone() {
            Some(step) => step,
            None => self
                .inner
                .borrow_mut()
                .handle(store, peer, msg, budget_bytes),
        }
    }

    fn close_sessions(&mut self, peer: &NodeId) {
        self.probe.borrow_mut().closed.push(*peer);
        self.inner.borrow_mut().close_sessions(peer);
    }
}

fn script(handles: &Handles, step: Result<ReconcileStep, ReconcileError>) {
    *handles.scripted.borrow_mut() = Some(step);
}

fn peer_message(pass: Priority) -> SyncMessage {
    let mut initiator = RangeReconciler::default();
    let mut responder = RangeReconciler::default();
    let (store, other) = (MemStore::new(), id_of(B_SEED));
    let mut message = initiator.initiate(&store, &other, 400).expect("ouverture");
    for _ in 0..4 {
        if message_priority(&message).expect("canonique") == pass {
            return message;
        }
        let reply = responder
            .handle(&store, &id_of(A_SEED), &message, 400)
            .expect("réponse")
            .reply
            .expect("réponse du répondeur");
        message = initiator
            .handle(&store, &other, &reply, 400)
            .expect("suite")
            .reply
            .expect("passe suivante");
    }
    panic!("aucun message de la passe {pass:?}");
}

fn sync_frame(message: &SyncMessage) -> Frame {
    encode_sync_frame(message, 400).expect("tient")
}

fn receive<R: Reconciler>(
    engine: &mut Node<R>,
    frame: Frame,
    now: UnixMillis,
) -> Result<Output, EngineError> {
    receive_from(engine, LINK, id_of(B_SEED), frame, now)
}

fn receive_from<R: Reconciler>(
    engine: &mut Node<R>,
    link: LinkId,
    peer: NodeId,
    frame: Frame,
    now: UnixMillis,
) -> Result<Output, EngineError> {
    engine.handle(Event::FrameReceived {
        from: link,
        peer,
        frame,
        now: host(now),
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Item {
    Op(u8),
    Sync(SyncMessage),
    Request(Vec<ParentPrefix>),
}

fn sent<R: Reconciler>(engine: &Node<R>, output: &Output) -> Vec<Item> {
    sent_named(engine, output, vec![name(FIRST), name(SECOND)])
}

/// Comme [`sent`], pour des trames qui désignent aussi d'autres entités par leur nom court.
fn sent_named<R: Reconciler>(
    engine: &Node<R>,
    output: &Output,
    names: Vec<mx_core::EntityName>,
) -> Vec<Item> {
    let observer = Observer {
        keys: vec![key(A_SEED), key(B_SEED)],
        names,
        store: engine.store(),
    };
    let tag = |op: &Operation| Item::Op(op.payload().last().copied().unwrap_or(0));
    sends(output)
        .iter()
        .flat_map(items)
        .map(|body| match body {
            FrameBody::Envelope(envelope) => tag(open(envelope).expect("signature").op()),
            FrameBody::CompressedUnit(unit) => {
                tag(open_compressed(&unit, &observer).expect("résolvable").op())
            }
            FrameBody::Sync(message) => Item::Sync(message),
            FrameBody::ParentsRequest(request) => Item::Request(request.prefixes().to_vec()),
            other => panic!("trame inattendue : {other:?}"),
        })
        .collect()
}

fn written_id(output: &Output) -> OpId {
    let [Ingestion::Inserted(id)] = output.ingestions.as_slice() else {
        panic!("écriture locale insérée attendue, obtenu {output:?}");
    };
    *id
}

#[test]
fn the_reply_and_the_operations_to_send_leave_by_priority() {
    let (reconciler, handles) = spy();
    let mut engine = node(A_SEED, reconciler);
    let routine = written_id(&write(&mut engine, SECOND, Priority::Routine, 1, NOW));
    let flash = written_id(&write(&mut engine, FIRST, Priority::Flash, 2, NOW));
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    let reply = peer_message(Priority::Immediate);
    script(
        &handles,
        Ok(ReconcileStep {
            reply: Some(reply.clone()),
            to_send: vec![routine, flash],
            to_request: Vec::new(),
        }),
    );

    let output = receive(&mut engine, sync_frame(&peer_message(Priority::Flash)), NOW).expect("ok");

    assert_eq!(
        sent(&engine, &output),
        vec![Item::Op(2), Item::Sync(reply), Item::Op(1)],
        "Flash, réponse Immediate, puis Routine"
    );
}

fn step(to_send: Vec<OpId>, to_request: Vec<OpId>) -> ReconcileStep {
    ReconcileStep {
        reply: None,
        to_send,
        to_request,
    }
}

fn flash_message() -> Frame {
    sync_frame(&peer_message(Priority::Flash))
}

#[test]
fn the_operations_to_send_leave_in_causal_order() {
    let (reconciler, handles) = spy();
    let mut engine = node(A_SEED, reconciler);
    let parent = written_id(&write(&mut engine, FIRST, Priority::Flash, 1, NOW));
    let child = written_id(&write(&mut engine, FIRST, Priority::Flash, 2, NOW));
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(step(vec![child, parent], Vec::new())));

    let output = receive(&mut engine, flash_message(), NOW).expect("ok");

    assert_eq!(sent(&engine, &output), vec![Item::Op(1), Item::Op(2)]);
}

#[test]
fn the_missing_operations_are_requested_by_groups_at_the_priority_of_the_pass() {
    let (reconciler, handles) = spy();
    let mut engine = node(A_SEED, reconciler);
    let routine = written_id(&write(&mut engine, SECOND, Priority::Routine, 1, NOW));
    let immediate = written_id(&write(&mut engine, FIRST, Priority::Immediate, 3, NOW));
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    let missing: Vec<OpId> = (1..=10).map(|byte| OpId([byte; 32])).collect();
    let prefixes = |ids: &[OpId]| ids.iter().map(OpId::prefix).collect::<Vec<_>>();

    script(&handles, Ok(step(vec![routine], missing.clone())));
    let flash = receive(&mut engine, flash_message(), NOW).expect("ok");
    assert_eq!(
        sent(&engine, &flash),
        vec![
            Item::Request(prefixes(&missing[..8])),
            Item::Request(prefixes(&missing[8..])),
            Item::Op(1)
        ],
        "la passe Flash demande avant d'envoyer du Routine"
    );

    script(&handles, Ok(step(vec![immediate], missing[..2].to_vec())));
    let rest = receive(
        &mut engine,
        sync_frame(&peer_message(Priority::Immediate)),
        NOW,
    )
    .expect("ok");
    assert_eq!(
        sent(&engine, &rest),
        vec![Item::Op(3), Item::Request(prefixes(&missing[..2]))],
        "la demande de la passe Immediate suit l'envoi Immediate"
    );
}

#[test]
fn an_operation_over_the_link_budget_and_its_descendants_are_not_sent_on_that_link() {
    let (reconciler, handles) = spy();
    let mut engine = node(A_SEED, reconciler);
    engine.set_link_frame_budget(LINK, FrameBudget(1_200));
    let big = written_id(&write_bytes(
        &mut engine,
        FIRST,
        Priority::Flash,
        &[7; 400],
        NOW,
    ));
    let child = written_id(&write(&mut engine, FIRST, Priority::Flash, 5, NOW));
    let small = written_id(&write(&mut engine, SECOND, Priority::Flash, 9, NOW));
    engine.set_link_frame_budget(LINK, FrameBudget(240));
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(step(vec![big, child, small], Vec::new())));

    let first = receive(&mut engine, flash_message(), NOW).expect("ok");
    assert_eq!(sent(&engine, &first), vec![Item::Op(9)]);

    script(&handles, Ok(step(vec![child], Vec::new())));
    let later = receive(&mut engine, flash_message(), NOW).expect("ok");
    assert_eq!(sent(&engine, &later), vec![], "le parent reste trop gros");
}

#[test]
fn a_reconciler_that_finds_the_message_unreadable_refuses_the_frame() {
    let (reconciler, handles) = spy();
    let mut engine = node(A_SEED, reconciler);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Err(ReconcileError::Malformed));

    let output = receive(&mut engine, flash_message(), NOW).expect("ok");

    assert_eq!(
        output.ingestions,
        vec![Ingestion::Refused(Refusal::Frame(
            FrameError::MalformedSync
        ))]
    );
}

#[test]
fn a_store_failure_during_reconciliation_is_an_engine_error() {
    let (reconciler, handles) = spy();
    let mut engine = node(A_SEED, reconciler);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Err(ReconcileError::Store(StoreError::Corrupted)));

    let error = receive(&mut engine, flash_message(), NOW).expect_err("panne");

    assert_eq!(error, EngineError::Store(StoreError::Corrupted));
}

#[test]
fn a_link_handles_at_most_the_burst_of_reconciliation_messages_until_it_refills() {
    let (reconciler, handles) = spy();
    let mut config = EngineConfig::default();
    config.sync_messages_per_tick = NonZeroUsize::new(3).expect("non nul");
    let mut engine = node_with(A_SEED, reconciler, config);
    let other = LinkId(5);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    open_link_at(&mut engine, other, id_of(B_SEED), NOW);
    script(&handles, Ok(ReconcileStep::default()));
    let handled = || handles.probe.borrow().handled.len();

    for _ in 0..3 {
        receive(&mut engine, flash_message(), NOW).expect("ok");
    }
    assert_eq!(handled(), 3, "rafale");

    for _ in 0..3 {
        receive_from(&mut engine, other, id_of(B_SEED), flash_message(), NOW).expect("ok");
    }
    assert_eq!(handled(), 6, "chaque lien a son seau");

    tick(&mut engine, at(REFILL));
    for _ in 0..3 {
        receive(&mut engine, flash_message(), at(REFILL)).expect("ok");
    }
    assert_eq!(handled(), 9, "le seau s'est rempli");
}

fn capped_engine(cap: usize) -> (Node<Spy>, Handles) {
    let (reconciler, handles) = spy();
    let mut config = EngineConfig::default();
    config.sync_messages_per_tick = NonZeroUsize::new(cap).expect("non nul");
    let mut engine = node_with(A_SEED, reconciler, config);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(ReconcileStep::default()));
    (engine, handles)
}

#[test]
fn the_messages_over_the_work_cap_wait_for_the_next_token() {
    let (mut engine, handles) = capped_engine(3);
    let handled = || handles.probe.borrow().handled.len();

    for _ in 0..6 {
        receive(&mut engine, flash_message(), NOW).expect("ok");
    }
    assert_eq!(handled(), 3, "rafale");
    assert_eq!(
        engine.next_deadline(),
        Some(at(REFILL.div_ceil(3))),
        "au prochain jeton"
    );

    tick(&mut engine, at(REFILL));
    assert_eq!(handled(), 6, "la file est traitée par le Tick");
    assert_ne!(engine.next_deadline(), Some(at(REFILL)), "la file est vide");
    tick(&mut engine, at(2 * REFILL));
    assert_eq!(handled(), 6);
}

#[test]
fn a_peer_flooding_the_link_does_not_grow_the_queue_past_the_work_cap() {
    let (mut engine, handles) = capped_engine(3);
    let handled = || handles.probe.borrow().handled.len();

    for _ in 0..7 {
        receive(&mut engine, flash_message(), NOW).expect("ok");
    }
    tick(&mut engine, at(REFILL));
    assert_eq!(handled(), 6, "le septième message est écarté, sans réponse");
    tick(&mut engine, at(2 * REFILL));
    tick(&mut engine, at(3 * REFILL));
    assert_eq!(handled(), 6);
    assert_ne!(engine.next_deadline(), Some(at(3 * REFILL)));
}

#[test]
fn the_waiting_messages_are_dropped_when_the_link_goes_down() {
    let (mut engine, handles) = capped_engine(2);
    for _ in 0..4 {
        receive(&mut engine, flash_message(), NOW).expect("ok");
    }
    assert_eq!(engine.next_deadline(), Some(at(REFILL / 2)));

    link_down(&mut engine, LINK);

    assert_eq!(engine.next_deadline(), None);
    tick(&mut engine, at(REFILL));
    assert_eq!(handles.probe.borrow().handled.len(), 2);
}

fn link_down<R: Reconciler>(engine: &mut Node<R>, link: LinkId) {
    engine.handle(Event::LinkDown { link }).expect("LinkDown");
}

#[test]
fn the_sessions_of_a_peer_close_when_its_last_link_goes_down() {
    let (reconciler, handles) = spy();
    let mut engine = node(A_SEED, reconciler);
    let other = LinkId(5);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    open_link_at(&mut engine, other, id_of(B_SEED), NOW);

    link_down(&mut engine, LinkId(99));
    assert_eq!(handles.probe.borrow().closed, vec![], "lien inconnu");
    link_down(&mut engine, LINK);
    assert_eq!(handles.probe.borrow().closed, vec![], "il reste un lien");
    link_down(&mut engine, other);
    assert_eq!(handles.probe.borrow().closed, vec![id_of(B_SEED)]);
}

#[test]
fn a_link_down_in_the_middle_of_a_session_closes_it_and_the_reconnection_converges() {
    let (reconciler, handles) = spy();
    let mut a = node(A_SEED, reconciler);
    let mut b = node(B_SEED, RangeReconciler::default());
    write(&mut a, FIRST, Priority::Flash, 1, NOW);
    write(&mut b, SECOND, Priority::Routine, 2, NOW);
    let up = |engine: &mut dyn FnMut(Event) -> Output| {
        sends(&engine(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        }))
    };
    let from_a = up(&mut |event| a.handle(event).expect("LinkUp de A"));
    let from_b = up(&mut |event| b.handle(event).expect("LinkUp de B"));
    let started = receive(&mut a, from_b[0].clone(), NOW).expect("empreinte de B");
    assert!(!sends(&started).is_empty(), "A ouvre une session");
    assert_eq!(handles.inner.borrow().open_sessions(), 1);
    drop(from_a);

    link_down(&mut a, LINK);
    link_down(&mut b, LINK);
    assert_eq!(handles.inner.borrow().open_sessions(), 0);
    assert_ne!(ids(&a), ids(&b));

    link_up(&mut a, &mut b, at(1));

    assert_eq!(ids(&a).len(), 2);
    assert_eq!(ids(&a), ids(&b));
}

#[test]
fn a_second_link_up_restarts_the_reconciliation_of_the_link() {
    let (reconciler, handles) = spy();
    let mut engine = node(A_SEED, reconciler);

    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    open_link_at(&mut engine, LINK, id_of(B_SEED), at(1));

    assert_eq!(handles.probe.borrow().initiated.len(), 2);
}

fn periodic(period: Millis) -> EngineConfig {
    let mut config = EngineConfig::default();
    config.sync_period = period;
    config
}

fn initiated(handles: &Handles) -> usize {
    handles.probe.borrow().initiated.len()
}

#[test]
fn the_defaults_and_the_class_0_profile_set_the_period_and_the_work_cap() {
    let default = EngineConfig::default();
    assert_eq!(default.sync_period, Millis(30_000));
    assert_eq!(default.sync_messages_per_tick.get(), 16);
    assert_eq!(DEFAULT_SYNC_PERIOD, Millis(30_000));
    assert_eq!(DEFAULT_SYNC_MESSAGES_PER_TICK.get(), 16);
    assert_eq!(default.sync_frames_per_tick, DEFAULT_SYNC_FRAMES_PER_TICK);
    assert_eq!(DEFAULT_SYNC_FRAMES_PER_TICK.get(), 64);
    assert_eq!(
        default.sync_requests_per_tick,
        DEFAULT_SYNC_REQUESTS_PER_TICK
    );
    assert_eq!(DEFAULT_SYNC_REQUESTS_PER_TICK.get(), 64);
    let class_0 = EngineConfig::class_0();
    assert_eq!(class_0.sync_period, Millis(120_000));
    assert_eq!(class_0.sync_messages_per_tick.get(), 4);
    assert_eq!(class_0.sync_frames_per_tick.get(), 16);
    assert_eq!(class_0.sync_requests_per_tick.get(), 16);
}

#[test]
fn each_period_opens_one_reconciliation_per_link_at_the_next_tick() {
    let (reconciler, handles) = spy();
    let mut engine = node_with(A_SEED, reconciler, periodic(Millis(1_000)));
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    assert_eq!(initiated(&handles), 1, "à l'ouverture du lien");
    assert_eq!(
        engine.next_deadline(),
        None,
        "la période n'est pas une échéance"
    );

    open_link_at(&mut engine, LinkId(5), id_of(B_SEED), at(400));
    assert_eq!(initiated(&handles), 2);

    tick(&mut engine, at(999));
    assert_eq!(initiated(&handles), 2, "pas avant la période");
    tick(&mut engine, at(1_000));
    assert_eq!(initiated(&handles), 3, "seul le premier lien est échu");
    tick(&mut engine, at(1_399));
    assert_eq!(initiated(&handles), 3);
    tick(&mut engine, at(1_400));
    assert_eq!(initiated(&handles), 4);
    tick(&mut engine, at(1_400));
    assert_eq!(initiated(&handles), 4, "une fois par période");
}

#[test]
fn the_reconciliation_waits_for_the_peer_fingerprint_and_the_registry_sync() {
    let (reconciler, handles) = spy();
    let mut config = EngineConfig::default();
    config.parents_answer_capacity = NonZeroUsize::new(1).expect("non nul");
    let mut a = node_in(registry_enrolling(&[]), A_SEED, reconciler, config);
    let mut b = node_in(
        registry_enrolling(&[]),
        B_SEED,
        RangeReconciler::default(),
        EngineConfig::default(),
    );
    let author = key(A_SEED);
    for (target, hlc) in [
        (author, 1_000),
        (key(B_SEED), 1_001),
        (PublicKey([3; 32]), 1_002),
    ] {
        let frame = encode_envelope_frame(&sealed(&enrolment_op(&target, hlc), ADMIN_SEED), 400)
            .expect("tient");
        receive_from(&mut a, LinkId(9), NodeId([0; 32]), frame, NOW).expect("enrôlement");
    }
    let up = |engine: &mut dyn FnMut(Event) -> Output| {
        sends(&engine(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        }))
    };
    let a_fingerprint = up(&mut |event| a.handle(event).expect("LinkUp de A"));
    let b_fingerprint = up(&mut |event| b.handle(event).expect("LinkUp de B"));
    assert_ne!(a_fingerprint, b_fingerprint, "registres différents");

    tick(&mut a, at(1));
    assert_eq!(initiated(&handles), 0, "avant l'empreinte du voisin");

    let mut kinds = Vec::new();
    let released = receive(&mut a, b_fingerprint[0].clone(), at(2)).expect("empreinte de B");
    kinds.extend(frame_kinds(&released));
    for step in 3..20 {
        if initiated(&handles) > 0 {
            break;
        }
        kinds.extend(frame_kinds(&tick(&mut a, at(step))));
    }
    kinds.extend(frame_kinds(&tick(&mut a, at(20))));

    assert_eq!(initiated(&handles), 1);
    let first_sync = kinds.iter().position(|kind| *kind == Kind::Sync);
    let registry_ops = kinds
        .iter()
        .filter(|kind| **kind == Kind::Operation)
        .count();
    assert_eq!(registry_ops, 3, "les trois enrôlements partent : {kinds:?}");
    assert!(
        first_sync.is_some_and(|at| at >= 3),
        "la réconciliation suit la synchronisation du registre : {kinds:?}"
    );
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Operation,
    Sync,
    Other,
}

fn frame_kinds(output: &Output) -> Vec<Kind> {
    sends(output)
        .iter()
        .flat_map(items)
        .map(|body| match body {
            FrameBody::Envelope(_)
            | FrameBody::CompressedUnit(_)
            | FrameBody::CompressedBatch(_)
            | FrameBody::CompressedProof(_) => Kind::Operation,
            FrameBody::Sync(_) => Kind::Sync,
            _ => Kind::Other,
        })
        .collect()
}

#[test]
fn a_peer_learned_after_the_release_starts_the_reconciliation_on_its_first_frame() {
    let (reconciler, handles) = spy();
    let mut config = EngineConfig::default();
    config.parents_retry_limit = RetryLimit(1);
    config.parents_retry_delay = Millis(100);
    let mut engine = node_with(A_SEED, reconciler, config);
    engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    for step in 1..=5 {
        tick(&mut engine, at(step * 100));
    }
    assert_eq!(initiated(&handles), 0, "voisin inconnu");

    let fingerprint = sends(
        &engine
            .handle(Event::LinkUp {
                link: LinkId(7),
                now: host(at(600)),
            })
            .expect("LinkUp"),
    );
    receive(&mut engine, fingerprint[0].clone(), at(601)).expect("trame du voisin");

    assert_eq!(initiated(&handles), 1);
}

#[test]
fn a_link_down_and_up_inside_a_window_gives_the_link_a_fresh_work_cap() {
    let (reconciler, handles) = spy();
    let mut config = EngineConfig::default();
    config.sync_messages_per_tick = NonZeroUsize::new(2).expect("non nul");
    let mut engine = node_with(A_SEED, reconciler, config);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(ReconcileStep::default()));
    for _ in 0..3 {
        receive(&mut engine, flash_message(), NOW).expect("ok");
    }
    assert_eq!(handles.probe.borrow().handled.len(), 2);

    link_down(&mut engine, LINK);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    receive(&mut engine, flash_message(), NOW).expect("ok");

    assert_eq!(handles.probe.borrow().handled.len(), 3);
}

#[test]
fn without_reconciliation_nothing_is_opened_and_what_arrives_is_ignored() {
    let (reconciler, handles) = spy();
    let mut config = EngineConfig::default();
    config.reconcile = false;
    let mut engine = node_with(A_SEED, reconciler, config);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);

    let output = receive(&mut engine, flash_message(), NOW).expect("ok");
    tick(&mut engine, at(DEFAULT_SYNC_PERIOD.0));

    assert_eq!(output, Output::default());
    assert_eq!(initiated(&handles), 0);
    assert_eq!(handles.probe.borrow().handled.len(), 0);
}

const X_SEED: [u8; 32] = [0x33; 32];
const OBS: &str = "/t1/c42/obs/track/7f3a";

fn spaced(base: u64, max: u64) -> EngineConfig {
    let mut config = periodic(Millis(base));
    config.sync_period_max = Millis(max);
    config
}

fn ghost() -> OpId {
    let mut other = node(B_SEED, RangeReconciler::default());
    written_id(&write(&mut other, FIRST, Priority::Flash, 99, NOW))
}

/// Instants (en millisecondes après `NOW`) où une réconciliation s'ouvre, un `Tick` toutes les
/// 500 ms jusqu'à `until` ; si `answer`, le pair répond après chaque `Tick`.
fn openings(
    engine: &mut Node<Spy>,
    handles: &Handles,
    from: u64,
    until: u64,
    answer: bool,
) -> Vec<u64> {
    let mut opened = Vec::new();
    for t in (from..=until).step_by(500) {
        let before = initiated(handles);
        let out = tick(engine, at(t));
        let sent_len: usize = sends(&out).iter().map(|frame| frame.bytes.len()).sum();
        if sent_len > 0 {
            let _ = engine
                .handle(Event::LinkReady {
                    link: LINK,
                    bytes: ReleasedBytes(sent_len),
                    now: host(at(t)),
                })
                .expect("LinkReady");
        }
        if initiated(handles) > before {
            opened.push(t);
        }
        if answer {
            let reply_out = receive(engine, flash_message(), at(t)).expect("réponse du pair");
            let reply_len: usize = sends(&reply_out)
                .iter()
                .map(|frame| frame.bytes.len())
                .sum();
            if reply_len > 0 {
                let _ = engine
                    .handle(Event::LinkReady {
                        link: LINK,
                        bytes: ReleasedBytes(reply_len),
                        now: host(at(t)),
                    })
                    .expect("LinkReady");
            }
        }
    }
    opened
}

fn spaced_engine(step: ReconcileStep) -> (Node<Spy>, Handles) {
    let (reconciler, handles) = spy();
    let mut engine = node_with(A_SEED, reconciler, spaced(1_000, 4_000));
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(step));
    receive(&mut engine, flash_message(), NOW).expect("réponse du pair");
    (engine, handles)
}

#[test]
fn a_finished_session_that_sends_nothing_useful_doubles_the_period_up_to_the_cap() {
    let (mut engine, handles) = spaced_engine(step(vec![ghost()], Vec::new()));

    let opened = openings(&mut engine, &handles, 0, 16_000, true);

    assert_eq!(opened, vec![1_000, 3_000, 7_000, 11_000, 15_000]);
}

#[test]
fn a_finished_session_that_only_requests_missing_operations_is_vain_too() {
    let (mut engine, handles) = spaced_engine(step(Vec::new(), vec![ghost()]));

    let opened = openings(&mut engine, &handles, 0, 8_000, true);

    assert_eq!(opened, vec![1_000, 3_000, 7_000]);
}

#[test]
fn an_interrupted_session_does_not_lengthen_the_period() {
    let (reconciler, handles) = spy();
    let mut engine = node_with(A_SEED, reconciler, spaced(1_000, 4_000));
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);

    let opened = openings(&mut engine, &handles, 0, 4_000, false);

    assert_eq!(opened, vec![1_000, 2_000, 3_000, 4_000]);
}

#[test]
fn a_finished_session_between_equal_sets_does_not_lengthen_the_period() {
    let (mut engine, handles) = spaced_engine(step(Vec::new(), Vec::new()));

    let opened = openings(&mut engine, &handles, 0, 3_000, true);

    assert_eq!(opened, vec![1_000, 2_000, 3_000]);
}

#[test]
fn a_finished_session_that_sends_an_operation_does_not_lengthen_the_period() {
    let (reconciler, handles) = spy();
    let mut engine = node_with(A_SEED, reconciler, spaced(1_000, 4_000));
    let held = written_id(&write(&mut engine, FIRST, Priority::Flash, 1, NOW));
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(step(vec![held], Vec::new())));
    let output = receive(&mut engine, flash_message(), NOW).expect("réponse du pair");
    assert_eq!(sent(&engine, &output), vec![Item::Op(1)]);

    let opened = openings(&mut engine, &handles, 0, 3_000, true);

    assert_eq!(opened, vec![1_000, 2_000, 3_000]);
}

#[test]
fn a_period_cap_below_the_base_period_leaves_the_period_unchanged() {
    let (reconciler, handles) = spy();
    let mut engine = node_with(A_SEED, reconciler, spaced(1_000, 500));
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(step(vec![ghost()], Vec::new())));
    receive(&mut engine, flash_message(), NOW).expect("réponse du pair");

    let opened = openings(&mut engine, &handles, 0, 3_000, true);

    assert_eq!(opened, vec![1_000, 2_000, 3_000]);
}

#[test]
fn the_period_returns_to_its_base_when_the_link_comes_up_again() {
    let (mut engine, handles) = spaced_engine(step(vec![ghost()], Vec::new()));
    assert_eq!(
        openings(&mut engine, &handles, 0, 3_000, true),
        vec![1_000, 3_000]
    );

    link_down(&mut engine, LINK);
    open_link_at(&mut engine, LINK, id_of(B_SEED), at(3_100));
    script(&handles, Ok(step(vec![ghost()], Vec::new())));

    assert_eq!(initiated(&handles), 4, "ouverte au LinkUp");
    tick(&mut engine, at(4_099));
    assert_eq!(initiated(&handles), 4);
    tick(&mut engine, at(4_100));
    assert_eq!(initiated(&handles), 5, "période de base après le LinkUp");
}

#[test]
fn a_local_write_returns_every_link_to_the_base_period_and_ends_the_vain_streak() {
    let (mut engine, handles) = spaced_engine(step(vec![ghost()], Vec::new()));
    assert_eq!(
        openings(&mut engine, &handles, 0, 1_000, true),
        vec![1_000],
        "la période double : sans écriture, prochaine ouverture à 3 000"
    );

    write(&mut engine, FIRST, Priority::Flash, 1, at(1_500));

    assert_eq!(
        openings(&mut engine, &handles, 1_500, 4_000, true),
        vec![2_000, 3_000],
        "période de base, et la session en cours n'est pas vaine"
    );
}

#[test]
fn a_received_new_operation_returns_the_period_to_its_base_but_a_known_one_does_not() {
    let (mut engine, handles) = spaced_engine(step(vec![ghost()], Vec::new()));
    assert_eq!(openings(&mut engine, &handles, 0, 1_000, true), vec![1_000]);
    let op = obs_at(B_SEED, OBS, REFERENCE_HLC + 7, vec![1]);
    let frame = encode_envelope_frame(&sealed(&op, B_SEED), 400).expect("tient");

    receive(&mut engine, frame.clone(), at(1_100)).expect("opération nouvelle");
    tick(&mut engine, at(2_000));
    assert_eq!(initiated(&handles), 3, "base : 1 000 + 1 000");

    receive(&mut engine, frame, at(2_100)).expect("opération déjà connue");
    receive(&mut engine, flash_message(), at(2_100)).expect("réponse du pair");
    tick(&mut engine, at(3_000));
    assert_eq!(initiated(&handles), 4);
    tick(&mut engine, at(4_999));
    assert_eq!(
        initiated(&handles),
        4,
        "l'opération connue ne remet rien à la base"
    );
}

/// `a` tient une écriture `state` de X qu'il ne relaie plus, X étant révoqué : ce qu'une
/// révocation n'enlève pas.
fn held_on_one_side(config: &EngineConfig) -> (Node<RangeReconciler>, Node<RangeReconciler>) {
    let keys = [key(A_SEED), key(B_SEED), key(X_SEED)];
    let make = |seed| {
        node_in(
            registry_enrolling(&keys),
            seed,
            RangeReconciler::default(),
            *config,
        )
    };
    let (mut a, mut b) = (make(A_SEED), make(B_SEED));
    let held = state_at(X_SEED, FIRST, REFERENCE_HLC + 100, vec![], set(&[1]));
    let revocation = crate::support::revocation_op(&key(X_SEED), REFERENCE_HLC + 50, 2_000, vec![]);
    let from_x = encode_envelope_frame(&sealed(&held, X_SEED), 400).expect("tient");
    let revoke = encode_envelope_frame(&sealed(&revocation, ADMIN_SEED), 400).expect("tient");
    let other = LinkId(9);
    receive_from(&mut a, other, id_of(X_SEED), from_x, NOW).expect("opération de X");
    for node in [&mut a, &mut b] {
        receive_from(node, other, id_of(ADMIN_SEED), revoke.clone(), NOW).expect("révocation");
    }
    (a, b)
}

fn sync_frames(transcript: &Transcript) -> usize {
    transcript
        .iter()
        .filter(|(_, frame)| {
            items(frame)
                .iter()
                .any(|body| matches!(body, FrameBody::Sync(_)))
        })
        .count()
}

fn sync_traffic_over_an_hour(config: &EngineConfig) -> usize {
    let (mut a, mut b) = held_on_one_side(config);
    let mut frames = sync_frames(&link_up(&mut a, &mut b, NOW));
    for step in 1..=120 {
        frames += sync_frames(&tick_both(&mut a, &mut b, at(step * 30_000)));
    }
    assert_ne!(ids(&a), ids(&b), "l'écart ne peut pas se résorber");
    frames
}

#[test]
fn the_traffic_of_an_operation_held_on_one_side_only_is_bounded_over_an_hour() {
    let mut unspaced = EngineConfig::default();
    unspaced.sync_period_max = unspaced.sync_period;
    let baseline = sync_traffic_over_an_hour(&unspaced);

    let spaced = sync_traffic_over_an_hour(&EngineConfig::default());

    assert!(spaced <= 80, "{spaced} messages en une heure");
    assert!(spaced * 8 < baseline, "{spaced} messages contre {baseline}");
}

#[test]
fn an_operation_left_out_for_lack_of_room_is_sent_by_a_later_reconciliation() {
    let mut a = node(A_SEED, RangeReconciler::default());
    let mut b = node(B_SEED, RangeReconciler::default());
    a.set_link_frame_budget(LINK, FrameBudget(1_200));
    write_bytes(&mut a, FIRST, Priority::Flash, &[7; 400], NOW);
    write(&mut a, SECOND, Priority::Flash, 9, NOW);
    a.set_link_frame_budget(LINK, FrameBudget(240));

    link_up(&mut a, &mut b, NOW);
    assert_eq!(ids(&b).len(), 1, "seule l'opération qui tient est arrivée");
    assert_ne!(ids(&a), ids(&b));

    a.set_link_frame_budget(LINK, FrameBudget(1_200));
    tick_both(&mut a, &mut b, at(DEFAULT_SYNC_PERIOD.0));

    assert_eq!(ids(&a).len(), 2);
    assert_eq!(ids(&a), ids(&b));
}

#[test]
fn a_clock_corrected_to_the_past_does_not_stall_the_sessions_already_scheduled() {
    let (reconciler, handles) = spy();
    let mut engine = node_with(A_SEED, reconciler, periodic(Millis(1_000)));
    open_link_at(&mut engine, LINK, id_of(B_SEED), at(100_000));
    assert_eq!(initiated(&handles), 1);
    let hosted = |unix: u64, after: u64| HostTime::new(at(unix), Millis(at(100_000).0 + after));

    engine.confirm_wall_clock(hosted(0, 500));
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(FIRST),
                priority: Priority::Flash,
                payload: set(&[1]),
            },
            now: hosted(100, 600),
        })
        .expect("écriture");
    engine
        .handle(Event::Tick {
            now: hosted(1_000, 1_500),
        })
        .expect("Tick");

    assert_eq!(
        initiated(&handles),
        2,
        "la session notée dans le futur est échue"
    );
}

fn syncs_of(output: &Output) -> Vec<SyncMessage> {
    sends(output)
        .iter()
        .flat_map(items)
        .filter_map(|body| match body {
            FrameBody::Sync(message) => Some(message),
            _ => None,
        })
        .collect()
}

fn never_periodic() -> EngineConfig {
    periodic(Millis(u64::MAX))
}

fn silent_peer_with(config: EngineConfig) -> (Node<Spy>, Handles, SyncMessage) {
    let (reconciler, handles) = spy();
    let mut engine = node_with(A_SEED, reconciler, config);
    let opened = open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    let mut opening = syncs_of(&opened);
    assert_eq!(opening.len(), 1, "une ouverture attendue : {opened:?}");
    let first = opening.remove(0);
    (engine, handles, first)
}

fn silent_peer() -> (Node<Spy>, Handles, SyncMessage) {
    silent_peer_with(never_periodic())
}

/// La réponse d'un répondeur sans état à `request`.
fn answer_to(request: &SyncMessage) -> SyncMessage {
    RangeReconciler::default()
        .handle(&MemStore::new(), &id_of(A_SEED), request, 400)
        .expect("réponse")
        .reply
        .expect("un répondeur répond toujours")
}

fn deliver(engine: &mut Node<Spy>, message: &SyncMessage, now: UnixMillis) -> Output {
    receive(engine, sync_frame(message), now).expect("réception")
}

/// Chaque réponse reçue appelle la même nouvelle requête : la session ne se termine jamais.
fn endless_session(handles: &Handles) -> SyncMessage {
    let next = peer_message(Priority::Flash);
    script(
        handles,
        Ok(ReconcileStep {
            reply: Some(next.clone()),
            to_send: Vec::new(),
            to_request: Vec::new(),
        }),
    );
    next
}

fn handled_count(handles: &Handles) -> usize {
    handles.probe.borrow().handled.len()
}

const FIRST_REPLY_AT: u64 = 5_000;

/// Un pair qui répond une fois, au bout de 5 s, puis se tait : le délai mesuré est de 20 s, et
/// la requête qui suit reste sans réponse. Rend la requête attendue et la réponse reçue.
fn peer_gone_after_a_reply(config: EngineConfig) -> (Node<Spy>, Handles, SyncMessage, SyncMessage) {
    let (mut engine, handles, first) = silent_peer_with(config);
    let awaited = endless_session(&handles);
    let reply = answer_to(&first);
    let output = deliver(&mut engine, &reply, at(FIRST_REPLY_AT));
    assert_eq!(syncs_of(&output), vec![awaited.clone()]);
    (engine, handles, awaited, reply)
}

#[test]
fn a_request_left_unanswered_after_a_reply_is_resent_unchanged_after_the_measured_delay() {
    let (mut engine, _handles, awaited, _reply) = peer_gone_after_a_reply(never_periodic());
    assert_eq!(engine.next_deadline(), Some(at(FIRST_REPLY_AT + 20_000)));

    assert!(syncs_of(&tick(&mut engine, at(FIRST_REPLY_AT + 19_999))).is_empty());

    assert_eq!(
        syncs_of(&tick(&mut engine, at(FIRST_REPLY_AT + 20_000))),
        vec![awaited]
    );
}

#[test]
fn a_first_request_left_unanswered_is_not_resent_the_period_reopens_it() {
    let (mut engine, handles, _first) = silent_peer_with(periodic(Millis(30_000)));
    assert_eq!(engine.next_deadline(), None);

    assert!(syncs_of(&tick(&mut engine, at(29_999))).is_empty());
    let reopened = syncs_of(&tick(&mut engine, at(30_000)));

    assert_eq!(reopened.len(), 1);
    assert_eq!(initiated(&handles), 2);
}

#[test]
fn the_resends_to_a_mute_peer_double_their_delay_up_to_the_cap_and_stop_after_four() {
    let (mut engine, _handles, awaited, _reply) = peer_gone_after_a_reply(never_periodic());
    let mut resent = Vec::new();
    for _ in 0..8 {
        let Some(due) = engine.next_deadline() else {
            break;
        };
        let frames = syncs_of(&tick(&mut engine, due));
        assert!(frames.len() <= 1);
        if frames == vec![awaited.clone()] {
            resent.push(due.0 - NOW.0);
        }
    }
    assert_eq!(resent, vec![25_000, 65_000, 145_000, 225_000]);
    assert_eq!(engine.next_deadline(), None, "le renvoi est abandonné");
    assert!(syncs_of(&tick(&mut engine, at(3_600_000))).is_empty());
}

#[test]
fn a_reply_ends_the_wait_and_a_finished_session_leaves_nothing_to_resend() {
    let (mut engine, _handles, first) = silent_peer();
    let second = syncs_of(&deliver(&mut engine, &answer_to(&first), at(1_000)));
    let [second] = second.as_slice() else {
        panic!("la passe suivante est ouverte : {second:?}");
    };
    assert!(engine.next_deadline().is_some(), "la suite est attendue");

    let third = syncs_of(&deliver(&mut engine, &answer_to(second), at(2_000)));

    assert!(third.is_empty(), "la session est terminée");
    assert_eq!(engine.next_deadline(), None);
    assert!(syncs_of(&tick(&mut engine, at(3_600_000))).is_empty());
}

#[test]
fn the_delay_is_four_times_the_smoothed_round_trip() {
    let (mut engine, handles, first) = silent_peer();
    endless_session(&handles);
    let reply = answer_to(&first);

    deliver(&mut engine, &reply, at(3_000));
    assert_eq!(engine.next_deadline(), Some(at(3_000 + 12_000)), "4 x 3 s");

    deliver(&mut engine, &reply, at(3_000 + 5_000));
    assert_eq!(
        engine.next_deadline(),
        Some(at(8_000 + 4 * 3_500)),
        "moyenne lissée : (3 x 3 000 + 5 000) / 4 = 3 500"
    );
}

#[test]
fn a_very_short_round_trip_does_not_shorten_the_delay_below_half_a_second() {
    let (mut engine, handles, first) = silent_peer();
    endless_session(&handles);

    deliver(&mut engine, &answer_to(&first), at(100));

    assert_eq!(engine.next_deadline(), Some(at(100 + 500)));
}

#[test]
fn a_long_round_trip_does_not_stretch_the_delay_past_two_minutes() {
    let (mut engine, handles, first) = silent_peer();
    endless_session(&handles);

    deliver(&mut engine, &answer_to(&first), at(100_000));

    assert_eq!(engine.next_deadline(), Some(at(100_000 + 120_000)));
}

#[test]
fn a_reply_to_a_resent_request_does_not_change_the_measured_delay() {
    let (mut engine, _handles, awaited, _reply) = peer_gone_after_a_reply(never_periodic());
    tick(&mut engine, at(FIRST_REPLY_AT + 20_000));

    deliver(&mut engine, &answer_to(&awaited), at(40_000));

    assert_eq!(
        engine.next_deadline(),
        Some(at(40_000 + 40_000)),
        "le délai doublé par le renvoi reste"
    );
}

#[test]
fn a_reply_repeated_after_a_resend_is_ignored_once_per_resend() {
    for resends in [1_usize, 2] {
        let (mut engine, handles, awaited, _reply) = peer_gone_after_a_reply(never_periodic());
        tick(&mut engine, at(25_000));
        if resends == 2 {
            tick(&mut engine, at(65_000));
        }
        let reply = answer_to(&awaited);

        deliver(&mut engine, &reply, at(66_000));
        assert_eq!(handled_count(&handles), 2);
        for ignored in 1..=resends {
            let output = deliver(&mut engine, &reply, at(66_000));
            assert_eq!(handled_count(&handles), 2, "double {ignored} sans effet");
            assert!(sends(&output).is_empty());
        }
        deliver(&mut engine, &reply, at(66_000));
        assert_eq!(handled_count(&handles), 3, "au-delà, la réponse compte");
    }
}

#[test]
fn a_duplicate_reply_that_waited_for_a_token_is_still_ignored() {
    let mut config = never_periodic();
    config.sync_messages_per_tick = NonZeroUsize::new(2).expect("non nul");
    let mut engine = node_with(A_SEED, NaiveIds::new(4), config);
    for index in 0..12_u16 {
        let entity = format!("{ENTITY_PREFIX}a{index:04x}");
        write_bytes(&mut engine, &entity, Priority::Routine, &[1], NOW);
    }
    let opened = open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    let [first] = syncs_of(&opened).try_into().expect("une ouverture");
    let answer = |request: &SyncMessage| {
        NaiveIds::new(4)
            .handle(&MemStore::new(), &id_of(A_SEED), request, 200)
            .expect("réponse")
            .reply
            .expect("un répondeur répond toujours")
    };
    let output = receive(&mut engine, sync_frame(&answer(&first)), at(FIRST_REPLY_AT)).expect("ok");
    let [awaited] = syncs_of(&output).try_into().expect("la requête suivante");
    let resent = syncs_of(&tick(&mut engine, at(25_000)));
    assert_eq!(resent, vec![awaited.clone()]);
    // Deux requêtes du voisin vident le seau de messages : les deux réponses attendent.
    let theirs = NaiveIds::new(4)
        .initiate(&MemStore::new(), &id_of(A_SEED), 200)
        .expect("requête du voisin");
    let reply = answer(&awaited);
    for message in [&theirs, &theirs, &reply, &reply] {
        receive(&mut engine, sync_frame(message), at(26_000)).expect("ok");
    }

    let output = tick(&mut engine, at(26_000 + REFILL));

    let requests = syncs_of(&output)
        .iter()
        .filter(|message| matches!(is_request(message), Ok(true)))
        .count();
    assert_eq!(requests, 1, "la session n'est menée qu'une fois");
}

#[test]
fn a_different_reply_is_not_taken_for_a_duplicate() {
    let (mut engine, handles, awaited, _reply) = peer_gone_after_a_reply(never_periodic());
    tick(&mut engine, at(25_000));
    deliver(&mut engine, &answer_to(&awaited), at(26_000));
    let other = answer_to(&peer_message(Priority::Immediate));
    assert_ne!(other, answer_to(&awaited));

    deliver(&mut engine, &other, at(27_000));

    assert_eq!(handled_count(&handles), 3);
}

#[test]
fn a_session_that_progresses_is_not_replaced_at_the_period_but_a_silent_one_is() {
    let (mut engine, handles, _first) = silent_peer_with(periodic(Millis(1_000)));
    endless_session(&handles);
    let reopened = syncs_of(&tick(&mut engine, at(1_000)));
    assert_eq!(initiated(&handles), 2, "sans réponse : remplacée");

    deliver(&mut engine, &answer_to(&reopened[0]), at(1_100));
    tick(&mut engine, at(2_100));
    tick(&mut engine, at(3_100));

    assert_eq!(initiated(&handles), 2, "une session qui avance reste");
}

#[test]
fn a_link_that_goes_down_forgets_the_request_it_was_resending() {
    let (mut engine, _handles, _awaited, _reply) = peer_gone_after_a_reply(never_periodic());
    assert!(engine.next_deadline().is_some());

    link_down(&mut engine, LINK);

    assert_eq!(engine.next_deadline(), None);
    assert!(syncs_of(&tick(&mut engine, at(FIRST_REPLY_AT + 20_000))).is_empty());
}

#[test]
fn a_node_waking_after_a_long_sleep_resends_once_and_not_once_per_missed_delay() {
    let (mut engine, _handles, awaited, _reply) = peer_gone_after_a_reply(never_periodic());

    let woken = syncs_of(&tick(&mut engine, at(3_600_000)));

    assert_eq!(woken, vec![awaited]);
    assert_eq!(engine.next_deadline(), Some(at(3_600_000 + 40_000)));
}

/// Instants des renvois de `awaited` jusqu'à l'abandon, mesurés depuis `NOW`.
fn resend_instants(engine: &mut Node<Spy>, awaited: &SyncMessage) -> Vec<u64> {
    let mut resent = Vec::new();
    for _ in 0..8 {
        let Some(due) = engine.next_deadline() else {
            break;
        };
        if syncs_of(&tick(engine, due)).contains(awaited) {
            resent.push(due.0 - NOW.0);
        }
    }
    resent
}

#[test]
fn after_several_losses_the_wait_stops_at_four_times_the_delay_of_the_round_trip() {
    let (mut engine, handles, first) = silent_peer();
    let awaited = endless_session(&handles);
    deliver(&mut engine, &answer_to(&first), at(1_000));

    let resent = resend_instants(&mut engine, &awaited);

    // Aller-retour 1 s, délai de base 4 s, plafond 16 s : 4, 8, 16, 16.
    assert_eq!(resent, vec![5_000, 13_000, 29_000, 45_000]);
    assert_eq!(engine.next_deadline(), None);
}

/// Le retour d'un lien ouvre une session neuve sans toucher aux règles de renvoi : elle garde
/// l'attente allongée acquise et n'a que ses quatre renvois.
#[test]
fn a_restored_link_keeps_the_lengthened_wait_and_the_four_resends() {
    let (mut engine, _handles, awaited, _reply) = peer_gone_after_a_reply(periodic(Millis(30_000)));
    // Premier renvoi : l'attente passe de 20 à 40 s.
    assert_eq!(
        syncs_of(&tick(&mut engine, at(25_000))),
        vec![awaited.clone()]
    );

    let restored = engine
        .handle(Event::LinkRestored {
            link: LINK,
            now: host(at(30_000)),
        })
        .expect("retour");
    let reopened = syncs_of(&restored);
    let [opening] = reopened.as_slice() else {
        panic!("une session neuve attendue : {reopened:?}");
    };
    assert!(
        syncs_of(&tick(&mut engine, at(69_999))).is_empty(),
        "40 s d'attente, et non la période"
    );

    deliver(&mut engine, &answer_to(opening), at(69_999));

    assert_eq!(resend_instants(&mut engine, &awaited).len(), 4);
}

fn resending_with(min: u64, max_backoff: u32) -> EngineConfig {
    let mut config = never_periodic();
    config.sync_resend_min = Millis(min);
    config.sync_resend_max_backoff = NonZeroU32::new(max_backoff).expect("non nul");
    config
}

/// Échéance armée par une première réponse arrivée `round_trip` ms après l'ouverture.
fn delay_after(config: EngineConfig, round_trip: u64) -> Option<u64> {
    let (mut engine, handles, first) = silent_peer_with(config);
    endless_session(&handles);
    deliver(&mut engine, &answer_to(&first), at(round_trip));
    engine.next_deadline().map(|due| due.0 - NOW.0 - round_trip)
}

#[test]
fn by_default_the_resend_delay_goes_down_to_half_a_second_and_class_0_keeps_two_seconds() {
    let default = EngineConfig::default();
    assert_eq!(default.sync_resend_min, Millis(500));
    assert_eq!(default.sync_resend_max_backoff.get(), 4);
    let class_0 = EngineConfig::class_0();
    assert_eq!(class_0.sync_resend_min, Millis(2_000));
    assert_eq!(class_0.sync_resend_max_backoff.get(), 4);

    for (round_trip, delay) in [(0, 500), (124, 500), (125, 500), (126, 504)] {
        assert_eq!(delay_after(never_periodic(), round_trip), Some(delay));
    }
    let mut small = EngineConfig::class_0();
    small.sync_period = Millis(u64::MAX);
    assert_eq!(delay_after(small, 100), Some(2_000));
}

#[test]
fn the_configured_minimum_bounds_the_delay_of_a_measured_link() {
    for (min, round_trip, delay) in [
        (200, 10, 200),
        (200, 51, 204),
        (3_000, 100, 3_000),
        (120_000, 100, 120_000),
        (120_001, 100, 120_000),
        (u64::MAX, 100, 120_000),
        (1, 0, 1),
    ] {
        assert_eq!(
            delay_after(resending_with(min, 4), round_trip),
            Some(delay),
            "minimum {min}"
        );
    }
}

#[test]
fn a_null_minimum_counts_as_one_millisecond_and_the_resends_stay_four() {
    let (mut engine, handles, first) = silent_peer_with(resending_with(0, 4));
    let awaited = endless_session(&handles);
    deliver(&mut engine, &answer_to(&first), at(0));

    assert_eq!(resend_instants(&mut engine, &awaited), vec![1, 3, 7, 11]);
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn the_configured_factor_caps_the_doubled_wait() {
    for (factor, instants) in [
        (1, [5_000, 9_000, 13_000, 17_000]),
        (2, [5_000, 13_000, 21_000, 29_000]),
        (u32::MAX, [5_000, 13_000, 29_000, 61_000]),
    ] {
        let (mut engine, handles, first) = silent_peer_with(resending_with(500, factor));
        let awaited = endless_session(&handles);
        deliver(&mut engine, &answer_to(&first), at(1_000));

        assert_eq!(resend_instants(&mut engine, &awaited), instants, "{factor}");
    }
}

#[test]
fn a_peer_that_answers_once_per_session_then_goes_quiet_gets_at_most_four_resends_each_time() {
    let (mut engine, handles, first) = silent_peer_with(periodic(Millis(30_000)));
    endless_session(&handles);
    let mut opening = first;
    let mut now = 0;
    // Peu de tours : sans `LinkReady`, le crédit du lien s'épuise.
    for _ in 0..5 {
        let mut frames = syncs_of(&deliver(&mut engine, &answer_to(&opening), at(now + 100))).len();
        let mut reopened = None;
        // Quatre renvois, l'abandon puis la période : bien moins de 16 échéances.
        for _ in 0..16 {
            let due = engine
                .next_deadline()
                .map_or(at(now + 30_000), |due| due.min(at(now + 30_000)));
            let sent = syncs_of(&tick(&mut engine, due));
            if due == at(now + 30_000) {
                reopened = Some(sent);
                break;
            }
            frames += sent.len();
        }
        let reopened = reopened.expect("une échéance reste due : la période n'est pas atteinte");
        assert_eq!(frames, 5, "la requête suivante et ses quatre renvois");
        let [next] = reopened.as_slice() else {
            panic!("la période rouvre une session : {reopened:?}");
        };
        opening = next.clone();
        now += 30_000;
    }
}

#[test]
fn a_slow_peer_that_answers_after_the_last_resend_costs_at_most_four_resends_a_reply() {
    let (mut engine, handles, first) = silent_peer();
    let awaited = endless_session(&handles);
    deliver(&mut engine, &answer_to(&first), at(1_000));
    let mut sent = 0;
    for _ in 0..10 {
        for _ in 0..4 {
            let due = engine.next_deadline().expect("un renvoi armé");
            sent += syncs_of(&tick(&mut engine, due)).len();
        }
        // La réponse arrive juste avant l'abandon.
        let now = UnixMillis(engine.next_deadline().expect("l'abandon").0 - 1);
        assert_eq!(
            syncs_of(&deliver(&mut engine, &answer_to(&awaited), now)),
            vec![awaited.clone()]
        );
        // Les doubles de la réponse sont écartés.
        for _ in 0..4 {
            assert!(sends(&deliver(&mut engine, &answer_to(&awaited), now)).is_empty());
        }
    }
    assert_eq!(sent, 40);
    // La requête suivante reste cette fois sans réponse : quatre renvois, puis l'abandon.
    for _ in 0..4 {
        let due = engine.next_deadline().expect("un renvoi armé");
        assert_eq!(syncs_of(&tick(&mut engine, due)), vec![awaited.clone()]);
    }
    let before = initiated(&handles);
    let due = engine.next_deadline().expect("l'abandon");
    let after = syncs_of(&tick(&mut engine, due));
    assert_eq!(
        after.len(),
        initiated(&handles) - before,
        "aucun cinquième renvoi, seule une session neuve peut partir : {after:?}"
    );
}

struct Lossy {
    sync_frames: usize,
    from_a: usize,
    delivered: usize,
    quiet: bool,
    /// Opérations que les trames perdues portaient, ou demandaient à l'autre nœud.
    lost: BTreeSet<OpId>,
}

/// Fait vivre deux nœuds reliés : les trames partent dans l'ordre, celle qui porte un message de
/// réconciliation et dont le rang (compté sur les seules trames de ce type) vérifie `lose` se
/// perd, et quand plus rien ne circule le temps saute à l'échéance la plus proche.
fn run_lossy<RA: Reconciler, RB: Reconciler>(
    a: &mut Node<RA>,
    b: &mut Node<RB>,
    lose: impl Fn(Side, usize) -> bool,
) -> Lossy {
    let mut flying: VecDeque<(Side, Frame)> = VecDeque::new();
    let up = |engine: &mut dyn FnMut(Event) -> Output| {
        sends(&engine(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        }))
    };
    flying.extend(
        up(&mut |event| a.handle(event).expect("LinkUp de A"))
            .into_iter()
            .map(|frame| (Side::A, frame)),
    );
    flying.extend(
        up(&mut |event| b.handle(event).expect("LinkUp de B"))
            .into_iter()
            .map(|frame| (Side::B, frame)),
    );
    let mut run = Lossy {
        sync_frames: 0,
        from_a: 0,
        delivered: 0,
        quiet: false,
        lost: BTreeSet::new(),
    };
    settle(a, b, flying, NOW, &lose, &mut run);
    run
}

/// Les deux nœuds reçoivent un `Tick` à `now` et leurs échanges se déroulent comme dans
/// [`run_lossy`].
fn tick_and_settle<RA: Reconciler, RB: Reconciler>(
    a: &mut Node<RA>,
    b: &mut Node<RB>,
    now: UnixMillis,
    lose: impl Fn(Side, usize) -> bool,
) -> Lossy {
    let mut flying: VecDeque<(Side, Frame)> = VecDeque::new();
    flying.extend(
        sends(&tick(a, now))
            .into_iter()
            .map(|frame| (Side::A, frame)),
    );
    flying.extend(
        sends(&tick(b, now))
            .into_iter()
            .map(|frame| (Side::B, frame)),
    );
    let mut run = Lossy {
        sync_frames: 0,
        from_a: 0,
        delivered: 0,
        quiet: false,
        lost: BTreeSet::new(),
    };
    settle(a, b, flying, now, &lose, &mut run);
    run
}

/// Plafonds de [`settle`], environ le double de ce que le plus gros échange sain demande : deux
/// nœuds qui se répondent sans fin échouent avant le délai d'un mutant.
const MOST_DELIVERIES: usize = 20_000;
const MOST_TIME_JUMPS: usize = 20_000;

fn settle<RA: Reconciler, RB: Reconciler>(
    a: &mut Node<RA>,
    b: &mut Node<RB>,
    mut flying: VecDeque<(Side, Frame)>,
    start: UnixMillis,
    lose: &impl Fn(Side, usize) -> bool,
    run: &mut Lossy,
) {
    let mut now = start;
    for _ in 0..MOST_TIME_JUMPS {
        while let Some((from, frame)) = flying.pop_front() {
            let len = frame.bytes.len();
            let ready = match from {
                Side::A => a.handle(Event::LinkReady {
                    link: LINK,
                    bytes: ReleasedBytes(len),
                    now: host(now),
                }),
                Side::B => b.handle(Event::LinkReady {
                    link: LINK,
                    bytes: ReleasedBytes(len),
                    now: host(now),
                }),
            }
            .expect("LinkReady");
            flying.extend(sends(&ready).into_iter().map(|f| (from, f)));
            if items(&frame)
                .iter()
                .any(|body| matches!(body, FrameBody::Sync(_)))
            {
                let rank = match from {
                    Side::A => run.from_a,
                    Side::B => run.sync_frames - run.from_a,
                };
                run.sync_frames += 1;
                run.from_a += usize::from(from == Side::A);
                if lose(from, rank) {
                    let (own, other) = match from {
                        Side::A => (a.store(), b.store()),
                        Side::B => (b.store(), a.store()),
                    };
                    run.lost.extend(operations_of(&frame, own, other));
                    continue;
                }
            }
            run.delivered += 1;
            assert!(
                run.delivered <= MOST_DELIVERIES,
                "la réconciliation ne se termine pas : plus de {MOST_DELIVERIES} trames livrées"
            );
            let output = match from {
                Side::A => b.handle(Event::FrameReceived {
                    from: LINK,
                    peer: id_of(A_SEED),
                    frame,
                    now: host(now),
                }),
                Side::B => a.handle(Event::FrameReceived {
                    from: LINK,
                    peer: id_of(B_SEED),
                    frame,
                    now: host(now),
                }),
            }
            .expect("réception");
            let replying = if from == Side::A { Side::B } else { Side::A };
            flying.extend(sends(&output).into_iter().map(|f| (replying, f)));
        }
        let due = [a.next_deadline(), b.next_deadline()]
            .into_iter()
            .flatten()
            .min();
        let Some(due) = due else {
            run.quiet = true;
            return;
        };
        now = UnixMillis(now.0.max(due.0));
        flying.extend(sends(&tick(a, now)).into_iter().map(|f| (Side::A, f)));
        flying.extend(sends(&tick(b, now)).into_iter().map(|f| (Side::B, f)));
    }
    panic!("la réconciliation ne se termine pas : plus de {MOST_TIME_JUMPS} sauts de temps");
}

fn gapped_nodes<RA: Reconciler, RB: Reconciler>(
    ra: RA,
    rb: RB,
    count_a: u16,
    count_b: u16,
) -> (Node<RA>, Node<RB>) {
    let mut a = node_with(A_SEED, ra, EngineConfig::default());
    let mut b = node_with(B_SEED, rb, EngineConfig::default());
    for index in 0..count_a {
        let entity = format!("{ENTITY_PREFIX}a{index:04x}");
        write_bytes(
            &mut a,
            &entity,
            Priority::Routine,
            &[1],
            at(u64::from(index)),
        );
    }
    for index in 0..count_b {
        let entity = format!("{ENTITY_PREFIX}b{index:04x}");
        write_bytes(
            &mut b,
            &entity,
            Priority::Routine,
            &[2],
            at(u64::from(index)),
        );
    }
    (a, b)
}

/// Identifiants des opérations que `frame`, émise depuis `own`, porte ou demande à `other`.
fn operations_of(frame: &Frame, own: &MemStore, other: &MemStore) -> Vec<OpId> {
    let observer = Observer {
        keys: vec![key(A_SEED), key(B_SEED)],
        names: stored_ops(own)
            .iter()
            .map(|op| op.op().id().clone())
            .collect(),
        store: own,
    };
    let mut found = Vec::new();
    for body in items(frame) {
        match body {
            FrameBody::Envelope(envelope) => {
                found.push(open(envelope).expect("signature").id());
            }
            FrameBody::CompressedUnit(unit) => {
                let opened = open_compressed(&unit, &observer).expect("résolvable");
                found.push(opened.id());
            }
            FrameBody::ParentsRequest(request) => found.extend(
                stored_ops(other)
                    .iter()
                    .map(mx_core::VerifiedOp::id)
                    .filter(|id| request.prefixes().contains(&id.prefix())),
            ),
            FrameBody::Sync(_) => {}
            other => panic!("trame inattendue : {other:?}"),
        }
    }
    found
}

/// Seul A ouvre une session : la première trame de B est perdue. Le message n° `lost` de A l'est
/// aussi.
fn one_session_losing(lost: Option<usize>) -> impl Fn(Side, usize) -> bool {
    move |side, rank| match side {
        Side::B => rank == 0,
        Side::A => Some(rank) == lost,
    }
}

/// Ce qui peut encore manquer quand la session finit, avant la période suivante.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owed {
    Nothing,
    /// Les opérations que la trame perdue portait ou demandait : le renvoi porte sur le message
    /// de réconciliation, pas sur elles.
    LostOperations,
}

fn carried_through_every_loss<RA: Reconciler, RB: Reconciler>(
    nodes: impl Fn() -> (Node<RA>, Node<RB>) + Sync,
    owed: Owed,
) {
    let (mut a, mut b) = nodes();
    let lossless = run_lossy(&mut a, &mut b, one_session_losing(None));
    assert!(lossless.quiet);
    assert_eq!(ids(&a).len(), 105);
    assert_eq!(ids(&a), ids(&b));
    let messages = lossless.from_a;
    assert!(messages >= 8, "assez de messages : {messages}");

    let carried = |lost: usize| {
        let (mut a, mut b) = nodes();
        let run = run_lossy(&mut a, &mut b, one_session_losing(Some(lost)));
        assert!(run.quiet, "message perdu n° {lost} : la fin est atteinte");
        let (held_a, held_b) = (ids(&a), ids(&b));
        let everywhere: BTreeSet<OpId> = held_a.intersection(&held_b).copied().collect();
        let missing: BTreeSet<OpId> = held_a
            .union(&held_b)
            .copied()
            .filter(|id| !everywhere.contains(id))
            .collect();
        if lost == 0 {
            assert_ne!(held_a, held_b, "l'ouverture perdue attend la période");
        } else if owed == Owed::LostOperations {
            assert!(
                missing.is_subset(&run.lost),
                "message perdu n° {lost} : {} manquantes hors de la trame perdue",
                missing.difference(&run.lost).count()
            );
        }
        if lost == 0 || (owed == Owed::LostOperations && !missing.is_empty()) {
            tick_and_settle(&mut a, &mut b, at(30_000), one_session_losing(None));
        }
        assert_eq!(ids(&a), ids(&b), "message perdu n° {lost}");
        assert_eq!(ids(&a).len(), 105, "message perdu n° {lost}");
    };
    let workers = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    std::thread::scope(|scope| {
        for worker in 0..workers {
            let carried = &carried;
            scope.spawn(move || (worker..messages).step_by(workers).for_each(carried));
        }
    });
}

#[test]
fn a_session_is_carried_through_whichever_single_message_is_lost() {
    carried_through_every_loss(
        || {
            gapped_nodes(
                RangeReconciler::default(),
                RangeReconciler::default(),
                60,
                45,
            )
        },
        Owed::LostOperations,
    );
}

#[test]
fn the_naive_baseline_is_carried_through_a_lost_message_too() {
    carried_through_every_loss(
        || gapped_nodes(NaiveIds::new(4), NaiveIds::new(4), 60, 45),
        Owed::Nothing,
    );
}

#[test]
fn the_heads_baseline_still_converges_through_the_engine() {
    let (mut a, mut b) = gapped_nodes(NaiveHeads::default(), NaiveHeads::default(), 12, 9);

    let run = run_lossy(&mut a, &mut b, |_, _| false);

    assert!(run.quiet);
    assert_eq!(ids(&a).len(), 21);
    assert_eq!(ids(&a), ids(&b));
}

#[test]
fn two_thousand_operations_apart_on_each_side_converge_with_the_default_cap() {
    // Les trames livrées ici ne prennent aucun temps : aucun débit de vérifications ne suivrait,
    // et la file d'attente en perdrait la plus grande part.
    let mut config = EngineConfig::default();
    config.admission.verif_budget = None;
    let mut a = node_with(A_SEED, RangeReconciler::default(), config);
    let mut b = node_with(B_SEED, RangeReconciler::default(), config);
    for index in 0..2_000_u16 {
        let (own, other) = (
            format!("{ENTITY_PREFIX}a{index:04x}"),
            format!("{ENTITY_PREFIX}b{index:04x}"),
        );
        let when = at(u64::from(index) * 10);
        write_bytes(&mut a, &own, Priority::Routine, &[1], when);
        write_bytes(&mut b, &other, Priority::Routine, &[2], when);
    }

    let run = run_lossy(&mut a, &mut b, |_, _| false);

    assert!(run.quiet);
    for tour in 1..=4_u64 {
        tick_and_settle(&mut a, &mut b, at(30_000 * tour), |_, _| false);
    }
    assert_eq!(ids(&a).len(), 4_000);
    assert_eq!(ids(&a), ids(&b));
}

#[test]
fn without_gap_or_loss_each_period_adds_only_one_fingerprint_per_direction() {
    let mut a = node(A_SEED, RangeReconciler::default());
    let mut b = node(B_SEED, RangeReconciler::default());
    for index in 0..12_u16 {
        write_bytes(&mut a, FIRST, Priority::Routine, &index.to_be_bytes(), NOW);
    }
    for index in 0..9_u16 {
        write_bytes(&mut b, SECOND, Priority::Routine, &index.to_be_bytes(), NOW);
    }

    let gap = run_lossy(&mut a, &mut b, |_, _| false);
    let equal: Vec<(usize, usize)> = (1..=3_u64)
        .map(|tour| {
            let run = tick_and_settle(&mut a, &mut b, at(30_000 * tour), |_, _| false);
            (run.sync_frames, run.delivered)
        })
        .collect();

    assert_eq!(ids(&a), ids(&b));
    // 14 trames de réconciliation ; le reste porte des opérations et des demandes de parents : un
    // chaînon tiré après ses descendants les laisse en attente, et le moteur redemande les parents.
    // Une opération demandée pendant qu'elle attend encore en file n'est émise qu'une fois.
    assert_eq!((gap.sync_frames, gap.delivered), (14, 59), "avec écart");
    // En plus de la réconciliation : une empreinte `05` par sens et par période.
    assert_eq!(equal, vec![(8, 10); 3], "sans écart, par période");
}

#[test]
fn a_request_noted_after_the_current_time_is_resent_at_once() {
    let (mut engine, _handles, awaited, _reply) = peer_gone_after_a_reply(never_periodic());

    let resent = syncs_of(&tick(&mut engine, at(FIRST_REPLY_AT - 1)));

    assert_eq!(resent, vec![awaited]);
}

#[test]
fn another_link_going_down_does_not_cancel_the_deadline_of_a_waiting_queue() {
    let (mut engine, handles) = capped_engine(2);
    let other = LinkId(5);
    open_link_at(&mut engine, other, id_of(B_SEED), NOW);
    for _ in 0..4 {
        receive(&mut engine, flash_message(), NOW).expect("ok");
    }
    assert_eq!(engine.next_deadline(), Some(at(REFILL / 2)));

    link_down(&mut engine, other);

    assert_eq!(
        engine.next_deadline(),
        Some(at(REFILL / 2)),
        "la file de LINK attend"
    );
    tick(&mut engine, at(REFILL));
    assert_eq!(handles.probe.borrow().handled.len(), 4);
}

#[test]
fn a_late_reply_of_a_replaced_session_leaves_the_wait_of_the_new_one_alone() {
    let (mut engine, handles, _awaited, _reply) = peer_gone_after_a_reply(never_periodic());
    assert_eq!(engine.next_deadline(), Some(at(FIRST_REPLY_AT + 20_000)));
    script(&handles, Ok(ReconcileStep::default()));
    let mut other = RangeReconciler::default();
    let store = MemStore::new();
    other
        .initiate(&store, &id_of(A_SEED), 400)
        .expect("session 0");
    let request = other
        .initiate(&store, &id_of(A_SEED), 400)
        .expect("session 1");

    deliver(&mut engine, &answer_to(&request), at(10_000));

    assert_eq!(
        engine.next_deadline(),
        Some(at(FIRST_REPLY_AT + 20_000)),
        "la requête de la nouvelle session garde son renvoi"
    );
    assert_eq!(handled_count(&handles), 2, "la réponse reste traitée");
}

fn entity_of(index: u8) -> String {
    format!("{ENTITY_PREFIX}s{index:02x}")
}

fn op_body_len() -> usize {
    let (reconciler, handles) = spy();
    let mut engine = node(A_SEED, reconciler);
    let id = written_id(&write(
        &mut engine,
        &entity_of(1),
        Priority::Routine,
        1,
        NOW,
    ));
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(step(vec![id], Vec::new())));
    let output = receive(&mut engine, flash_message(), NOW).expect("ok");
    let [frame] = sends(&output).try_into().expect("une trame");
    frame.bytes.len() - 1
}

/// Nœud dont la fenêtre d'envoi de réconciliation tient exactement `ops` opérations de la taille
/// de [`op_body_len`] ; `requests` identifiants demandés par fenêtre.
fn sender(ops: usize, requests: usize) -> (Node<Spy>, Handles) {
    let mut config = EngineConfig::default();
    config.sync_frames_per_tick = NonZeroUsize::MIN;
    config.sync_requests_per_tick = NonZeroUsize::new(requests).expect("non nul");
    sender_in(config, ops)
}

/// Nœud réglé par `config`, dont une trame du lien tient `ops` opérations.
fn sender_in(config: EngineConfig, ops: usize) -> (Node<Spy>, Handles) {
    let (reconciler, handles) = spy();
    let mut engine = node_with(A_SEED, reconciler, config);
    engine.set_link_frame_budget(LINK, FrameBudget(ops * op_body_len()));
    (engine, handles)
}

fn open_sender(engine: &mut Node<Spy>) {
    open_link_at(engine, LINK, id_of(B_SEED), NOW);
}

fn routine_ops(engine: &mut Node<Spy>, tags: std::ops::RangeInclusive<u8>) -> Vec<OpId> {
    tags.map(|tag| written_id(&write(engine, &entity_of(tag), Priority::Routine, tag, NOW)))
        .collect()
}

fn routine_ops_of(engine: &mut Node<Spy>, writes: &[(u8, u8)]) -> Vec<OpId> {
    writes
        .iter()
        .map(|&(entity, tag)| {
            written_id(&write(
                engine,
                &entity_of(entity),
                Priority::Routine,
                tag,
                NOW,
            ))
        })
        .collect()
}

fn deliver_step(engine: &mut Node<Spy>, handles: &Handles, step: ReconcileStep) -> Vec<Item> {
    script(handles, Ok(step));
    let output = receive(engine, flash_message(), NOW).expect("ok");
    sent(engine, &output)
}

#[test]
fn a_message_over_the_burst_leaves_whole_and_the_next_one_waits_for_the_debt() {
    let (mut engine, handles) = sender(2, 64);
    let ids = routine_ops(&mut engine, 1..=5);

    engine.set_link_credit_frames(LINK, None);
    open_sender(&mut engine);
    let first = deliver_step(&mut engine, &handles, step(ids.clone(), Vec::new()));
    let second = deliver_step(&mut engine, &handles, step(ids[2..].to_vec(), Vec::new()));
    let early = tick(&mut engine, at(5 * REFILL / 2 - 1));
    let paid = tick(&mut engine, at(5 * REFILL / 2));

    assert_eq!(first, (1..=5).map(Item::Op).collect::<Vec<_>>());
    assert_eq!(second, vec![]);
    assert_eq!(sent(&engine, &early), vec![]);
    assert_eq!(
        sent(&engine, &paid),
        vec![Item::Op(3), Item::Op(4), Item::Op(5)]
    );
}

#[test]
fn a_peer_chaining_messages_cannot_grow_the_send_queue_past_one_whole_message() {
    let (mut engine, handles) = sender(3, 64);
    let ids = routine_ops(&mut engine, 1..=9);
    open_sender(&mut engine);
    script(&handles, Ok(step(ids, Vec::new())));

    let mut emitted = 0;
    for _ in 0..16 {
        let output = receive(&mut engine, flash_message(), NOW).expect("ok");
        emitted += sent(&engine, &output).len();
    }

    assert_eq!(
        emitted, 9,
        "un message entier, puis les suivants attendent la dette"
    );
}

#[test]
fn a_high_priority_message_waits_for_the_debt_left_by_a_routine_one_and_then_leaves_whole() {
    let (mut engine, handles) = sender(2, 64);
    let routine = routine_ops(&mut engine, 1..=3);
    let flash = written_id(&write(
        &mut engine,
        &entity_of(10),
        Priority::Flash,
        10,
        NOW,
    ));
    let immediate = written_id(&write(
        &mut engine,
        &entity_of(11),
        Priority::Immediate,
        11,
        NOW,
    ));

    open_sender(&mut engine);
    let whole = deliver_step(&mut engine, &handles, step(routine, Vec::new()));
    let waiting = deliver_step(
        &mut engine,
        &handles,
        step(vec![flash, immediate], Vec::new()),
    );
    let paid = tick(&mut engine, at(2 * REFILL));

    assert_eq!(whole, vec![Item::Op(1), Item::Op(2), Item::Op(3)]);
    assert_eq!(waiting, vec![]);
    assert_eq!(sent(&engine, &paid), vec![Item::Op(10), Item::Op(11)]);
}

#[test]
fn the_routine_ancestors_of_a_flash_operation_are_counted_and_sent_with_it() {
    let (mut engine, handles) = sender(5, 64);
    let routine = routine_ops(&mut engine, 1..=6);
    let chain: Vec<OpId> = [
        (Priority::Routine, 12),
        (Priority::Routine, 13),
        (Priority::Flash, 14),
    ]
    .into_iter()
    .map(|(priority, tag)| written_id(&write(&mut engine, &entity_of(12), priority, tag, NOW)))
    .collect();
    open_sender(&mut engine);
    deliver_step(&mut engine, &handles, step(routine, Vec::new()));

    let waiting = deliver_step(
        &mut engine,
        &handles,
        step(chain.into_iter().rev().collect(), Vec::new()),
    );
    assert_eq!(
        waiting,
        vec![],
        "le message précédent doit encore ses octets"
    );
    let paid = tick(&mut engine, at(REFILL * 2));
    let mut family = sent(&engine, &paid);
    family.sort_by_key(|item| match item {
        Item::Op(tag) => *tag,
        _ => 0,
    });

    assert_eq!(family, vec![Item::Op(12), Item::Op(13), Item::Op(14)]);
}

#[test]
fn an_operation_no_frame_can_carry_takes_its_descendants_with_it_but_not_the_others() {
    let (mut engine, handles) = sender(1, 64);
    let mut ids = routine_ops(&mut engine, 1..=2);
    ids.push(written_id(&write_bytes(
        &mut engine,
        &entity_of(20),
        Priority::Routine,
        &[7; 60],
        NOW,
    )));
    ids.extend(routine_ops_of(&mut engine, &[(20, 21), (22, 22)]));

    open_sender(&mut engine);
    script(&handles, Ok(step(ids, Vec::new())));
    let output = receive(&mut engine, flash_message(), NOW).expect("ok");

    let names = [1, 2, 22].map(|index| name(&entity_of(index))).to_vec();
    assert_eq!(
        sent_named(&engine, &output, names),
        vec![Item::Op(1), Item::Op(2), Item::Op(22)],
        "au-delà de la rafale d'octets, seuls le gros parent et son enfant restent"
    );
}

#[test]
fn the_descendant_of_an_operation_left_out_by_an_earlier_message_is_not_sent_alone() {
    let (mut engine, handles) = sender(1, 64);
    let entity = entity_of(20);
    let big = written_id(&write_bytes(
        &mut engine,
        &entity,
        Priority::Routine,
        &[7; 60],
        NOW,
    ));
    let child = written_id(&write(&mut engine, &entity, Priority::Routine, 21, NOW));
    let grandchild = written_id(&write(&mut engine, &entity, Priority::Routine, 22, NOW));

    open_sender(&mut engine);
    let cut = deliver_step(&mut engine, &handles, step(vec![big, child], Vec::new()));
    let orphan = deliver_step(&mut engine, &handles, step(vec![grandchild], Vec::new()));
    tick(&mut engine, at(REFILL));
    engine.set_link_frame_budget(LINK, FrameBudget(8 * op_body_len()));
    let again = deliver_step(
        &mut engine,
        &handles,
        step(vec![big, child, grandchild], Vec::new()),
    );

    assert_eq!(cut, vec![], "le parent ne tient dans aucune trame");
    assert_eq!(
        orphan,
        vec![],
        "le petit-enfant ne part pas sans ses ancêtres dans la même fenêtre"
    );
    assert_eq!(again, vec![Item::Op(7), Item::Op(21), Item::Op(22)]);
}

#[test]
fn a_session_that_exceeds_the_byte_burst_does_not_double_the_period() {
    let (reconciler, handles) = spy();
    let mut config = spaced(1_000, 64_000);
    config.sync_frames_per_tick = NonZeroUsize::MIN;
    let mut engine = node_with(A_SEED, reconciler, config);
    engine.set_link_frame_budget(LINK, FrameBudget(2 * op_body_len()));
    let ids = routine_ops(&mut engine, 1..=3);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(step(vec![ghost()], Vec::new())));
    receive(&mut engine, flash_message(), NOW).expect("réponse du pair");
    let vain = openings(&mut engine, &handles, 0, 7_000, true);
    assert_eq!(vain, vec![1_000, 3_000, 7_000], "la période double");

    let whole = deliver_step(&mut engine, &handles, step(ids, Vec::new()));
    let opened = openings(&mut engine, &handles, 7_500, 32_000, false);

    assert_eq!(whole, vec![Item::Op(1), Item::Op(2), Item::Op(3)]);
    assert_eq!(opened, vec![15_000, 23_000, 31_000], "8 s gardées, pas 16");
}

#[test]
fn identifiers_left_unrequested_by_the_cap_bring_the_period_back_to_its_base() {
    let (reconciler, handles) = spy();
    let mut config = spaced(1_000, 8_000);
    config.sync_requests_per_tick = NonZeroUsize::MIN;
    let mut engine = node_with(A_SEED, reconciler, config);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(step(vec![ghost()], Vec::new())));
    receive(&mut engine, flash_message(), NOW).expect("réponse du pair");
    let vain = openings(&mut engine, &handles, 0, 7_000, true);
    assert_eq!(vain, vec![1_000, 3_000, 7_000], "la période double");

    let wanted = vec![OpId([1; 32]), OpId([2; 32]), OpId([3; 32])];
    deliver_step(&mut engine, &handles, step(Vec::new(), wanted));
    let opened = openings(&mut engine, &handles, 7_500, 16_000, false);

    assert_eq!(
        opened.first(),
        Some(&8_000),
        "la période de base, pas 8 s de plus"
    );
}

#[test]
fn a_full_window_of_operations_is_followed_by_the_request_of_the_session() {
    let (mut engine, handles) = sender(4, 64);
    let window = mx_sync::send_window(4 * op_body_len());
    let tags = u8::try_from(window).expect("fenêtre petite");
    let ids = routine_ops(&mut engine, 1..=tags);
    engine.set_link_credit_frames(LINK, None);
    open_sender(&mut engine);
    let reply = peer_message(Priority::Immediate);
    let run = |engine: &mut Node<Spy>, send: Vec<OpId>| {
        script(
            &handles,
            Ok(ReconcileStep {
                reply: Some(reply.clone()),
                to_send: send,
                to_request: Vec::new(),
            }),
        );
        let output = receive(engine, flash_message(), NOW).expect("ok");
        sent(engine, &output)
    };

    let full = run(&mut engine, ids.clone());
    // La dette du premier message est payée bien avant.
    tick(&mut engine, at(REFILL * 20));
    let short = run(
        &mut engine,
        ids.get(..window - 1).unwrap_or_default().to_vec(),
    );

    assert_eq!(
        full.last(),
        Some(&Item::Sync(reply.clone())),
        "derrière ses opérations"
    );
    assert_eq!(full.len(), window + 1, "toute la fenêtre, puis la requête");
    assert_eq!(
        short.first(),
        Some(&Item::Sync(reply)),
        "sous la fenêtre : sa priorité"
    );
}

#[test]
fn the_window_of_a_link_is_forgotten_when_it_goes_down_and_up() {
    let (mut engine, handles) = sender(1, 64);
    let ids = routine_ops(&mut engine, 1..=2);
    open_sender(&mut engine);
    script(&handles, Ok(step(ids, Vec::new())));
    let frames =
        |engine: &mut Node<Spy>| sends(&receive(engine, flash_message(), NOW).expect("ok")).len();
    assert_eq!(frames(&mut engine), 2);
    assert_eq!(frames(&mut engine), 0, "la dette reste due");

    link_down(&mut engine, LINK);
    open_sender(&mut engine);

    assert_eq!(frames(&mut engine), 2);
}

fn missing(tags: std::ops::Range<u8>) -> Vec<OpId> {
    tags.map(|tag| OpId([tag; 32])).collect()
}

fn prefixes(ids: &[OpId]) -> Vec<ParentPrefix> {
    ids.iter().map(OpId::prefix).collect()
}

#[test]
fn the_requested_identifiers_stop_at_the_window_cap_and_the_next_window_starts_again() {
    let (mut engine, handles) = sender(2, 5);
    let ids = missing(1..11);

    open_sender(&mut engine);
    let first = deliver_step(&mut engine, &handles, step(Vec::new(), ids[..4].to_vec()));
    let second = deliver_step(&mut engine, &handles, step(Vec::new(), ids[4..8].to_vec()));
    let third = deliver_step(&mut engine, &handles, step(Vec::new(), ids[8..].to_vec()));
    let waited = tick(&mut engine, at(REFILL));
    let next = deliver_step(&mut engine, &handles, step(Vec::new(), ids[4..].to_vec()));

    assert_eq!(first, vec![Item::Request(prefixes(&ids[..4]))]);
    assert_eq!(
        second,
        vec![Item::Request(prefixes(&ids[4..5]))],
        "un seul reste"
    );
    assert_eq!(third, vec![], "plus d'identifiant : le message attend");
    assert_eq!(
        sent(&engine, &waited),
        vec![Item::Request(prefixes(&ids[8..]))],
        "le message en attente passe d'abord"
    );
    assert_eq!(
        next,
        vec![Item::Request(prefixes(&ids[4..7]))],
        "ce qui reste de la rafale"
    );
}

#[test]
fn a_peer_chaining_messages_cannot_make_us_request_past_the_cap() {
    let (mut engine, handles) = sender(2, 20);
    open_sender(&mut engine);
    script(&handles, Ok(step(Vec::new(), missing(1..9))));

    let mut asked = 0;
    for _ in 0..16 {
        let output = receive(&mut engine, flash_message(), NOW).expect("ok");
        for item in sent(&engine, &output) {
            if let Item::Request(list) = item {
                asked += list.len();
            }
        }
    }

    assert_eq!(asked, 20);
}

#[test]
fn the_requested_identifiers_come_back_after_a_link_down_and_up() {
    let (mut engine, handles) = sender(2, 3);
    let ids = missing(1..4);
    open_sender(&mut engine);
    let full = deliver_step(&mut engine, &handles, step(Vec::new(), ids.clone()));
    assert_eq!(full, vec![Item::Request(prefixes(&ids))]);

    link_down(&mut engine, LINK);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    let again = deliver_step(&mut engine, &handles, step(Vec::new(), ids.clone()));

    assert_eq!(again, vec![Item::Request(prefixes(&ids))]);
}

fn cut_session(to_send: bool) -> Vec<u64> {
    let (reconciler, handles) = spy();
    let mut config = spaced(1_000, 4_000);
    config.sync_messages_per_tick = NonZeroUsize::new(2).expect("non nul");
    config.sync_frames_per_tick = NonZeroUsize::MIN;
    config.sync_requests_per_tick = NonZeroUsize::new(2).expect("non nul");
    let mut engine = node_with(A_SEED, reconciler, config);
    engine.set_link_frame_budget(LINK, FrameBudget(2 * op_body_len()));
    let ids = routine_ops(&mut engine, 1..=4);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(ReconcileStep::default()));
    for _ in 0..3 {
        receive(&mut engine, flash_message(), NOW).expect("ok");
    }
    let wanted = if to_send {
        step(ids, Vec::new())
    } else {
        step(Vec::new(), missing(1..5))
    };
    script(&handles, Ok(wanted));
    tick(&mut engine, at(1_000));
    receive(&mut engine, flash_message(), at(1_000)).expect("ok");
    script(&handles, Ok(ReconcileStep::default()));
    openings(&mut engine, &handles, 1_500, 4_000, true)
}

#[test]
fn a_session_whose_operations_exceed_the_byte_burst_is_not_vain() {
    assert_eq!(cut_session(true), vec![2_000, 3_000, 4_000]);
}

#[test]
fn a_session_whose_requests_were_all_cut_by_the_cap_is_not_vain() {
    assert_eq!(cut_session(false), vec![2_000, 3_000, 4_000]);
}

#[test]
fn a_gap_wider_than_the_byte_burst_closes_without_waiting_for_a_period() {
    let mut config = EngineConfig::default();
    config.sync_frames_per_tick = NonZeroUsize::MIN;
    config.sync_requests_per_tick = NonZeroUsize::MIN;
    let mut a = node_with(A_SEED, RangeReconciler::default(), config);
    let mut b = node_with(B_SEED, RangeReconciler::default(), config);
    for index in 0..6_u8 {
        let when = at(u64::from(index));
        write_bytes(&mut a, &entity_of(index), Priority::Routine, &[1], when);
        write_bytes(
            &mut b,
            &entity_of(index + 10),
            Priority::Routine,
            &[2],
            when,
        );
    }

    let run = run_lossy(&mut a, &mut b, |_, _| false);

    assert!(run.quiet);
    assert_eq!(ids(&a), ids(&b));
    assert_eq!(ids(&a).len(), 12);
}

#[test]
fn a_child_with_a_smaller_hlc_than_its_parent_is_sent_after_it_and_grants_it_urgency() {
    let (mut engine, handles) = sender(5, 64);
    let routine = routine_ops(&mut engine, 1..=6);
    let author = signer(B_SEED);
    let entity = name(&entity_of(30));
    let parent_op = Operation::new(
        entity.clone(),
        Vec::new(),
        mx_core::Hlc::from_raw(REFERENCE_HLC + (10_000 << 16)),
        author.public_key(),
        Priority::Routine,
        set(&[30]),
    )
    .expect("parent valide");
    let parent_env = sealed(&parent_op, B_SEED);
    let parent_id = open(parent_env.clone()).expect("parent vérifié").id();
    let child_op = Operation::new(
        entity,
        vec![parent_id],
        mx_core::Hlc::from_raw(REFERENCE_HLC),
        author.public_key(),
        Priority::Flash,
        set(&[31]),
    )
    .expect("enfant valide");
    let child_env = sealed(&child_op, B_SEED);
    let child_id = open(child_env.clone()).expect("enfant vérifié").id();
    assert!(
        child_op.hlc() < parent_op.hlc(),
        "précondition : HLC(enfant) < HLC(parent)"
    );

    let other_link = LinkId(9);
    open_link_at(&mut engine, other_link, id_of(B_SEED), NOW);
    for env in [parent_env, child_env] {
        let frame = encode_envelope_frame(&env, 1_200).expect("encodage");
        engine
            .handle(Event::FrameReceived {
                from: other_link,
                peer: id_of(B_SEED),
                frame,
                now: host(NOW),
            })
            .expect("ingestion");
    }

    open_sender(&mut engine);
    deliver_step(&mut engine, &handles, step(routine, Vec::new()));

    let waiting = deliver_step(
        &mut engine,
        &handles,
        step(vec![child_id, parent_id], Vec::new()),
    );
    let paid = tick(&mut engine, at(REFILL * 2));
    let emitted = sent(&engine, &paid);

    assert_eq!(
        waiting,
        vec![],
        "le message précédent doit encore ses octets"
    );

    assert_eq!(
        emitted,
        vec![Item::Op(30), Item::Op(31)],
        "le parent Routine hérite de l'urgence et part avant son enfant Flash malgré HLC(enfant) < HLC(parent)"
    );
}

/// Ordonnanceur qui ajoute à chaque trame de réconciliation deux éléments au corps illisible :
/// une enveloppe et un indice de nom.
#[derive(Clone, Default)]
struct AddsUnreadableItems(LinkScheduler);

impl Scheduler for AddsUnreadableItems {
    fn next_frame_claimed(&self) -> bool {
        self.0.next_frame_claimed()
    }

    fn enqueue(&mut self, item: Outgoing) {
        self.0.enqueue(item);
    }

    fn promote(&mut self, id: &OpId, to: Priority) {
        self.0.promote(id, to);
    }

    fn next_frame(&mut self, budget_bytes: usize) -> Option<Frame> {
        let mut frame = self.0.next_frame(budget_bytes)?;
        let body = match frame.bytes.split_first() {
            Some((&TYPE_SYNC, body)) => body.to_vec(),
            _ => return Some(frame),
        };
        let len = u16::try_from(body.len()).expect("courte").to_be_bytes();
        frame.bytes = [TYPE_COMPOSITE, TYPE_SYNC].to_vec();
        frame.bytes.extend(len);
        frame.bytes.extend(body);
        for tag in [TYPE_ENVELOPE, TYPE_NAME_HINT] {
            frame.bytes.extend([tag, 0, 1, 0xff]);
        }
        Some(frame)
    }
}

#[test]
fn a_sent_frame_is_noted_without_decoding_the_bodies_of_its_other_items() {
    let (reconciler, handles) = spy();
    let mut engine = Engine::with_policies_and_access(
        MemStore::new(),
        signer(A_SEED),
        registry_enrolling(&[key(A_SEED), key(B_SEED)]),
        periodic(Millis(1_000)),
        AddsUnreadableItems::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
    .with_reconciler(reconciler);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    assert_eq!(initiated(&handles), 1);

    engine
        .handle(Event::Tick {
            now: host(at(1_000)),
        })
        .expect("tick");

    assert_eq!(
        initiated(&handles),
        2,
        "une requête restée \"en file\" ne serait jamais rouverte"
    );
}

const MINUTE: u64 = 60_000;

/// Réglages à deux jetons par seconde pour les messages.
fn two_messages_a_second() -> EngineConfig {
    let mut config = EngineConfig::default();
    config.sync_messages_per_tick = NonZeroUsize::new(2).expect("non nul");
    config.sync_refill = Millis(1_000);
    config.link_credit_frames = None;
    config
}

/// Un pair répète `frame` sans relâche pendant une minute, face à un hôte qui envoie un
/// `Tick` dès que `next_deadline` est atteinte et rend aussitôt le crédit. Rend ce que le nœud a
/// émis.
fn repeat_for_a_minute<R: Reconciler>(engine: &mut Node<R>, frame: &Frame) -> Vec<Frame> {
    cycle_for_a_minute(engine, std::slice::from_ref(frame))
}

/// Comme [`repeat_for_a_minute`], avec les trames de `frames` à tour de rôle.
fn cycle_for_a_minute<R: Reconciler>(engine: &mut Node<R>, frames: &[Frame]) -> Vec<Frame> {
    let mut frames = frames.iter().cycle();
    let mut emitted = Vec::new();
    for millis in (0..MINUTE).step_by(10) {
        let now = at(millis);
        if engine.next_deadline().is_some_and(|due| due <= now) {
            emitted.extend(sends(&tick(engine, now)));
        }
        let frame = frames.next().expect("une trame au moins").clone();
        emitted.extend(sends(&receive(engine, frame, now).expect("réception")));
        // Le transport a tout émis : le crédit revient.
        let ready = engine.handle(Event::LinkReady {
            link: LINK,
            bytes: ReleasedBytes(1_000_000),
            now: host(now),
        });
        emitted.extend(sends(&ready.expect("LinkReady")));
    }
    emitted
}

fn operations_in(frames: &[Frame]) -> u64 {
    frames
        .iter()
        .flat_map(items)
        .filter(|item| matches!(item, FrameBody::Envelope(_) | FrameBody::CompressedUnit(_)))
        .count() as u64
}

/// Deux d'avance, puis deux par seconde.
fn assert_at_the_rate(count: usize, what: &str) {
    assert!((115..=122).contains(&count), "{what} : {count}");
}

#[test]
fn a_repeated_reconciliation_message_is_handled_at_the_fixed_rate_over_a_minute() {
    let (reconciler, handles) = spy();
    let mut engine = node_with(A_SEED, reconciler, two_messages_a_second());
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(ReconcileStep::default()));

    repeat_for_a_minute(&mut engine, &flash_message());

    assert_at_the_rate(handles.probe.borrow().handled.len(), "messages traités");
}

fn parents_frame(id: OpId) -> Frame {
    let request = ParentsRequest::new(vec![id.prefix()], Vec::new()).expect("demande");
    encode_parents_request_frame(&request, 200).expect("tient")
}

#[test]
fn a_repeated_parents_request_is_answered_at_the_fixed_rate_over_a_minute() {
    let mut engine = node_with(A_SEED, RangeReconciler::default(), two_messages_a_second());
    let held = written_id(&write(&mut engine, FIRST, Priority::Flash, 1, NOW));
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);

    let emitted = repeat_for_a_minute(&mut engine, &parents_frame(held));

    let answers = emitted
        .iter()
        .flat_map(items)
        .filter(|item| matches!(item, FrameBody::Envelope(_) | FrameBody::CompressedUnit(_)))
        .count();
    assert_at_the_rate(answers, "réponses");
}

#[test]
fn a_flooded_link_leaves_the_bucket_of_another_link_full() {
    let (reconciler, handles) = spy();
    let mut engine = node_with(A_SEED, reconciler, two_messages_a_second());
    let other = LinkId(5);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    open_link_at(&mut engine, other, id_of(B_SEED), NOW);
    script(&handles, Ok(ReconcileStep::default()));
    for _ in 0..10 {
        receive(&mut engine, flash_message(), NOW).expect("ok");
    }
    assert_eq!(handles.probe.borrow().handled.len(), 2);

    for _ in 0..2 {
        receive_from(&mut engine, other, id_of(B_SEED), flash_message(), NOW).expect("ok");
    }

    assert_eq!(handles.probe.borrow().handled.len(), 4);
}

#[test]
fn a_waiting_message_announces_the_next_token_and_never_the_current_instant() {
    let (reconciler, handles) = spy();
    let mut engine = node_with(A_SEED, reconciler, two_messages_a_second());
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(ReconcileStep::default()));
    for _ in 0..3 {
        receive(&mut engine, flash_message(), NOW).expect("ok");
    }

    assert_eq!(engine.next_deadline(), Some(at(500)));
}

#[test]
fn a_repeated_message_gets_operations_at_the_fixed_byte_rate_over_a_minute() {
    let (mut engine, handles) = sender(2, 64);
    let ids = routine_ops(&mut engine, 1..=2);
    open_sender(&mut engine);
    script(&handles, Ok(step(ids, Vec::new())));

    let emitted = repeat_for_a_minute(&mut engine, &flash_message());

    // Deux opérations d'avance, puis deux par remplissage.
    let count = operations_in(&emitted);
    let expected = 2 * (MINUTE / REFILL);
    assert!(
        (expected..=expected + 2).contains(&count),
        "opérations : {count}"
    );
}

#[test]
fn a_repeated_message_gets_identifiers_requested_at_the_fixed_rate_over_a_minute() {
    let (reconciler, handles) = spy();
    let mut config = two_messages_a_second();
    config.sync_messages_per_tick = NonZeroUsize::new(100_000).expect("non nul");
    config.sync_requests_per_tick = NonZeroUsize::new(2).expect("non nul");
    let mut engine = node_with(A_SEED, reconciler, config);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(&handles, Ok(step(Vec::new(), missing(1..3))));

    let emitted = repeat_for_a_minute(&mut engine, &flash_message());

    let requested: usize = emitted
        .iter()
        .flat_map(items)
        .map(|item| match item {
            FrameBody::ParentsRequest(request) => request.prefixes().len(),
            _ => 0,
        })
        .sum();
    assert_at_the_rate(requested, "identifiants demandés");
}

/// Au plus huit `Tick` au même instant : au-delà, le moteur annonce un travail qu'il ne fait pas,
/// et un hôte qui suit `next_deadline` tourne sans avancer.
fn assert_the_instant_is_left(engine: &mut Node<Spy>, now: UnixMillis) {
    for _ in 0..8 {
        if engine.next_deadline().is_none_or(|due| due > now) {
            return;
        }
        tick(engine, now);
    }
    panic!(
        "échéance toujours à l'instant courant : {:?}",
        engine.next_deadline()
    );
}

#[test]
fn a_frame_budget_larger_than_the_byte_burst_does_not_hold_the_host_at_the_current_instant() {
    let (reconciler, handles) = spy();
    let mut engine = node(A_SEED, reconciler);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    engine.set_link_frame_budget(LINK, FrameBudget(usize::MAX));
    script(&handles, Ok(ReconcileStep::default()));

    receive(&mut engine, flash_message(), NOW).expect("ok");

    assert_the_instant_is_left(&mut engine, NOW);
    assert_eq!(handles.probe.borrow().handled.len(), 1);
}

#[test]
fn an_urgent_message_behind_an_unpaid_debt_waits_without_holding_the_host_at_the_current_instant() {
    let (mut engine, handles) = sender(2, 64);
    let ids = routine_ops(&mut engine, 1..=3);
    open_sender(&mut engine);
    deliver_step(&mut engine, &handles, step(ids, Vec::new()));
    let before = handles.probe.borrow().handled.len();

    deliver_step(&mut engine, &handles, ReconcileStep::default());

    assert_the_instant_is_left(&mut engine, NOW);
    assert_eq!(handles.probe.borrow().handled.len(), before);
}

#[test]
fn an_urgent_message_waits_for_the_bytes_the_previous_urgent_one_still_owes() {
    let (mut engine, handles) = sender(2, 64);
    let ids = routine_ops(&mut engine, 1..=5);
    open_sender(&mut engine);
    script(&handles, Ok(step(ids, Vec::new())));
    let handled = || handles.probe.borrow().handled.len();

    receive(&mut engine, flash_message(), NOW).expect("ok");
    receive(&mut engine, flash_message(), NOW).expect("ok");

    // Trois opérations dues et deux d'avance, à deux par remplissage.
    let repaid = 5 * REFILL / 2;
    assert_eq!(engine.next_deadline(), Some(at(repaid)));
    tick(&mut engine, at(repaid - 1));
    assert_eq!(handled(), 1);
    tick(&mut engine, at(repaid));
    assert_eq!(handled(), 2);
}

#[test]
fn a_parents_request_does_not_wait_for_the_bytes_a_message_still_owes() {
    let (mut engine, handles) = sender(2, 64);
    let ids = routine_ops(&mut engine, 1..=5);
    open_sender(&mut engine);
    deliver_step(&mut engine, &handles, step(ids.clone(), Vec::new()));

    let output = receive(&mut engine, parents_frame(ids[0]), NOW).expect("ok");

    assert_eq!(operations_in(&sends(&output)), 1);
}

#[test]
fn a_new_frame_budget_forgets_the_bytes_owed_and_the_same_one_keeps_them() {
    let (mut engine, handles) = sender(2, 64);
    let ids = routine_ops(&mut engine, 1..=5);
    open_sender(&mut engine);
    deliver_step(&mut engine, &handles, step(ids, Vec::new()));
    let handled = || handles.probe.borrow().handled.len();
    let before = handled();

    engine.set_link_frame_budget(LINK, FrameBudget(2 * op_body_len()));
    deliver_step(&mut engine, &handles, ReconcileStep::default());
    assert_eq!(handled(), before, "même budget : la dette reste due");

    engine.set_link_frame_budget(LINK, FrameBudget(3 * op_body_len()));
    deliver_step(&mut engine, &handles, ReconcileStep::default());
    tick(&mut engine, NOW);
    assert!(handled() > before, "seaux repartis pleins");
}

#[test]
fn a_message_over_the_byte_burst_is_not_truncated_routine_operations_included() {
    let (mut engine, handles) = sender(2, 64);
    let chain: Vec<OpId> = (1..=5)
        .map(|tag| written_id(&write(&mut engine, FIRST, Priority::Routine, tag, NOW)))
        .collect();
    open_sender(&mut engine);

    let first = deliver_step(&mut engine, &handles, step(chain, Vec::new()));

    assert_eq!(first, (1..=5).map(Item::Op).collect::<Vec<_>>());
}

#[test]
fn the_bytes_taken_beyond_the_burst_are_repaid_before_the_next_message() {
    let (mut engine, handles) = sender(2, 64);
    let ids = routine_ops(&mut engine, 1..=5);
    open_sender(&mut engine);
    script(&handles, Ok(step(ids, Vec::new())));

    let emitted = repeat_for_a_minute(&mut engine, &flash_message());

    // Cinq opérations par message : trois sont dues, puis deux d'avance, à deux par remplissage.
    // Un message toutes les cinq moitiés de remplissage.
    let count = operations_in(&emitted);
    assert_eq!(count % 5, 0, "des messages entiers : {count}");
    let expected = 5 * (MINUTE / (5 * REFILL / 2));
    assert!(
        (expected..=expected + 10).contains(&count),
        "opérations : {count}, attendu {expected}"
    );
}

/// Un nœud qui tient `count` opérations, chacune sur son entité, et la demande de chacune.
fn holding(count: u8) -> (Node<RangeReconciler>, Vec<Frame>) {
    let mut engine = node_with(A_SEED, RangeReconciler::default(), two_messages_a_second());
    let requests = (0..count)
        .map(|index| {
            parents_frame(written_id(&write(
                &mut engine,
                &entity_of(index),
                Priority::Flash,
                index,
                NOW,
            )))
        })
        .collect();
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    (engine, requests)
}

#[test]
fn a_request_that_must_wait_joins_a_waiting_one_instead_of_being_dropped() {
    let (mut engine, requests) = holding(18);

    let mut emitted = Vec::new();
    for request in requests {
        emitted.extend(sends(&receive(&mut engine, request, NOW).expect("ok")));
    }
    // Les réponses partent une trame par `Tick`.
    for millis in (0..8_000).step_by(10) {
        if engine.next_deadline().is_some_and(|due| due <= at(millis)) {
            emitted.extend(sends(&tick(&mut engine, at(millis))));
        }
        let ready = engine.handle(Event::LinkReady {
            link: LINK,
            bytes: ReleasedBytes(1_000_000),
            now: host(at(millis)),
        });
        emitted.extend(sends(&ready.expect("LinkReady")));
    }

    // Deux demandes servies sur-le-champ, puis deux demandes en attente de huit références.
    assert_eq!(operations_in(&emitted), 18);
}

#[test]
fn a_peer_asking_for_ever_different_operations_stays_at_the_rate_over_a_minute() {
    let (mut engine, requests) = holding(64);

    let emitted = cycle_for_a_minute(&mut engine, &requests);

    // Deux d'avance puis deux demandes par seconde, de huit références au plus.
    let count = operations_in(&emitted);
    let most = (2 + 2 * MINUTE / 1_000) * 8;
    assert!(
        (most / 2..=most).contains(&count),
        "réponses : {count} sur {most} au plus"
    );
}

#[test]
fn a_repeated_message_on_a_link_without_credit_queues_each_operation_once() {
    assert_each_operation_is_queued_once(sender(2, 64));
}

#[test]
fn a_repeated_message_on_a_class_0_link_without_credit_queues_each_operation_once() {
    assert_each_operation_is_queued_once(sender_in(EngineConfig::class_0(), 2));
}

/// Le nœud, dont une trame tient deux opérations, reçoit une minute le même message sans que le
/// crédit revienne.
fn assert_each_operation_is_queued_once((mut engine, handles): (Node<Spy>, Handles)) {
    let ids = routine_ops(&mut engine, 1..=5);
    open_sender(&mut engine);
    script(&handles, Ok(step(ids, Vec::new())));

    let mut emitted = Vec::new();
    for millis in (0..MINUTE).step_by(10) {
        let now = at(millis);
        if engine.next_deadline().is_some_and(|due| due <= now) {
            emitted.extend(sends(&tick(&mut engine, now)));
        }
        emitted.extend(sends(
            &receive(&mut engine, flash_message(), now).expect("ok"),
        ));
    }
    let processed = handles.probe.borrow().handled.len();
    engine.set_link_credit_frames(LINK, None);
    emitted.extend(sends(&tick(&mut engine, at(MINUTE))));

    assert!(processed > 100, "le message est bien rejoué : {processed}");
    // Les quatre trames de crédit du départ, puis au plus une fois chacune des cinq opérations.
    assert!(
        operations_in(&emitted) <= 8 + 5,
        "opérations : {}",
        operations_in(&emitted)
    );
}

#[test]
fn a_repeated_message_on_a_link_without_credit_queues_each_reply_and_request_once() {
    assert_each_reply_and_request_is_queued_once(EngineConfig::default());
}

#[test]
fn a_repeated_message_on_a_class_0_link_without_credit_queues_each_reply_and_request_once() {
    assert_each_reply_and_request_is_queued_once(EngineConfig::class_0());
}

fn assert_each_reply_and_request_is_queued_once(config: EngineConfig) {
    let (reconciler, handles) = spy();
    let mut engine = node_with(A_SEED, reconciler, config);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    script(
        &handles,
        Ok(ReconcileStep {
            reply: Some(peer_message(Priority::Immediate)),
            to_send: Vec::new(),
            to_request: missing(1..9),
        }),
    );

    let mut emitted = Vec::new();
    for millis in (0..MINUTE).step_by(10) {
        let now = at(millis);
        if engine.next_deadline().is_some_and(|due| due <= now) {
            emitted.extend(sends(&tick(&mut engine, now)));
        }
        emitted.extend(sends(
            &receive(&mut engine, flash_message(), now).expect("ok"),
        ));
    }
    let processed = handles.probe.borrow().handled.len();
    engine.set_link_credit_frames(LINK, None);
    emitted.extend(sends(&tick(&mut engine, at(MINUTE))));

    assert!(processed > 100, "le message est bien rejoué : {processed}");
    let queued = emitted
        .iter()
        .flat_map(items)
        .filter(|item| matches!(item, FrameBody::Sync(_) | FrameBody::ParentsRequest(_)))
        .count();
    // Les trames de crédit du départ, puis une réponse et les quelques découpes des demandes.
    assert!(queued <= 30, "réponses et demandes : {queued}");
}

const Y_SEED: [u8; 32] = [0x44; 32];

fn fleet() -> [PublicKey; 4] {
    [key(A_SEED), key(B_SEED), key(X_SEED), key(Y_SEED)]
}

fn deliver_to(node: &mut Node<RangeReconciler>, op: &Operation, seed: [u8; 32]) -> Output {
    let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    receive_from(node, LinkId(9), id_of(seed), frame, NOW).expect("réception")
}

fn kept_payload(node: &Node<RangeReconciler>) -> Option<Vec<u8>> {
    let held = node.store().latest_obs(&name(OBS)).expect("journal");
    held.map(|op| op.op().payload().to_vec())
}

/// Trames de `side` qui portent une opération.
fn operation_frames(transcript: &Transcript, side: Side) -> usize {
    transcript
        .iter()
        .filter(|(from, frame)| {
            *from == side
                && items(frame).iter().any(|body| {
                    matches!(body, FrameBody::Envelope(_) | FrameBody::CompressedUnit(_))
                })
        })
        .count()
}

/// L'`obs` honnête, plus ancienne que la retirée, est rangée par le nœud informé puis redonnée
/// par la réconciliation à un nœud qui ne l'a pas.
#[test]
fn an_obs_stored_after_a_revocation_is_given_to_a_node_that_lacks_it() {
    for budget in [None, Some(FrameBudget(1_200))] {
        let make = |seed| {
            let registry = registry_enrolling(&fleet());
            node_in(
                registry,
                seed,
                RangeReconciler::default(),
                EngineConfig::default(),
            )
        };
        let (mut a, mut b) = (make(A_SEED), make(B_SEED));
        if let Some(budget) = budget {
            a.set_link_frame_budget(LINK, budget);
            b.set_link_frame_budget(LINK, budget);
        }
        let revoked = obs_at(X_SEED, OBS, REFERENCE_HLC + 100, vec![1]);
        deliver_to(&mut a, &revoked, X_SEED);
        let revocation =
            crate::support::revocation_op(&key(X_SEED), REFERENCE_HLC + 50, 2_000, vec![]);
        deliver_to(&mut a, &revocation, ADMIN_SEED);
        let honest = obs_at(Y_SEED, OBS, REFERENCE_HLC + 70, vec![2]);
        assert!(matches!(
            deliver_to(&mut a, &honest, Y_SEED).ingestions.as_slice(),
            [Ingestion::Inserted(_)]
        ));

        link_up(&mut a, &mut b, NOW);

        assert_eq!(kept_payload(&b), Some(vec![2]), "{budget:?}");
    }
}

/// Le nœud informé a enlevé l'`obs` retirée : il la redemande à un voisin qui ignore la
/// révocation, et la refuse à chaque échange. Les demandes cessent quand ce voisin l'apprend.
#[test]
fn an_uninformed_neighbour_is_asked_for_the_removed_obs_until_it_learns_the_revocation() {
    for (label, config) in [
        ("défaut", EngineConfig::default()),
        ("classe 0 informée", EngineConfig::class_0()),
    ] {
        let revocation =
            crate::support::revocation_op(&key(X_SEED), REFERENCE_HLC + 50, 2_000, vec![]);
        let mut informed = registry_enrolling(&fleet());
        informed
            .admit(&verified(&revocation, ADMIN_SEED))
            .expect("révocation");
        let mut a = node_in(informed, A_SEED, RangeReconciler::default(), config);
        // Le voisin garde le profil par défaut : en mode feuille, il ne relaierait pas l'`obs`.
        let mut b = node_in(
            registry_enrolling(&fleet()),
            B_SEED,
            RangeReconciler::default(),
            EngineConfig::default(),
        );
        deliver_to(
            &mut b,
            &obs_at(X_SEED, OBS, REFERENCE_HLC + 100, vec![1]),
            X_SEED,
        );

        let mut transcript = link_up(&mut a, &mut b, NOW);
        for step in 1..=120 {
            transcript.extend(tick_both(&mut a, &mut b, at(step * 30_000)));
        }
        let asked = operation_frames(&transcript, Side::B);
        let bytes: usize = transcript.iter().map(|(_, frame)| frame.bytes.len()).sum();
        eprintln!("{label} : {asked} envois refusés, {bytes} octets en une heure");
        assert_eq!(kept_payload(&a), None, "jamais reprise");
        // Une demande par échange, sans recul de la période : environ une par `Tick` de 30 s.
        assert!((20..=240).contains(&asked), "{label} : {asked}");

        deliver_to(&mut b, &revocation, ADMIN_SEED);
        let mut later = Vec::new();
        for step in 121..=240 {
            later.extend(tick_both(&mut a, &mut b, at(step * 30_000)));
        }
        assert_eq!(kept_payload(&b), None, "{label}");
        assert_eq!(operation_frames(&later, Side::B), 0, "{label}");
    }
}

/// Sous budget, les `obs` retirées quittent le journal au fil des `Tick` : chaque retrait ramène
/// la période à sa base, au lieu de la laisser s'allonger entre deux.
#[test]
fn each_removal_brings_the_reconciliation_period_back_to_its_base() {
    let (reconciler, handles) = spy();
    let mut config = spaced(1_000, 60_000);
    config.max_recalc_per_tick = NonZeroUsize::new(1);
    let mut engine = node_in(registry_enrolling(&fleet()), A_SEED, reconciler, config);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    for index in 0..40 {
        let entity = format!("/t1/c42/obs/track/{index:04x}");
        let obs = obs_at(X_SEED, &entity, REFERENCE_HLC + 100, vec![1]);
        let frame = encode_envelope_frame(&sealed(&obs, X_SEED), 400).expect("tient");
        receive_from(&mut engine, LinkId(9), id_of(X_SEED), frame, NOW).expect("obs");
    }
    let revocation = crate::support::revocation_op(&key(X_SEED), 0, 2_000, vec![]);
    let frame = encode_envelope_frame(&sealed(&revocation, ADMIN_SEED), 400).expect("tient");
    receive_from(&mut engine, LinkId(9), id_of(ADMIN_SEED), frame, NOW).expect("révocation");
    assert_eq!(engine.awaiting_recalc(), 40);
    // Chaque réponse du pair finit une session vaine, qui sans retrait double la période.
    script(&handles, Ok(step(vec![ghost()], Vec::new())));

    let opened = openings(&mut engine, &handles, 500, 20_000, true);

    assert_eq!(engine.awaiting_recalc(), 0);
    let widest = opened.windows(2).map(|pair| pair[1] - pair[0]).max();
    assert!(widest <= Some(2_000), "{opened:?}");
}
