//! Ce qu'un `step` borne, ce qu'il rend à l'hôte et quand le rappeler.

use std::cell::RefCell;
use std::rc::Rc;

use matrix::mx_core::{EntityName, Hlc, OpId, Priority, UnixMillis, VerifiedOp};
use matrix::mx_registry;
use matrix::ports::{Frame, Inserted, Store, StoreError, SyncKey, TransportError};
use matrix::{Action, ClockFault, HostTime, NodeBuilder, NodeError, Notice};
use mx_store_mem::MemStore;

use crate::common::*;
use crate::node::{builder, connected, run};

const OBS: &str = "/t1/c42/obs/track/a";

fn immediately() -> Option<UnixMillis> {
    Some(UnixMillis(0))
}

#[test]
fn a_step_makes_64_writes_and_asks_to_be_called_again() {
    let host = Host::default();
    let mut node = builder(1, &host, &Wire::alone(1)).build().expect("nœud");
    assert_eq!(node.next_deadline(), immediately(), "avant le premier pas");
    for n in 0..65 {
        host.push(write(
            &format!("/t1/c42/obs/track/{n}"),
            Priority::Routine,
            b"v",
        ));
    }
    node.step(at(0)).expect("pas");
    assert_eq!((host.published().len(), host.pending()), (64, 1));
    assert_eq!(node.next_deadline(), immediately());
    node.step(at(1_000)).expect("pas");
    assert_eq!((host.published().len(), host.pending()), (65, 0));
    assert_eq!(node.next_deadline(), None, "plus rien n'attend");
}

#[test]
fn a_step_reads_64_frames_and_asks_to_be_called_again() {
    let wire = Wire::alone(1);
    let mut node = builder(1, &Host::default(), &wire)
        .neighbor(neighbor(2))
        .build()
        .expect("nœud");
    for _ in 0..65 {
        let stray = (neighbor(9), Frame { bytes: vec![1] });
        wire.inbox.borrow_mut().push_back(stray);
    }
    let dropped = |notices: Vec<Notice>| {
        notices
            .iter()
            .filter(|n| matches!(n, Notice::UnknownPeer(_)))
            .count()
    };
    assert_eq!(dropped(node.step(at(0)).expect("pas")), 64);
    assert_eq!(wire.inbox.borrow().len(), 1);
    assert_eq!(node.next_deadline(), immediately());
    assert_eq!(dropped(node.step(at(1)).expect("pas")), 1);
}

#[test]
fn a_frame_from_an_undeclared_peer_is_dropped_and_reported() {
    let wire = Wire::alone(1);
    let mut node = builder(1, &Host::default(), &wire).build().expect("nœud");
    let frame = Frame { bytes: vec![1] };
    wire.inbox.borrow_mut().push_back((neighbor(9), frame));
    assert_eq!(node.step(at(0)), Ok(vec![Notice::UnknownPeer(neighbor(9))]));
}

#[test]
fn an_idle_node_still_asks_to_be_called_within_the_reconciliation_period() {
    let (mut a, _, mut b, _) = connected();
    let now = run(&mut a, &mut b, 0, 20);
    assert_eq!(a.next_deadline(), Some(at(now - 100 + 30_000).unix));
}

#[test]
fn a_frame_the_transport_refuses_is_reported() {
    let wire = Wire::alone(1);
    let mut node = builder(1, &Host::default(), &wire)
        .neighbor(neighbor(2))
        .build()
        .expect("nœud");
    *wire.broken.borrow_mut() = true;
    let notices = node.step(at(0)).expect("pas");
    assert!(
        matches!(
            notices.first(),
            Some(Notice::SendFailed { to, error: TransportError::Unreachable })
                if *to == neighbor(2)
        ),
        "{notices:?}"
    );
}

#[test]
fn a_clock_jump_is_reported_and_the_host_confirms_the_new_time() {
    let host = Host::default();
    let mut node = builder(1, &host, &Wire::alone(1)).build().expect("nœud");
    node.step(at(0)).expect("pas");
    let jumped = |ms: u64| HostTime::new(UnixMillis(at(ms).unix.0 + 3_600_000), at(ms).monotonic);
    let notices = node.step(jumped(100)).expect("pas");
    assert!(
        matches!(
            notices.as_slice(),
            [Notice::Action(Action::ClockFault(ClockFault::Jump { .. }))]
        ),
        "{notices:?}"
    );
    let dated = |node: &mut crate::node::TestNode, now: HostTime| {
        host.push(write(OBS, Priority::Routine, b"v"));
        node.step(now).expect("pas");
        let published = host.0.borrow();
        published.published.last().expect("publiée").hlc.to_raw() >> 16
    };
    assert_eq!(dated(&mut node, jumped(200)), at(200).unix.0, "holdover");
    node.confirm_wall_clock(jumped(300)).expect("confirmé");
    assert_eq!(dated(&mut node, jumped(400)), jumped(400).unix.0);
}

/// L'ancre révoque l'auteur d'une `obs` reçue : l'adaptateur ne sait pas la retirer.
#[test]
fn a_retraction_is_handed_back_to_the_host() {
    let (wire_a, wire_b) = Wire::pair(0xad, 2);
    let (host_a, host_b) = (Host::default(), Host::default());
    let mut a = builder(0xad, &host_a, &wire_a)
        .neighbor(neighbor(2))
        .build()
        .expect("a");
    let mut b = builder(2, &host_b, &wire_b)
        .neighbor(neighbor(0xad))
        .build()
        .expect("b");
    let now = run(&mut a, &mut b, 0, 5);
    host_b.push(write(OBS, Priority::Flash, b"de b"));
    let now = run(&mut a, &mut b, now, 5);
    assert_eq!(host_a.published().len(), 1);

    let (entity, payload) =
        mx_registry::revocation("t1", &key(2), Hlc::from_raw(0)).expect("révocation");
    host_a.push(matrix::ports::LocalWrite {
        entity: entity.clone(),
        priority: Priority::Flash,
        payload,
    });
    let notices = a.step(at(now)).expect("pas");
    let gone: EntityName = OBS.parse().expect("nom");
    assert!(
        notices.contains(&Notice::Action(Action::Retract(gone))),
        "{notices:?}"
    );
}

