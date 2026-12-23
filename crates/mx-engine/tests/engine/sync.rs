use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use mx_core::{Millis, NodeId, OpId, Priority, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_sync_frame, Action, Engine, EngineConfig, Event,
    FrameBody, FrameBudget, Ingestion, LinkId, Output,
};
use mx_ports::{
    AllowAll, Frame, LocalWrite, ReconcileError, ReconcileStep, Reconciler, Signer, Store,
    StoreError, SyncMessage,
};
use mx_store_mem::MemStore;
use mx_sync::{NaiveHeads, RangeReconciler};
use proptest::prelude::*;

use crate::support::{name, registry_enrolling, set, signer, stored_ops, verified};

type Node<R = RangeReconciler> =
    Engine<MemStore, Ed25519Signer, AllowAll, mx_sched::LinkScheduler, mx_custody::StaticPolicy, R>;

const A_SEED: [u8; 32] = [0x21; 32];
const B_SEED: [u8; 32] = [0x22; 32];
const C_SEED: [u8; 32] = [0x23; 32];
const NOW0: u64 = 1_766_000_000_000;

fn key(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn peer_of(seed: [u8; 32]) -> NodeId {
    NodeId(key(seed).0)
}

fn config(configure: impl FnOnce(&mut EngineConfig)) -> EngineConfig {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    configure(&mut config);
    config
}

fn node(seed: [u8; 32], configure: impl FnOnce(&mut EngineConfig)) -> Node {
    Engine::with_access(
        MemStore::new(),
        signer(seed),
        registry_enrolling(&[key(A_SEED), key(B_SEED), key(C_SEED)]),
        config(configure),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn write<R: Reconciler>(
    engine: &mut Node<R>,
    entity: &str,
    priority: Priority,
    payload: Vec<u8>,
    now: u64,
) -> OpId {
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority,
                payload,
            },
            now: UnixMillis(now),
        })
        .expect("écriture locale");
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("insertion attendue, obtenu {other:?}"),
    }
}

fn state(index: usize) -> String {
    format!("/t1/c42/state/track/{index:04x}")
}

fn obs(index: usize) -> String {
    format!("/t1/c42/obs/track/{index:04x}")
}

fn ids<R: Reconciler>(engine: &Node<R>) -> BTreeSet<OpId> {
    stored_ops(engine.store())
        .iter()
        .map(|op| op.id())
        .collect()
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

fn kinds(frame: &Frame) -> Vec<&'static str> {
    fn kind(body: &FrameBody) -> &'static str {
        match body {
            FrameBody::Sync(_) => "sync",
            FrameBody::ParentsRequest(_) => "demande",
            FrameBody::RegistryFingerprint(_) => "empreinte",
            FrameBody::CustodyAck(_) => "accusé",
            FrameBody::NameHint(_) => "nom",
            FrameBody::Composite(_) => "composite",
            _ => "opération",
        }
    }
    match decode_frame(frame).expect("trame valide") {
        FrameBody::Composite(items) => items.iter().map(kind).collect(),
        body => vec![kind(&body)],
    }
}

fn operations_in(frame: &Frame, resolver: &impl mx_core::Resolver) -> Vec<OpId> {
    let items = match decode_frame(frame).expect("trame valide") {
        FrameBody::Composite(items) => items,
        body => vec![body],
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            FrameBody::CompressedUnit(unit) => mx_crypto::open_compressed(&unit, resolver)
                .ok()
                .map(|op| op.id()),
            FrameBody::Envelope(envelope) => mx_crypto::open(envelope).ok().map(|op| op.id()),
            _ => None,
        })
        .collect()
}

/// Deux nœuds reliés par un lien chacun, avec un câble qui perd ce qu'on lui dit de perdre.
struct Duo<R: Reconciler = RangeReconciler> {
    a: Node<R>,
    b: Node<R>,
    link: LinkId,
    now: u64,
    sent_by_a: Vec<Frame>,
    sent_by_b: Vec<Frame>,
    arrivals_at_b: Vec<OpId>,
    arrivals_at_a: Vec<OpId>,
    lose: Box<dyn FnMut(&Frame) -> bool>,
}

impl<R: Reconciler> Duo<R> {
    fn new(a: Node<R>, b: Node<R>) -> Self {
        Self {
            a,
            b,
            link: LinkId(1),
            now: NOW0,
            sent_by_a: Vec::new(),
            sent_by_b: Vec::new(),
            arrivals_at_b: Vec::new(),
            arrivals_at_a: Vec::new(),
            lose: Box::new(|_| false),
        }
    }

    fn connect(&mut self) {
        let up_a = self
            .a
            .handle(Event::LinkUp {
                link: self.link,
                now: UnixMillis(self.now),
            })
            .expect("LinkUp A");
        let up_b = self
            .b
            .handle(Event::LinkUp {
                link: self.link,
                now: UnixMillis(self.now),
            })
            .expect("LinkUp B");
        self.pump(sends(&up_a), sends(&up_b));
    }

