//! Ce qu'un `step` borne, ce qu'il rend à l'hôte et quand le rappeler.

use std::cell::RefCell;
use std::rc::Rc;

use matrix::mx_core::{EntityName, Hlc, OpId, Operation, Priority, UnixMillis, VerifiedOp};
use matrix::mx_crypto::{open, seal};
use matrix::mx_registry;
use matrix::ports::{
    Frame, Inserted, Store, StoreError, SyncDigest, SyncKey, SyncRange, TransportError,
};
use matrix::{Action, ClockFault, EngineError, HostTime, Node, NodeBuilder, NodeError, Notice};
use mx_store_mem::MemStore;

use crate::attente::{receiver, START_MS};
use crate::common::*;
use crate::node::{builder, connected, run, TestNode};

pub(crate) const OBS: &str = "/t1/c42/obs/track/a";
pub(crate) const STATE: &str = "/t1/c42/state/track/a";

/// Contenu d'une écriture `state` « poser » d'un octet : `[0, h'xx']` en CBOR.
pub(crate) fn set(value: u8) -> [u8; 4] {
    [0x82, 0x00, 0x41, value]
}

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
    assert_eq!(
        node.next_deadline(),
        Some(at(30_000).unix),
        "seules les `obs` à valider attendent"
    );
}

#[test]
fn a_step_reads_1024_frames_and_asks_to_be_called_again() {
    let wire = Wire::alone(1);
    let mut node = builder(1, &Host::default(), &wire)
        .neighbor(neighbor(2))
        .build()
        .expect("nœud");
    for _ in 0..1_025 {
        let stray = (neighbor(9), Frame { bytes: vec![1] });
        wire.inbox.borrow_mut().push_back(stray);
    }
    let dropped = |notices: Vec<Notice>| {
        notices
            .iter()
            .filter(|n| matches!(n, Notice::UnknownPeer(_)))
            .count()
    };
    assert_eq!(dropped(node.step(at(0)).expect("pas")), 1_024);
    assert_eq!(wire.inbox.borrow().len(), 1);
    assert_eq!(node.next_deadline(), immediately());
    assert_eq!(dropped(node.step(at(1)).expect("pas")), 1);
}

/// Les trames lues au-delà de la borne restent dans la file de leur voisin.
#[test]
fn a_step_gives_the_engine_128_frames_and_asks_to_be_called_again() {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1], &[1]);
    senders[0].burst(129, "track");
    node.step(at(START_MS)).expect("pas");
    assert!(wire.inbox.borrow().is_empty());
    assert_eq!(host.published().len(), 128);
    assert_eq!(node.next_deadline(), immediately());
    node.step(at(START_MS)).expect("pas");
    assert_eq!(host.published().len(), 129);
    assert_ne!(node.next_deadline(), immediately());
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
    let dated = |node: &mut TestNode, now: HostTime| {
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

/// Ce que le journal de [`Failing`] refuse.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Fault {
    #[default]
    None,
    /// Toute lecture et toute écriture.
    All,
    /// Les seules écritures, après en avoir encore réussi `after`.
    Inserts { after: usize },
    /// Les seules validations.
    Commits,
    /// Les seules lectures propres à la réconciliation.
    Reconciliation,
    /// Tout, dès que la prochaine insertion a réussi.
    AfterInsert,
}

pub(crate) type Faults = Rc<RefCell<Fault>>;

pub(crate) fn disk_full() -> StoreError {
    StoreError::Backend("disque plein".to_owned())
}

/// À chaque validation demandée au journal : les trames émises et les publications déjà faites.
pub(crate) type Commits = Rc<RefCell<Vec<(usize, usize)>>>;

/// Ce que [`Failing`] regarde à chaque validation.
pub(crate) struct Watch {
    pub(crate) wire: Wire,
    pub(crate) host: Host,
    pub(crate) commits: Commits,
}

pub(crate) struct Failing {
    pub(crate) watch: Option<Watch>,
    /// Partagé : le test le garde quand le nœud est détruit.
    pub(crate) inner: Rc<RefCell<MemStore>>,
    pub(crate) faults: Faults,
}

impl Failing {
    fn read(&self) -> Result<(), StoreError> {
        match *self.faults.borrow() {
            Fault::All => Err(disk_full()),
            Fault::None
            | Fault::Inserts { .. }
            | Fault::Commits
            | Fault::Reconciliation
            | Fault::AfterInsert => Ok(()),
        }
    }