/// Journal en panne tant que le drapeau est levé.
struct Failing {
    inner: MemStore,
    down: Rc<RefCell<bool>>,
}

impl Failing {
    fn check(&self) -> Result<(), StoreError> {
        if *self.down.borrow() {
            Err(StoreError::Corrupted)
        } else {
            Ok(())
        }
    }
}

impl Store for Failing {
    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        self.check()?;
        self.inner.insert(op)
    }
    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        self.check()?;
        self.inner.get(id)
    }
    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.check()?;
        self.inner.heads(entity)
    }
    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        self.check()?;
        self.inner.latest_obs(entity)
    }
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        self.check()?;
        self.inner.missing_parents()
    }
    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        self.check()?;
        self.inner.sync_keys(after, limit)
    }
}

#[test]
fn a_failing_journal_stops_the_step_until_it_answers_again() {
    let down = Rc::new(RefCell::new(false));
    let (host, wire) = (Host::default(), Wire::alone(1));
    let mut node = builder(1, &host, &wire)
        .neighbor(neighbor(2))
        .store(Failing {
            inner: MemStore::new(),
            down: down.clone(),
        })
        .build()
        .expect("nœud");
    *down.borrow_mut() = true;
    host.push(write(OBS, Priority::Routine, b"v"));
    assert!(matches!(node.step(at(0)), Err(NodeError::Engine(_))));
    assert!(wire.sent.borrow().is_empty());

    *down.borrow_mut() = false;
    node.step(at(100)).expect("pas");
    assert!(!wire.sent.borrow().is_empty(), "le lien s'ouvre enfin");
}

#[test]
fn a_failing_step_keeps_its_notices_for_the_next_successful_one() {
    let down = Rc::new(RefCell::new(false));
    let (wire_a, wire_b) = Wire::pair(1, 2);
    let (host_a, host_b) = (Host::default(), Host::default());
    let mut a = builder(1, &host_a, &wire_a)
        .neighbor(neighbor(2))
        .store(Failing {
            inner: MemStore::new(),
            down: down.clone(),
        })
        .build()
        .expect("a");
    let mut b = builder(2, &host_b, &wire_b)
        .neighbor(neighbor(1))
        .build()
        .expect("b");
    for round in 0..5 {
        a.step(at(round * 100)).expect("a");
        b.step(at(round * 100)).expect("b");
    }
    wire_a.inbox.borrow_mut().clear();
    host_b.push(write(OBS, Priority::Flash, b"de b"));
    b.step(at(500)).expect("b");
    let stranger = (neighbor(9), Frame { bytes: vec![1] });
    wire_a.inbox.borrow_mut().push_front(stranger);
    *down.borrow_mut() = true;
    assert!(matches!(a.step(at(600)), Err(NodeError::Engine(_))));
    *down.borrow_mut() = false;
    assert_eq!(a.step(at(700)), Ok(vec![Notice::UnknownPeer(neighbor(9))]));
}

/// Le port ne signale pas la fin d'une émission : un lien ne doit pas l'attendre.
#[test]
fn a_link_keeps_sending_without_any_end_of_transmission() {
    let (wire_a, wire_b) = Wire::pair(1, 2);
    let (host_a, host_b) = (Host::default(), Host::default());
    let mut a = builder(1, &host_a, &wire_a)
        .neighbor(neighbor(2))
        .build()
        .expect("a");
    let mut b = builder(2, &host_b, &wire_b)
        .neighbor(neighbor(1))
        .build()
        .expect("b");
    let now = run(&mut a, &mut b, 0, 5);
    let before = wire_a.sent.borrow().len();
    for n in 0..20 {
        let entity = format!("/t1/c42/obs/track/{n}");
        host_a.push(write(&entity, Priority::Flash, &[7; 100]));
    }
    a.step(at(now)).expect("a");
    assert_eq!(wire_a.sent.borrow().len() - before, 20);
}

#[test]
fn frame_bytes_reaches_the_engine() {
    let exchange = |toml: &str| {
        let (wire_a, wire_b) = Wire::pair(1, 2);
        let (host_a, host_b) = (Host::default(), Host::default());
        let node = |seed, host: &Host, wire: &Wire, other| {
            NodeBuilder::new(config_for(seed, toml))
                .adapter(host.clone())
                .transport(wire.clone())
                .registry(registry(&[1, 2]))
                .neighbor(neighbor(other))
                .build()
                .expect("nœud")
        };
        let (mut a, mut b) = (node(1, &host_a, &wire_a, 2), node(2, &host_b, &wire_b, 1));
        let now = run(&mut a, &mut b, 0, 5);
        host_a.push(write(OBS, Priority::Flash, &[7; 300]));
        run(&mut a, &mut b, now, 10);
        host_b.published().len()
    };
    assert_eq!(exchange(""), 0, "300 octets ne tiennent pas dans 200");
    assert_eq!(exchange("[transport]\nframe_bytes = 1000\n"), 1);
}