    fn pump(&mut self, mut to_b: Vec<Frame>, mut to_a: Vec<Frame>) {
        self.sent_by_a.extend(to_b.iter().cloned());
        self.sent_by_b.extend(to_a.iter().cloned());
        for _ in 0..2_000 {
            if to_a.is_empty() && to_b.is_empty() {
                return;
            }
            let mut next_to_a = Vec::new();
            let mut next_to_b = Vec::new();
            for frame in std::mem::take(&mut to_b) {
                if (self.lose)(&frame) {
                    continue;
                }
                let output = self
                    .b
                    .handle(Event::FrameReceived {
                        from: self.link,
                        peer: peer_of(A_SEED),
                        frame,
                        now: UnixMillis(self.now),
                    })
                    .expect("réception B");
                record(&mut self.arrivals_at_b, &output);
                next_to_a.extend(sends(&output));
            }
            for frame in std::mem::take(&mut to_a) {
                if (self.lose)(&frame) {
                    continue;
                }
                let output = self
                    .a
                    .handle(Event::FrameReceived {
                        from: self.link,
                        peer: peer_of(B_SEED),
                        frame,
                        now: UnixMillis(self.now),
                    })
                    .expect("réception A");
                record(&mut self.arrivals_at_a, &output);
                next_to_b.extend(sends(&output));
            }
            self.sent_by_a.extend(next_to_b.iter().cloned());
            self.sent_by_b.extend(next_to_a.iter().cloned());
            to_a = next_to_a;
            to_b = next_to_b;
        }
        panic!("les trames ne cessent pas de circuler");
    }

    fn tick(&mut self, advance_ms: u64) {
        self.now += advance_ms;
        let at = UnixMillis(self.now);
        let out_a = self
            .a
            .handle(Event::Tick {
                now: at,
                monotonic: Millis(self.now),
            })
            .expect("Tick A");
        let out_b = self
            .b
            .handle(Event::Tick {
                now: at,
                monotonic: Millis(self.now),
            })
            .expect("Tick B");
        record(&mut self.arrivals_at_a, &out_a);
        record(&mut self.arrivals_at_b, &out_b);
        self.pump(sends(&out_a), sends(&out_b));
    }

    fn run(&mut self, ticks: usize, step_ms: u64) {
        for _ in 0..ticks {
            self.tick(step_ms);
        }
    }

    fn run_until_converged(&mut self, max_ticks: usize, step_ms: u64) -> bool {
        for _ in 0..max_ticks {
            if ids(&self.a) == ids(&self.b) {
                return true;
            }
            self.tick(step_ms);
        }
        ids(&self.a) == ids(&self.b)
    }
}

fn record(arrivals: &mut Vec<OpId>, output: &Output) {
    arrivals.extend(
        output
            .ingestions
            .iter()
            .filter_map(|ingestion| match ingestion {
                Ingestion::Inserted(id) => Some(*id),
                _ => None,
            }),
    );
}

fn duo() -> Duo {
    Duo::new(node(A_SEED, |_| {}), node(B_SEED, |_| {}))
}

fn count(frames: &[Frame], kind: &str) -> usize {
    frames
        .iter()
        .map(|frame| {
            kinds(frame)
                .into_iter()
                .filter(|name| *name == kind)
                .count()
        })
        .sum()
}

#[test]
fn two_nodes_that_were_apart_converge_end_to_end_flash_before_routine() {
    let mut duo = duo();
    let shared = write(&mut duo.a, &state(1), Priority::Routine, set(&[1]), NOW0);
    let shared_op = stored_ops(duo.a.store())
        .into_iter()
        .find(|op| op.id() == shared)
        .expect("écrite");
    duo.b
        .handle(Event::FrameReceived {
            from: LinkId(9),
            peer: peer_of(A_SEED),
            frame: encode_envelope_frame(&shared_op.to_envelope(), 400).expect("tient"),
            now: UnixMillis(NOW0),
        })
        .expect("réception");
    let last = write(
        &mut duo.a,
        &state(1),
        Priority::Routine,
        set(&[2]),
        NOW0 + 10,
    );
    let routine: Vec<OpId> = (2..8)
        .map(|index| {
            write(
                &mut duo.a,
                &state(index),
                Priority::Routine,
                set(&[3]),
                NOW0 + 20,
            )
        })
        .collect();
    let flash = write(
        &mut duo.a,
        &state(20),
        Priority::Flash,
        set(&[4]),
        NOW0 + 30,
    );
    write(
        &mut duo.a,
        &obs(1),
        Priority::Routine,
        vec![5; 8],
        NOW0 + 40,
    );
    for index in 30..34 {
        write(
            &mut duo.b,
            &state(index),
            Priority::Routine,
            set(&[6]),
            NOW0 + 50,
        );
    }
    assert_ne!(ids(&duo.a), ids(&duo.b));

    duo.connect();
    assert!(duo.run_until_converged(300, 1_000));

    assert_eq!(ids(&duo.a).len(), 1 + 1 + 6 + 1 + 1 + 4);
    assert!(
        ids(&duo.b).contains(&last),
        "dernière écriture sans descendant"
    );
    let position = |id: &OpId| duo.arrivals_at_b.iter().position(|seen| seen == id);
    let flash_at = position(&flash).expect("la Flash arrive");
    for id in routine.iter().chain([&last]) {
        assert!(
            flash_at < position(id).expect("arrive"),
            "Flash avant Routine"
        );
    }
}