    fn reconciliation_read(&self) -> Result<(), StoreError> {
        match *self.faults.borrow() {
            Fault::Reconciliation => Err(disk_full()),
            _ => self.read(),
        }
    }
}

impl Store for Failing {
    fn commit(&mut self) -> Result<(), StoreError> {
        if let Some(watch) = &self.watch {
            let seen = (watch.wire.sent.borrow().len(), watch.host.published().len());
            watch.commits.borrow_mut().push(seen);
        }
        if matches!(*self.faults.borrow(), Fault::All | Fault::Commits) {
            return Err(disk_full());
        }
        self.inner.borrow_mut().commit()
    }

    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
        self.read()?;
        self.inner.borrow_mut().remove_obs(entity)
    }

    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        let mut fault = self.faults.borrow_mut();
        match *fault {
            Fault::All | Fault::Inserts { after: 0 } => return Err(disk_full()),
            Fault::Inserts { after } => *fault = Fault::Inserts { after: after - 1 },
            Fault::AfterInsert => *fault = Fault::All,
            Fault::None | Fault::Commits | Fault::Reconciliation => {}
        }
        drop(fault);
        self.inner.borrow_mut().insert(op)
    }
    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        self.read()?;
        self.inner.borrow().get(id)
    }
    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.read()?;
        self.inner.borrow().heads(entity)
    }
    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        self.read()?;
        self.inner.borrow().latest_obs(entity)
    }
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        self.read()?;
        self.inner.borrow().missing_parents()
    }
    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        self.read()?;
        self.inner.borrow().sync_keys(after, limit)
    }
    fn sync_keys_by_priority(
        &self,
        priority: Priority,
        after: Option<&SyncKey>,
        limit: usize,
    ) -> Result<Vec<SyncKey>, StoreError> {
        self.reconciliation_read()?;
        self.inner
            .borrow()
            .sync_keys_by_priority(priority, after, limit)
    }
    fn sync_digest(&self, range: SyncRange, priority: Priority) -> Result<SyncDigest, StoreError> {
        self.reconciliation_read()?;
        self.inner.borrow().sync_digest(range, priority)
    }
}

pub(crate) type FailingNode = Node<Host, Wire, Failing>;

/// Deux voisins aux liens ouverts, dont le journal du premier obéit à `faults`.
pub(crate) struct Linked {
    pub(crate) a: FailingNode,
    pub(crate) host_a: Host,
    pub(crate) wire_a: Wire,
    pub(crate) faults: Faults,
    pub(crate) journal: Rc<RefCell<MemStore>>,
    pub(crate) b: TestNode,
    pub(crate) host_b: Host,
    pub(crate) now: u64,
    pub(crate) commits: Commits,
}

pub(crate) fn linked() -> Linked {
    let (wire_a, wire_b) = Wire::pair(1, 2);
    let (host_a, host_b) = (Host::default(), Host::default());
    let faults = Faults::default();
    let journal = Rc::<RefCell<MemStore>>::default();
    let commits = Commits::default();
    let mut a = builder(1, &host_a, &wire_a)
        .neighbor(neighbor(2))
        .store(Failing {
            watch: Some(Watch {
                wire: wire_a.clone(),
                host: host_a.clone(),
                commits: commits.clone(),
            }),
            inner: journal.clone(),
            faults: faults.clone(),
        })
        .build()
        .expect("a");
    let mut b = builder(2, &host_b, &wire_b)
        .neighbor(neighbor(1))
        .build()
        .expect("b");
    let now = run(&mut a, &mut b, 0, 5);
    Linked {
        a,
        host_a,
        wire_a,
        faults,
        journal,
        b,
        host_b,
        now,
        commits,
    }
}

#[test]
fn a_write_the_journal_cannot_record_stops_the_node() {
    let mut net = linked();
    let lost = write(OBS, Priority::Flash, b"perdue");
    let sent = net.wire_a.sent.borrow().len();
    *net.faults.borrow_mut() = Fault::Inserts { after: 0 };
    net.host_a.push(lost.clone());
    assert_eq!(
        net.a.step(at(net.now)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: vec![Notice::WriteRejected {
                write: lost,
                error: EngineError::Store(disk_full()),
            }],
        })
    );
    assert_eq!(net.wire_a.sent.borrow().len(), sent, "rien n'est émis");
    assert!(net.host_a.published().is_empty(), "rien n'est publié");
}

