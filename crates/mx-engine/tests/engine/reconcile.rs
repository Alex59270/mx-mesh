use std::cell::RefCell;
use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{Millis, NodeId, OpId, ParentPrefix, Priority, PublicKey, UnixMillis};
use mx_crypto::{open, open_compressed, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_sync_frame, Action, Engine, EngineConfig,
    EngineError, Event, FrameBody, FrameBudget, FrameError, HostTime, Ingestion, LinkId, Output,
    Refusal, RetryLimit, DEFAULT_SYNC_MESSAGES_PER_TICK, DEFAULT_SYNC_PERIOD,
};
use mx_ports::{
    AllowAll, Frame, LocalWrite, ReconcileError, ReconcileStep, Reconciler, Signer, Store,
    StoreError, SyncMessage,
};
use mx_sched::LinkScheduler;
use mx_store_mem::MemStore;
use mx_sync::{message_priority, NaiveHeads, RangeReconciler};

use crate::support::{
    enrolment_op, host, name, obs_at, open_link_at, registry_enrolling, sealed, set, signer,
    stored_ops, Observer, ADMIN_SEED, REFERENCE_HLC,
};

type Node<R> =
    Engine<MemStore, Ed25519Signer, AllowAll, LinkScheduler, mx_custody::StaticPolicy, R>;

const LINK: LinkId = LinkId(4);
const A_SEED: [u8; 32] = [0x11; 32];
const B_SEED: [u8; 32] = [0x22; 32];
const FIRST: &str = "/t1/c42/state/track/7f3a";
const SECOND: &str = "/t1/c42/state/track/7f3b";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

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
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority,
                payload: set(payload),
            },
            now: host(now),
        })
        .expect("écriture locale")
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
            log.push((Side::A, frame.clone()));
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
            log.push((Side::B, frame.clone()));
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
    let mut a = node(A_SEED, NaiveHeads::new(4));
    let mut b = node(B_SEED, NaiveHeads::new(4));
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

    write(&mut a, FIRST, Priority::Flash, 2, at(1));
    let lost = sends(&tick(&mut a, at(1)));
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
    let observer = Observer {
        keys: vec![key(A_SEED), key(B_SEED)],
        names: vec![name(FIRST), name(SECOND)],
        store: engine.store(),
    };
    let tag = |op: &mx_core::Operation| Item::Op(op.payload().last().copied().unwrap_or(0));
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
fn a_link_handles_at_most_the_work_cap_of_reconciliation_messages_per_tick() {
    let (reconciler, handles) = spy();
    let mut config = EngineConfig::default();
    config.sync_messages_per_tick = NonZeroUsize::new(3).expect("non nul");
    let mut engine = node_with(A_SEED, reconciler, config);
    let other = LinkId(5);
    open_link_at(&mut engine, LINK, id_of(B_SEED), NOW);
    open_link_at(&mut engine, other, id_of(B_SEED), NOW);
    script(&handles, Ok(ReconcileStep::default()));
    let handled = || handles.probe.borrow().handled.len();

    for _ in 0..10 {
        receive(&mut engine, flash_message(), NOW).expect("ok");
    }
    assert_eq!(handled(), 3, "plafond d'une fenêtre");

    for _ in 0..10 {
        receive_from(&mut engine, other, id_of(B_SEED), flash_message(), NOW).expect("ok");
    }
    assert_eq!(handled(), 6, "chaque lien a sa fenêtre");

    tick(&mut engine, at(1));
    for _ in 0..10 {
        receive(&mut engine, flash_message(), at(1)).expect("ok");
    }
    assert_eq!(handled(), 9, "la fenêtre suivante repart de zéro");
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
    let class_0 = EngineConfig::class_0();
    assert_eq!(class_0.sync_period, Millis(120_000));
    assert_eq!(class_0.sync_messages_per_tick.get(), 4);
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
        tick(engine, at(t));
        if initiated(handles) > before {
            opened.push(t);
        }
        if answer {
            receive(engine, flash_message(), at(t)).expect("réponse du pair");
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

fn revoked_on_one_side(config: &EngineConfig) -> (Node<RangeReconciler>, Node<RangeReconciler>) {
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
    let held = obs_at(X_SEED, OBS, REFERENCE_HLC + 100, vec![1]);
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
    let (mut a, mut b) = revoked_on_one_side(config);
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