#[test]
fn the_reconciliation_of_a_new_link_starts_when_the_registry_bootstrap_ends() {
    let mut duo = duo();
    write(&mut duo.a, &state(1), Priority::Routine, set(&[1]), NOW0);
    let up = duo
        .a
        .handle(Event::LinkUp {
            link: duo.link,
            now: UnixMillis(NOW0),
        })
        .expect("LinkUp");
    assert_eq!(kinds(&sends(&up)[0]), vec!["empreinte"]);
    assert_eq!(count(&sends(&up), "sync"), 0);
    let fingerprint = sends(&up).remove(0);
    let reply = duo
        .a
        .handle(Event::FrameReceived {
            from: duo.link,
            peer: peer_of(B_SEED),
            frame: fingerprint,
            now: UnixMillis(NOW0),
        })
        .expect("empreinte identique");
    let frames = sends(&reply);
    assert_eq!(count(&frames, "sync"), 1, "{frames:?}");
    for frame in &frames {
        assert!(frame.bytes.len() <= 400);
    }
}

#[test]
fn a_lost_reconciliation_message_is_repaired_by_the_next_period() {
    let mut duo = duo();
    for index in 0..5 {
        write(
            &mut duo.a,
            &state(index),
            Priority::Routine,
            set(&[1]),
            NOW0,
        );
    }
    let dropped = Rc::new(RefCell::new(0_usize));
    let counter = Rc::clone(&dropped);
    duo.lose = Box::new(move |frame| {
        let lost = kinds(frame).contains(&"sync");
        if lost {
            *counter.borrow_mut() += 1;
        }
        lost
    });
    duo.connect();
    duo.run(5, 1_000);
    assert_ne!(ids(&duo.a), ids(&duo.b));
    assert!(*dropped.borrow() >= 2);
    duo.lose = Box::new(|_| false);
    assert!(duo.run_until_converged(300, 5_000));
}

#[test]
fn reconciliation_repeats_every_period_and_the_deadline_follows_it() {
    let mut duo = duo();
    duo.connect();
    duo.run(2, 1_000);
    let before = count(&duo.sent_by_a, "sync") + count(&duo.sent_by_b, "sync");
    assert!(before > 0);
    let period = EngineConfig::default().sync.period.0;
    let deadline = duo
        .a
        .next_deadline()
        .expect("une échéance de réconciliation");
    assert!(deadline.0 <= duo.now + period, "{deadline:?}");
    duo.tick(period + 1_000);
    let after = count(&duo.sent_by_a, "sync") + count(&duo.sent_by_b, "sync");
    assert!(after > before);
}

#[test]
fn a_link_whose_neighbour_is_unknown_has_no_reconciliation_deadline_until_it_speaks() {
    let mut engine = node(A_SEED, |config| {
        config.parents_retry_limit = mx_engine::RetryLimit(1);
    });
    let up = engine
        .handle(Event::LinkUp {
            link: LinkId(1),
            now: UnixMillis(NOW0),
        })
        .expect("LinkUp");
    let fingerprint = sends(&up).remove(0);
    let mut frames = Vec::new();
    for step in 1..12 {
        let output = engine
            .handle(Event::Tick {
                now: UnixMillis(NOW0 + step * 2_000),
                monotonic: Millis(step * 2_000),
            })
            .expect("Tick");
        frames.extend(sends(&output));
    }
    assert_eq!(count(&frames, "sync"), 0);
    assert_eq!(engine.next_deadline(), None);
    let answered = engine
        .handle(Event::FrameReceived {
            from: LinkId(1),
            peer: peer_of(B_SEED),
            frame: fingerprint,
            now: UnixMillis(NOW0 + 30_000),
        })
        .expect("réception");
    assert_eq!(count(&sends(&answered), "sync"), 1);
    assert!(engine.next_deadline().is_some());
}