/// La validation d'un tour qui porte un `state` échoue : rien n'en sort, et l'écriture est nommée.
#[test]
fn a_local_write_the_journal_cannot_commit_is_neither_sent_nor_published() {
    let mut net = linked();
    let lost = write(STATE, Priority::Flash, &set(b'a'));
    let sent = net.wire_a.sent.borrow().len();
    *net.faults.borrow_mut() = Fault::Commits;
    net.host_a.push(lost.clone());
    assert_eq!(
        net.a.step(at(net.now)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: vec![Notice::WriteRejected {
                write: lost,
                error: EngineError::Store(disk_full()),
            }],
        })
    );
    assert_eq!(net.wire_a.sent.borrow().len(), sent, "rien n'est émis");
    assert!(net.host_a.published().is_empty(), "rien n'est publié");
}

#[test]
fn a_received_operation_the_journal_cannot_commit_is_neither_sent_nor_published() {
    let mut net = linked();
    net.host_b.push(write(STATE, Priority::Flash, &set(b'b')));
    net.b.step(at(net.now)).expect("b");
    let sent = net.wire_a.sent.borrow().len();
    *net.faults.borrow_mut() = Fault::Commits;
    assert_eq!(
        net.a.step(at(net.now)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: Vec::new(),
        })
    );
    assert_eq!(net.wire_a.sent.borrow().len(), sent, "rien n'est émis");
    assert!(net.host_a.published().is_empty(), "rien n'est publié");
}

/// Rien d'écrit, rien à valider : ni l'ouverture des liens ni l'échéance ne le demandent.
#[test]
fn a_turn_that_wrote_nothing_asks_no_commit() {
    let mut net = linked();
    net.wire_a.inbox.borrow_mut().clear();
    net.commits.borrow_mut().clear();
    *net.faults.borrow_mut() = Fault::Commits;
    net.a.step(at(net.now + 3_600_000)).expect("échéance");
    assert_eq!(*net.commits.borrow(), []);
}

#[test]
fn a_failing_journal_stops_the_node_even_once_it_answers_again() {
    let faults = Faults::default();
    let (host, wire) = (Host::default(), Wire::alone(1));
    let mut node = builder(1, &host, &wire)
        .neighbor(neighbor(2))
        .store(Failing {
            watch: None,
            inner: Rc::default(),
            faults: faults.clone(),
        })
        .build()
        .expect("nœud");
    *faults.borrow_mut() = Fault::All;
    host.push(write(OBS, Priority::Routine, b"v"));
    let stopped = Err(NodeError::Storage {
        error: disk_full(),
        notices: Vec::new(),
    });
    // L'ouverture du lien échoue avant que l'écriture soit retirée.
    assert_eq!(node.step(at(0)), stopped);
    assert!(wire.sent.borrow().is_empty());
    assert_eq!(host.pending(), 1);

    *faults.borrow_mut() = Fault::None;
    assert_eq!(node.step(at(100)), stopped);
    assert!(wire.sent.borrow().is_empty(), "le lien ne s'ouvre plus");
}

#[test]
fn a_failing_step_hands_its_notices_over_with_the_error() {
    let mut net = linked();
    net.wire_a.inbox.borrow_mut().clear();
    net.host_b.push(write(OBS, Priority::Flash, b"de b"));
    net.b.step(at(net.now)).expect("b");
    let stranger = (neighbor(9), Frame { bytes: vec![1] });
    net.wire_a.inbox.borrow_mut().push_front(stranger);
    *net.faults.borrow_mut() = Fault::All;
    assert_eq!(
        net.a.step(at(net.now + 100)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: vec![Notice::UnknownPeer(neighbor(9))],
        })
    );
    *net.faults.borrow_mut() = Fault::None;
    assert_eq!(
        net.a.step(at(net.now + 200)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: Vec::new(),
        }),
        "les notifications ne sortent qu'une fois"
    );
}

#[test]
fn a_received_operation_the_journal_cannot_record_stops_the_node() {
    let mut net = linked();
    net.host_b.push(write(OBS, Priority::Flash, b"de b"));
    net.b.step(at(net.now)).expect("b");
    let sent = net.wire_a.sent.borrow().len();
    *net.faults.borrow_mut() = Fault::Inserts { after: 0 };
    assert_eq!(
        net.a.step(at(net.now)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: Vec::new(),
        })
    );
    assert_eq!(net.wire_a.sent.borrow().len(), sent, "rien n'est émis");
    assert!(net.host_a.published().is_empty(), "rien n'est publié");
}

/// Deux écritures concurrentes d'un même `state` : la seconde, reçue, est relue après son
/// insertion, et cette lecture échoue.
#[test]
fn a_value_lost_by_a_read_failing_after_its_insertion_is_published_again_on_restart() {
    const REGISTER: &str = STATE;
    let mut net = linked();
    net.host_a
        .push(write(REGISTER, Priority::Flash, &set(b'a')));
    net.a.step(at(net.now)).expect("a");
    net.wire_a.outbox.borrow_mut().clear();
    net.host_b
        .push(write(REGISTER, Priority::Flash, &set(b'b')));
    net.b.step(at(net.now + 100)).expect("b");
    *net.faults.borrow_mut() = Fault::AfterInsert;

    assert_eq!(
        net.a.step(at(net.now + 200)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: Vec::new(),
        })
    );
    let written = vec![(REGISTER.to_owned(), b"a".to_vec())];
    assert_eq!(
        net.host_a.published(),
        written,
        "la seconde n'est pas publiée"
    );

    let journal = Failing {
        watch: None,
        inner: net.journal,
        faults: Faults::default(),
    };
    let host = Host::default();
    let mut restarted = builder(1, &host, &Wire::alone(1))
        .store(journal)
        .build()
        .expect("nœud relancé");
    restarted.step(at(5_000)).expect("pas");
    restarted.step(at(5_100)).expect("pas");

    assert_eq!(host.published(), vec![(REGISTER.to_owned(), b"b".to_vec())]);
}

/// Le journal porte une opération `state` au contenu illisible : la fusion d'une écriture du
/// voisin sur la même entité la relit, et le moteur échoue sans que le stockage soit en cause.
#[test]
fn an_engine_failure_outside_the_storage_leaves_the_node_running() {
    const STATE: &str = "/t1/c42/state/unit/a";
    let unreadable = Operation::new(
        STATE.parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw(1_000),
        key(1),
        Priority::Routine,
        vec![0xff],
    )
    .expect("opération");
    let mut store = MemStore::new();
    store
        .insert(open(seal(&unreadable, &signer(1)).expect("scellement")).expect("ouverture"))
        .expect("insertion");
    let (wire_a, wire_b) = Wire::pair(1, 2);
    let (host_a, host_b) = (Host::default(), Host::default());
    let mut a = builder(1, &host_a, &wire_a)
        .neighbor(neighbor(2))
        .store(store)
        .build()
        .expect("a");
    let mut b = builder(2, &host_b, &wire_b)
        .neighbor(neighbor(1))
        .build()
        .expect("b");
    let now = run(&mut a, &mut b, 0, 5);
    wire_a.inbox.borrow_mut().clear();
    host_b.push(write(STATE, Priority::Flash, b""));
    b.step(at(now)).expect("b");
    let stranger = (neighbor(9), Frame { bytes: vec![1] });
    wire_a.inbox.borrow_mut().push_front(stranger);

    let failed = a.step(at(now));
    assert!(
        matches!(failed, Err(NodeError::Engine(EngineError::Mutation(_)))),
        "{failed:?}"
    );
    host_a.push(write(OBS, Priority::Routine, b"ensuite"));
    assert_eq!(
        a.step(at(now + 100)),
        Ok(vec![Notice::UnknownPeer(neighbor(9))])
    );
    assert_eq!(host_a.published(), [(OBS.to_owned(), b"ensuite".to_vec())]);
}

/// Sans trame ni écriture, seule l'échéance lit le journal : la réconciliation suivante.
#[test]
fn a_journal_that_fails_on_a_tick_stops_the_node() {
    let mut net = linked();
    net.wire_a.inbox.borrow_mut().clear();
    let sent = net.wire_a.sent.borrow().len();
    *net.faults.borrow_mut() = Fault::Reconciliation;
    assert_eq!(
        net.a.step(at(net.now + 40_000)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: Vec::new(),
        })
    );
    assert_eq!(net.wire_a.sent.borrow().len(), sent, "rien n'est émis");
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