#[test]
fn a_big_backlog_leaves_at_the_pace_of_the_ticks_without_drops_and_keeps_the_host_awake() {
    let mut store = MemStore::new();
    for index in 0..6_u64 {
        let op = crate::support::state_at(
            C_SEED,
            &state(usize::try_from(index).expect("petit")),
            (NOW0 + index) << 16,
            Vec::new(),
            vec![1],
        );
        store.insert(verified(&op, C_SEED)).expect("insertion");
    }
    let a = Engine::with_access(
        store,
        signer(A_SEED),
        registry_enrolling(&[key(A_SEED), key(B_SEED), key(C_SEED)]),
        config(|config| {
            config.parents_answer_capacity = std::num::NonZeroUsize::new(1).expect("non nul");
            config.sync.initiates = false;
        }),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let mut duo = Duo::new(a, node(B_SEED, |_| {}));
    duo.connect();
    duo.tick(1_000);
    assert!(ids(&duo.b).len() < 6);
    let deadline = duo.a.next_deadline().expect("des envois attendent");
    assert!(deadline.0 <= duo.now, "{deadline:?}");
    duo.run(20, 1_000);
    assert_eq!(ids(&duo.b).len(), 6);
    assert_eq!(duo.a.answers_dropped(), 0);
}

#[test]
fn a_descendant_of_an_operation_already_found_too_big_is_not_answered_either() {
    let mut a = node(A_SEED, |config| {
        config.frame_budget = FrameBudget(1_200);
        config.sync.initiates = false;
    });
    a.set_link_frame_budget(LinkId(1), FrameBudget(200));
    let big = write(
        &mut a,
        &state(1),
        Priority::Routine,
        set(&[0xab; 300]),
        NOW0,
    );
    let child = write(&mut a, &state(1), Priority::Routine, set(&[1]), NOW0 + 10);
    crate::support::open_link_at(&mut a, LinkId(1), peer_of(B_SEED), UnixMillis(NOW0));
    let ask = |a: &mut Node, wanted: &[OpId]| {
        let request =
            mx_engine::ParentsRequest::new(wanted.iter().map(OpId::prefix).collect(), Vec::new())
                .expect("demande");
        let output = a
            .handle(Event::FrameReceived {
                from: LinkId(1),
                peer: peer_of(B_SEED),
                frame: mx_engine::encode_parents_request_frame(&request, 200).expect("tient"),
                now: UnixMillis(NOW0),
            })
            .expect("réception");
        count(&sends(&output), "opération")
    };
    assert_eq!(ask(&mut a, &[big]), 0);
    assert_eq!(ask(&mut a, &[child]), 0);
    let mut together = node(A_SEED, |config| {
        config.frame_budget = FrameBudget(1_200);
        config.sync.initiates = false;
    });
    together.set_link_frame_budget(LinkId(1), FrameBudget(200));
    let big = write(
        &mut together,
        &state(1),
        Priority::Routine,
        set(&[0xab; 300]),
        NOW0,
    );
    let child = write(
        &mut together,
        &state(1),
        Priority::Routine,
        set(&[1]),
        NOW0 + 10,
    );
    crate::support::open_link_at(&mut together, LinkId(1), peer_of(B_SEED), UnixMillis(NOW0));
    assert_eq!(ask(&mut together, &[big, child]), 0);
}

#[test]
fn a_node_with_no_link_has_no_reconciliation_deadline() {
    let engine = node(A_SEED, |_| {});
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn an_operation_above_the_budget_of_the_link_is_never_sent_there_nor_requested_forever() {
    let mut a = node(A_SEED, |config| config.frame_budget = FrameBudget(1_200));
    let mut b = node(B_SEED, |_| {});
    a.set_link_frame_budget(LinkId(1), FrameBudget(200));
    b.set_link_frame_budget(LinkId(1), FrameBudget(200));
    let mut oversize = Vec::new();
    for index in 10..16 {
        let big = write(
            &mut a,
            &state(index),
            Priority::Routine,
            set(&[0xab; 300]),
            NOW0,
        );
        let child = write(
            &mut a,
            &state(index),
            Priority::Routine,
            set(&[1]),
            NOW0 + 10,
        );
        oversize.extend([big, child]);
    }
    let fits = write(&mut a, &state(2), Priority::Routine, set(&[2]), NOW0 + 20);
    let mut duo = Duo::new(a, b);
    duo.connect();
    duo.run(5, 1_000);
    let early = duo.sent_by_a.len() + duo.sent_by_b.len();
    for _ in 0..40 {
        duo.tick(10_000);
    }
    assert!(ids(&duo.b).contains(&fits));
    for id in &oversize {
        assert!(!ids(&duo.b).contains(id));
        assert!(!duo.arrivals_at_b.contains(id));
    }
    let late = duo.sent_by_a.len() + duo.sent_by_b.len();
    let per_period = (late - early) / 40;
    assert!(per_period <= 12, "{per_period} trames par période");
    let observer = crate::support::Observer {
        keys: vec![key(A_SEED)],
        names: (10..16)
            .map(|index| name(&state(index)))
            .chain([name(&state(2))])
            .collect(),
        store: duo.a.store(),
    };
    for frame in &duo.sent_by_a {
        let carried = operations_in(frame, &observer);
        assert!(carried.iter().all(|id| !oversize.contains(id)));
    }
}

#[test]
fn a_leaf_does_not_send_the_operations_of_others() {
    let mut leaf = node(A_SEED, |config| config.leaf = true);
    let own = write(&mut leaf, &state(1), Priority::Routine, set(&[1]), NOW0);
    let foreign_op = {
        let mut other = node(C_SEED, |_| {});
        let id = write(&mut other, &state(2), Priority::Routine, set(&[2]), NOW0);
        let op = stored_ops(other.store())
            .into_iter()
            .find(|op| op.id() == id)
            .expect("écrite");
        (id, op)
    };
    leaf.handle(Event::FrameReceived {
        from: LinkId(9),
        peer: peer_of(C_SEED),
        frame: encode_envelope_frame(&foreign_op.1.to_envelope(), 400).expect("tient"),
        now: UnixMillis(NOW0),
    })
    .expect("réception");
    assert!(ids(&leaf).contains(&foreign_op.0));
    let mut duo = Duo::new(leaf, node(B_SEED, |_| {}));
    duo.connect();
    duo.run(60, 1_000);
    assert!(ids(&duo.b).contains(&own));
    assert!(!ids(&duo.b).contains(&foreign_op.0));
}

#[test]
fn an_operation_that_the_registry_no_longer_authorizes_is_not_sent() {
    let mut store = MemStore::new();
    let inside = crate::support::state_at(C_SEED, &state(1), NOW0 << 16, Vec::new(), vec![1]);
    let outside = crate::support::state_at(
        C_SEED,
        &state(2),
        (NOW0 + 7_200_000) << 16,
        Vec::new(),
        vec![2],
    );
    for op in [&inside, &outside] {
        store.insert(verified(op, C_SEED)).expect("insertion");
    }
    let registry = crate::support::registry_enrolling_with_expiry(
        &[key(A_SEED), key(B_SEED), key(C_SEED)],
        (NOW0 + 3_600_000) << 16,
    );
    let a = Engine::with_access(
        store,
        signer(A_SEED),
        registry,
        config(|_| {}),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let mut duo = Duo::new(a, node(B_SEED, |_| {}));
    duo.connect();
    duo.run(80, 1_000);
    let inside_id = verified(&inside, C_SEED).id();
    let outside_id = verified(&outside, C_SEED).id();
    assert!(ids(&duo.b).contains(&inside_id));
    assert!(!ids(&duo.b).contains(&outside_id));
}

#[test]
fn operations_that_cannot_be_sent_do_not_take_the_places_of_those_that_can() {
    let mut leaf = node(A_SEED, |config| {
        config.leaf = true;
        config.sync.outbox_capacity = std::num::NonZeroUsize::new(2).expect("non nul");
    });
    for index in 0..5 {
        let mut other = node(C_SEED, |_| {});
        let id = write(
            &mut other,
            &state(100 + index),
            Priority::Routine,
            set(&[2]),
            NOW0,
        );
        let op = stored_ops(other.store())
            .into_iter()
            .find(|op| op.id() == id)
            .expect("écrite");
        leaf.handle(Event::FrameReceived {
            from: LinkId(9),
            peer: peer_of(C_SEED),
            frame: encode_envelope_frame(&op.to_envelope(), 400).expect("tient"),
            now: UnixMillis(NOW0),
        })
        .expect("réception");
    }
    let own = write(
        &mut leaf,
        &state(1),
        Priority::Routine,
        set(&[1]),
        NOW0 + 1_000,
    );
    let mut duo = Duo::new(leaf, node(B_SEED, |config| config.sync.initiates = false));
    duo.connect();
    duo.run(60, 1_000);
    assert!(ids(&duo.b).contains(&own));
}

#[test]
fn an_operation_whose_author_is_revoked_while_it_waits_to_be_sent_is_not_sent() {
    let mut store = MemStore::new();
    for index in 0..6_u64 {
        let op = crate::support::state_at(
            C_SEED,
            &state(usize::try_from(index).expect("petit")),
            (NOW0 + index) << 16,
            Vec::new(),
            vec![1],
        );
        store.insert(verified(&op, C_SEED)).expect("insertion");
    }
    let a = Engine::with_access(
        store,
        signer(A_SEED),
        registry_enrolling(&[key(A_SEED), key(B_SEED), key(C_SEED)]),
        config(|config| {
            config.parents_answer_capacity = std::num::NonZeroUsize::new(1).expect("non nul");
        }),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let mut duo = Duo::new(a, node(B_SEED, |config| config.sync.initiates = false));
    duo.connect();
    duo.run(2, 1_000);
    assert!(ids(&duo.b).len() < 6);
    let revocation = crate::support::revocation_op(
        &key(C_SEED),
        (NOW0 - 1) << 16,
        (NOW0 + 100) << 16,
        Vec::new(),
    );
    duo.a
        .handle(Event::FrameReceived {
            from: duo.link,
            peer: peer_of(B_SEED),
            frame: encode_envelope_frame(
                &crate::support::sealed(&revocation, crate::support::ADMIN_SEED),
                400,
            )
            .expect("tient"),
            now: UnixMillis(duo.now),
        })
        .expect("révocation");
    let before = ids(&duo.b).len();
    duo.run(40, 1_000);
    assert!(
        ids(&duo.b).len() <= before + 1,
        "{before} -> {}",
        ids(&duo.b).len()
    );
}

#[test]
fn one_side_alone_opening_the_reconciliation_is_enough_in_both_directions() {
    for (a_initiates, b_initiates) in [(true, false), (false, true)] {
        let a = node(A_SEED, |config| config.sync.initiates = a_initiates);
        let b = node(B_SEED, |config| config.sync.initiates = b_initiates);
        let mut duo = Duo::new(a, b);
        for index in 0..4 {
            write(
                &mut duo.a,
                &state(index),
                Priority::Routine,
                set(&[1]),
                NOW0,
            );
            write(
                &mut duo.b,
                &state(50 + index),
                Priority::Routine,
                set(&[2]),
                NOW0,
            );
        }
        duo.connect();
        assert!(
            duo.run_until_converged(300, 1_000),
            "A ouvre : {a_initiates}, B ouvre : {b_initiates}"
        );
    }
}

#[derive(Debug)]
struct Recording {
    inner: RangeReconciler,
    closed: Rc<RefCell<Vec<NodeId>>>,
    opened: Rc<RefCell<usize>>,
}

impl Reconciler for Recording {
    fn initiate(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        budget_bytes: usize,
    ) -> Result<SyncMessage, StoreError> {
        *self.opened.borrow_mut() += 1;
        self.inner.initiate(store, peer, budget_bytes)
    }

    fn handle(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        msg: &SyncMessage,
        budget_bytes: usize,
    ) -> Result<ReconcileStep, ReconcileError> {
        self.inner.handle(store, peer, msg, budget_bytes)
    }

    fn close_sessions(&mut self, peer: &NodeId) {
        self.closed.borrow_mut().push(*peer);
        self.inner.close_sessions(peer);
    }
}

fn recording_node(seed: [u8; 32], closed: &Rc<RefCell<Vec<NodeId>>>) -> Node<Recording> {
    counting_node(seed, closed, &Rc::new(RefCell::new(0)), |_| {})
}

fn counting_node(
    seed: [u8; 32],
    closed: &Rc<RefCell<Vec<NodeId>>>,
    opened: &Rc<RefCell<usize>>,
    configure: impl FnOnce(&mut EngineConfig),
) -> Node<Recording> {
    node(seed, configure).with_reconciler(Recording {
        inner: RangeReconciler::default(),
        closed: Rc::clone(closed),
        opened: Rc::clone(opened),
    })
}

#[test]
fn a_passive_node_opens_nothing_but_answers() {
    let closed = Rc::new(RefCell::new(Vec::new()));
    let (opened_by_a, opened_by_b) = (Rc::new(RefCell::new(0)), Rc::new(RefCell::new(0)));
    let a = counting_node(A_SEED, &closed, &opened_by_a, |config| {
        config.sync.initiates = false;
    });
    let b = counting_node(B_SEED, &closed, &opened_by_b, |_| {});
    let mut duo = Duo::new(a, b);
    write(&mut duo.b, &state(1), Priority::Routine, set(&[1]), NOW0);
    duo.connect();
    duo.run(3, 31_000);
    assert_eq!(*opened_by_a.borrow(), 0);
    assert!(*opened_by_b.borrow() >= 3);
    assert!(duo.a.next_deadline().is_none());
    assert!(count(&duo.sent_by_a, "sync") > 0);
    assert_eq!(ids(&duo.a), ids(&duo.b));
}

#[test]
fn the_sessions_of_a_peer_close_when_its_last_link_goes_down_and_not_before() {
    let closed = Rc::new(RefCell::new(Vec::new()));
    let mut engine = recording_node(A_SEED, &closed);
    let peer = peer_of(B_SEED);
    for link in [LinkId(1), LinkId(2)] {
        engine
            .handle(Event::LinkUp {
                link,
                now: UnixMillis(NOW0),
            })
            .expect("LinkUp");
        engine
            .handle(Event::FrameReceived {
                from: link,
                peer,
                frame: encode_sync_frame(
                    &RangeReconciler::default()
                        .initiate(&MemStore::new(), &peer_of(A_SEED), 200)
                        .expect("ouverture"),
                    200,
                )
                .expect("tient"),
                now: UnixMillis(NOW0),
            })
            .expect("réception");
    }
    engine
        .handle(Event::LinkDown { link: LinkId(1) })
        .expect("LinkDown");
    assert!(closed.borrow().is_empty());
    engine
        .handle(Event::LinkDown { link: LinkId(2) })
        .expect("LinkDown");
    assert_eq!(*closed.borrow(), vec![peer]);
}

#[test]
fn a_link_that_goes_down_in_the_middle_of_a_session_converges_after_reconnection() {
    let closed = Rc::new(RefCell::new(Vec::new()));
    let a = recording_node(A_SEED, &closed);
    let b = recording_node(B_SEED, &closed);
    let mut duo = Duo::new(a, b);
    for index in 0..12 {
        write(
            &mut duo.a,
            &state(index),
            Priority::Routine,
            set(&[1]),
            NOW0,
        );
        write(
            &mut duo.b,
            &state(100 + index),
            Priority::Routine,
            set(&[2]),
            NOW0,
        );
    }
    duo.connect();
    duo.run(2, 1_000);
    assert_ne!(ids(&duo.a), ids(&duo.b));
    duo.a
        .handle(Event::LinkDown { link: duo.link })
        .expect("LinkDown A");
    duo.b
        .handle(Event::LinkDown { link: duo.link })
        .expect("LinkDown B");
    assert_eq!(closed.borrow().len(), 2);
    duo.tick(1_000);
    duo.connect();
    assert!(duo.run_until_converged(300, 1_000));
}

#[test]
fn a_peer_chaining_messages_stays_within_the_work_ceiling_of_the_window() {
    let opening = |store: &MemStore| {
        RangeReconciler::default()
            .initiate(store, &peer_of(A_SEED), 200)
            .expect("ouverture")
    };
    let mut other = MemStore::new();
    other
        .insert(verified(
            &crate::support::state_at(C_SEED, &state(1), 1 << 16, Vec::new(), vec![1]),
            C_SEED,
        ))
        .expect("insertion");
    let message = opening(&other);
    for cap in [1_usize, 4] {
        let mut engine = node(A_SEED, |config| {
            config.sync.peer_messages_per_window =
                std::num::NonZeroUsize::new(cap).expect("non nul");
            config.sync.peer_window = Millis(10_000);
        });
        crate::support::open_link_at(&mut engine, LinkId(1), peer_of(B_SEED), UnixMillis(NOW0));
        let mut replies = 0;
        for _ in 0..(cap * 3) {
            let output = engine
                .handle(Event::FrameReceived {
                    from: LinkId(1),
                    peer: peer_of(B_SEED),
                    frame: encode_sync_frame(&message, 200).expect("tient"),
                    now: UnixMillis(NOW0 + 1),
                })
                .expect("réception");
            replies += count(&sends(&output), "sync");
        }
        assert!(
            replies <= cap,
            "{replies} réponses pour un plafond de {cap}"
        );
        assert!(replies > 0);
        assert_eq!(
            engine.sync_throttled(),
            u64::try_from(cap * 3 - cap).expect("petit")
        );
        let later = engine
            .handle(Event::Tick {
                now: UnixMillis(NOW0 + 11_000),
                monotonic: Millis(11_000),
            })
            .expect("Tick");
        drop(later);
        let output = engine
            .handle(Event::FrameReceived {
                from: LinkId(1),
                peer: peer_of(B_SEED),
                frame: encode_sync_frame(&message, 200).expect("tient"),
                now: UnixMillis(NOW0 + 11_001),
            })
            .expect("réception");
        assert_eq!(count(&sends(&output), "sync"), 1, "fenêtre suivante");
    }
}

#[test]
fn several_links_to_the_same_peer_share_its_ceiling() {
    let mut other = MemStore::new();
    other
        .insert(verified(
            &crate::support::state_at(C_SEED, &state(1), 1 << 16, Vec::new(), vec![1]),
            C_SEED,
        ))
        .expect("insertion");
    let message = RangeReconciler::default()
        .initiate(&other, &peer_of(A_SEED), 200)
        .expect("ouverture");
    let mut engine = node(A_SEED, |config| {
        config.sync.peer_messages_per_window = std::num::NonZeroUsize::new(3).expect("non nul");
    });
    let mut replies = 0;
    for link in [LinkId(1), LinkId(2)] {
        crate::support::open_link_at(&mut engine, link, peer_of(B_SEED), UnixMillis(NOW0));
    }
    for round in 0..4 {
        for link in [LinkId(1), LinkId(2)] {
            let output = engine
                .handle(Event::FrameReceived {
                    from: link,
                    peer: peer_of(B_SEED),
                    frame: encode_sync_frame(&message, 200).expect("tient"),
                    now: UnixMillis(NOW0 + round),
                })
                .expect("réception");
            replies += count(&sends(&output), "sync");
        }
    }
    assert_eq!(replies, 3);
}

#[test]
fn a_reconciliation_message_on_a_closed_link_is_ignored() {
    let mut engine = node(A_SEED, |_| {});
    let message = RangeReconciler::default()
        .initiate(&MemStore::new(), &peer_of(A_SEED), 200)
        .expect("ouverture");
    let output = engine
        .handle(Event::FrameReceived {
            from: LinkId(5),
            peer: peer_of(B_SEED),
            frame: encode_sync_frame(&message, 200).expect("tient"),
            now: UnixMillis(NOW0),
        })
        .expect("réception");
    assert!(output.actions.is_empty());
    assert!(output.ingestions.is_empty());
}

#[test]
fn the_naive_reconciler_can_be_injected_and_converges_too() {
    let a = node(A_SEED, |_| {}).with_reconciler(NaiveHeads::default());
    let b = node(B_SEED, |_| {}).with_reconciler(NaiveHeads::default());
    let mut duo = Duo::new(a, b);
    for index in 0..4 {
        write(
            &mut duo.a,
            &state(index),
            Priority::Routine,
            set(&[1]),
            NOW0,
        );
        write(
            &mut duo.b,
            &state(50 + index),
            Priority::Flash,
            set(&[2]),
            NOW0,
        );
    }
    duo.connect();
    assert!(duo.run_until_converged(300, 1_000));
}

#[test]
fn the_outbox_is_bounded_and_the_dropped_operations_come_back_at_a_later_period() {
    let small = |config: &mut EngineConfig| {
        config.sync.outbox_capacity = std::num::NonZeroUsize::new(2).expect("non nul");
        config.parents_answer_capacity = std::num::NonZeroUsize::new(2).expect("non nul");
        config.sync.period = Millis(5_000);
    };
    let mut duo = Duo::new(node(A_SEED, small), node(B_SEED, small));
    for index in 0..10 {
        write(
            &mut duo.a,
            &state(index),
            Priority::Routine,
            set(&[1]),
            NOW0,
        );
    }
    duo.connect();
    assert!(duo.run_until_converged(600, 1_000));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]

    #[test]
    fn any_two_journals_converge_whatever_the_bounds_and_the_losses(
        a_only in proptest::collection::vec((0_usize..6, any::<bool>()), 0..8),
        b_only in proptest::collection::vec((6_usize..12, any::<bool>()), 0..8),
        outbox in 1_usize..6,
        lossy in any::<bool>(),
    ) {
        let bounded = move |config: &mut EngineConfig| {
            config.sync.outbox_capacity = std::num::NonZeroUsize::new(outbox).expect("non nul");
            config.sync.period = Millis(4_000);
        };
        let mut duo = Duo::new(node(A_SEED, bounded), node(B_SEED, bounded));
        for (position, (entity, flash)) in a_only.iter().enumerate() {
            let priority = if *flash { Priority::Flash } else { Priority::Routine };
            write(&mut duo.a, &state(*entity), priority, set(&[1]), NOW0 + u64::try_from(position).expect("petit"));
        }
        for (position, (entity, flash)) in b_only.iter().enumerate() {
            let priority = if *flash { Priority::Flash } else { Priority::Routine };
            write(&mut duo.b, &state(*entity), priority, set(&[2]), NOW0 + u64::try_from(position).expect("petit"));
        }
        if lossy {
            let mut state = 0x2545_f491_4f6c_dd1d_u64;
            duo.lose = Box::new(move |frame| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                kinds(frame).contains(&"sync") && state.is_multiple_of(3)
            });
        }
        duo.connect();
        prop_assert!(duo.run_until_converged(900, 1_000));
        prop_assert_eq!(ids(&duo.a), ids(&duo.b));
    }
}

#[test]
fn a_peer_cannot_spend_more_than_the_ceiling_with_operations_hidden_in_composite_frames() {
    let mut other = MemStore::new();
    other
        .insert(verified(
            &crate::support::state_at(C_SEED, &state(1), 1 << 16, Vec::new(), vec![1]),
            C_SEED,
        ))
        .expect("insertion");
    let message = RangeReconciler::default()
        .initiate(&other, &peer_of(A_SEED), 200)
        .expect("ouverture");
    let item = message.bytes.get(1..).expect("étiquette");
    let mut composite = vec![0x02];
    for _ in 0..8 {
        composite.push(0x06);
        composite.extend(u16::try_from(item.len()).expect("court").to_be_bytes());
        composite.extend_from_slice(item);
    }
    let mut engine = node(A_SEED, |config| {
        config.sync.peer_messages_per_window = std::num::NonZeroUsize::new(2).expect("non nul");
    });
    crate::support::open_link_at(&mut engine, LinkId(1), peer_of(B_SEED), UnixMillis(NOW0));
    engine
        .handle(Event::FrameReceived {
            from: LinkId(1),
            peer: peer_of(B_SEED),
            frame: Frame { bytes: composite },
            now: UnixMillis(NOW0),
        })
        .expect("réception");
    assert_eq!(engine.sync_throttled(), 6);
}
