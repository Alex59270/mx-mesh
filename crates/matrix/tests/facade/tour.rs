//! Ce qu'un tour valide, et quand il émet.

use std::cell::RefCell;
use std::rc::Rc;

use matrix::mx_core::{Hlc, Millis, Operation, Priority, UnixMillis, VerifiedOp};
use matrix::mx_crypto::{open, seal};
use matrix::mx_registry;
use matrix::ports::{Destination, LocalWrite, Store};
use matrix::{EngineError, HostTime, LinkKind, Node, NodeError, Notice};
use mx_store_mem::MemStore;

use crate::common::*;
use crate::node::{builder, run, TestNode};
use crate::pas::{
    disk_full, linked, set, Commits, Failing, Fault, Faults, Linked, Watch, OBS, STATE,
};

const UNREADABLE: &str = "/t1/c42/state/unit/b";

fn entity(class: &str, n: usize) -> String {
    format!("/t1/c42/{class}/track/{n}")
}

/// Ce qui est sorti à cet instant : trames et publications.
fn out(wire: &Wire, host: &Host) -> (usize, usize) {
    (wire.sent.borrow().len(), host.published().len())
}

/// Oublie les validations de l'amorçage.
fn settled() -> Linked {
    let net = linked();
    net.wire_a.inbox.borrow_mut().clear();
    net.commits.borrow_mut().clear();
    net
}

#[test]
fn a_flash_alert_written_here_leaves_before_the_commit_of_its_turn() {
    let mut net = settled();
    let before = out(&net.wire_a, &net.host_a);
    net.host_a.push(write(OBS, Priority::Flash, b"alerte"));
    net.a.step(at(net.now)).expect("a");

    let after = out(&net.wire_a, &net.host_a);
    assert!(after.0 > before.0 && after.1 == before.1 + 1);
    assert_eq!(*net.commits.borrow(), [after]);
}

#[test]
fn a_flash_alert_received_leaves_before_the_commit_of_its_turn() {
    let mut net = settled();
    net.host_b.push(write(OBS, Priority::Flash, b"alerte"));
    net.b.step(at(net.now)).expect("b");
    net.a.step(at(net.now)).expect("a");

    assert_eq!(net.host_a.published().len(), 1);
    assert_eq!(*net.commits.borrow(), [out(&net.wire_a, &net.host_a)]);
}

/// Trois nœuds en chaîne IP ; celui du milieu, de graine 1, est surveillé.
struct Chain {
    nodes: [TestNode; 2],
    hosts: [Host; 3],
    wires: [Wire; 3],
    middle: Node<Host, Wire, Failing>,
    commits: Commits,
}

impl Chain {
    fn new() -> Self {
        let wires = [Wire::alone(1), Wire::alone(2), Wire::alone(3)];
        let hosts = [Host::default(), Host::default(), Host::default()];
        let commits = Commits::default();
        let declared = |seed: u8| {
            builder(
                seed,
                &hosts[usize::from(seed) - 1],
                &wires[usize::from(seed) - 1],
            )
            .registry(registry(&[1, 2, 3]))
        };
        let middle = declared(1)
            .neighbor_over(neighbor(2), LinkKind::Ip)
            .neighbor_over(neighbor(3), LinkKind::Ip)
            .store(Failing {
                watch: Some(Watch {
                    wire: wires[0].clone(),
                    host: hosts[0].clone(),
                    commits: commits.clone(),
                }),
                inner: Rc::default(),
                faults: Faults::default(),
            })
            .build()
            .expect("milieu");
        let end = |seed| {
            declared(seed)
                .neighbor_over(neighbor(1), LinkKind::Ip)
                .build()
                .expect("bout")
        };
        let mut chain = Self {
            nodes: [end(2), end(3)],
            hosts,
            wires,
            middle,
            commits,
        };
        for _ in 0..20 {
            chain.middle.step(at(0)).expect("milieu");
            for node in &mut chain.nodes {
                node.step(at(0)).expect("bout");
            }
            chain.deliver();
        }
        chain.commits.borrow_mut().clear();
        chain
    }

    fn deliver(&self) {
        for from in &self.wires {
            let sent: Vec<_> = from.sent.borrow().clone();
            let frames: Vec<_> = from.outbox.borrow_mut().drain(..).collect();
            for ((to, _), frame) in sent[sent.len() - frames.len()..].iter().zip(frames) {
                let to = self
                    .wires
                    .iter()
                    .find(|w| *to == Destination::Peer(w.me))
                    .expect("pair");
                to.inbox.borrow_mut().push_back(frame);
            }
        }
    }
}

#[test]
fn a_flash_alert_is_relayed_before_the_commit_of_its_turn() {
    let mut chain = Chain::new();
    let before = chain.wires[0].sent.borrow().len();
    chain.hosts[1].push(write(OBS, Priority::Flash, b"alerte"));
    chain.nodes[0].step(at(0)).expect("origine");
    chain.deliver();
    chain.middle.step(at(0)).expect("milieu");

    let relayed: Vec<Destination> = chain.wires[0].sent.borrow()[before..]
        .iter()
        .map(|sent| sent.0.clone())
        .collect();
    assert!(
        relayed.contains(&Destination::Peer(neighbor(3))),
        "{relayed:?}"
    );
    assert_eq!(
        *chain.commits.borrow(),
        [out(&chain.wires[0], &chain.hosts[0])]
    );
    chain.deliver();
    chain.nodes[1].step(at(0)).expect("troisième");
    assert_eq!(chain.hosts[2].published().len(), 1);
}

#[test]
fn a_burst_of_alerts_in_one_turn_is_committed_once() {
    let mut net = settled();
    for n in 0..3 {
        net.host_a
            .push(write(&entity("obs", n), Priority::Flash, b"ici"));
        net.host_b
            .push(write(&entity("obs", 10 + n), Priority::Flash, b"recue"));
    }
    net.b.step(at(net.now)).expect("b");
    net.a.step(at(net.now)).expect("a");

    assert_eq!(net.host_a.published().len(), 6);
    assert_eq!(net.commits.borrow().len(), 1);
}

#[test]
fn a_host_or_a_neighbor_marking_everything_flash_gets_one_commit_per_turn() {
    let mut net = settled();
    for n in 0..200 {
        net.host_a
            .push(write(&entity("obs", n), Priority::Flash, b"ici"));
        net.host_b
            .push(write(&entity("obs", 1_000 + n), Priority::Flash, b"recue"));
    }
    // 64 écritures par pas : l'hôte en a fini au quatrième.
    for turn in 1..=4 {
        net.b.step(at(net.now)).expect("b");
        net.a.step(at(net.now)).expect("a");
        assert_eq!(net.commits.borrow().len(), turn);
    }
}

#[test]
fn a_received_state_is_committed_before_anything_is_sent_or_published() {
    let mut net = settled();
    net.host_b.push(write(STATE, Priority::Flash, &set(b'b')));
    net.b.step(at(net.now)).expect("b");
    let before = out(&net.wire_a, &net.host_a);
    net.a.step(at(net.now)).expect("a");

    assert_eq!(*net.commits.borrow(), [before]);
    assert_eq!(net.host_a.published().len(), 1);
}

#[test]
fn a_local_state_is_committed_before_anything_is_sent_or_published() {
    let mut net = settled();
    let before = out(&net.wire_a, &net.host_a);
    net.host_a.push(write(STATE, Priority::Flash, &set(b'a')));
    net.a.step(at(net.now)).expect("a");

    assert_eq!(*net.commits.borrow(), [before]);
    let after = out(&net.wire_a, &net.host_a);
    assert!(after.0 > before.0 && after.1 > before.1);
}

/// Une écriture `_mx` est un `state` du registre.
#[test]
fn a_registry_write_is_committed_before_anything_is_sent() {
    let (wire_a, wire_b) = Wire::pair(0xad, 2);
    let (host_a, host_b) = (Host::default(), Host::default());
    let commits = Commits::default();
    let mut a = builder(0xad, &host_a, &wire_a)
        .neighbor(neighbor(2))
        .store(Failing {
            watch: Some(Watch {
                wire: wire_a.clone(),
                host: host_a.clone(),
                commits: commits.clone(),
            }),
            inner: Rc::default(),
            faults: Faults::default(),
        })
        .build()
        .expect("a");
    let mut b = builder(2, &host_b, &wire_b)
        .neighbor(neighbor(0xad))
        .build()
        .expect("b");
    let now = run(&mut a, &mut b, 0, 5);
    wire_a.inbox.borrow_mut().clear();
    commits.borrow_mut().clear();
    let before = out(&wire_a, &host_a);
    let (entity, payload) =
        mx_registry::revocation("t1", &key(2), Hlc::from_raw(0)).expect("révocation");
    host_a.push(LocalWrite {
        entity,
        priority: Priority::Flash,
        payload,
    });
    assert_eq!(a.step(at(now)).expect("a"), []);
    assert_eq!(*commits.borrow(), [before]);
}

#[test]
fn several_states_in_one_turn_are_committed_once() {
    let mut net = settled();
    for n in 0..3 {
        net.host_a
            .push(write(&entity("state", n), Priority::Routine, &set(b'a')));
        net.host_b
            .push(write(&entity("state", 10 + n), Priority::Flash, &set(b'b')));
    }
    net.b.step(at(net.now)).expect("b");
    let before = out(&net.wire_a, &net.host_a);
    net.a.step(at(net.now)).expect("a");

    assert_eq!(*net.commits.borrow(), [before]);
    assert_eq!(net.host_a.published().len(), 6);
}

#[test]
fn a_turn_of_plain_observations_asks_no_commit() {
    let mut net = settled();
    net.host_a.push(write(OBS, Priority::Routine, b"r"));
    net.host_a
        .push(write(&entity("obs", 1), Priority::Immediate, b"i"));
    net.host_b
        .push(write(&entity("obs", 2), Priority::Immediate, b"b"));
    net.b.step(at(net.now)).expect("b");
    let before = out(&net.wire_a, &net.host_a);
    net.a.step(at(net.now)).expect("a");

    assert!(out(&net.wire_a, &net.host_a).0 > before.0, "parties");
    assert_eq!(net.host_a.published().len(), 3);
    assert_eq!(*net.commits.borrow(), []);
}

/// Au premier pas, l'ouverture du lien a déjà mis la republication du journal en attente : elle
/// sort avec l'écriture, avant elle.
#[test]
fn a_local_write_does_not_let_the_republication_of_its_entity_overtake_it() {
    let journal = Rc::<RefCell<MemStore>>::default();
    let mut published = Vec::new();
    for (value, ms) in [(b"avant", 0), (b"apres", 100)] {
        let host = Host::default();
        host.push(write(OBS, Priority::Routine, value));
        let store = Failing {
            watch: None,
            inner: journal.clone(),
            faults: Faults::default(),
        };
        let mut node = builder(1, &host, &Wire::alone(1))
            .neighbor(neighbor(2))
            .store(store)
            .build()
            .expect("nœud");
        node.step(at(ms)).expect("pas");
        published = host.published();
    }
    let value = |v: &[u8]| (OBS.to_owned(), v.to_vec());
    assert_eq!(published, [value(b"avant"), value(b"apres")]);
}

#[test]
fn an_observation_written_after_a_state_waits_for_the_commit() {
    let mut net = settled();
    let before = out(&net.wire_a, &net.host_a);
    net.host_a.push(write(STATE, Priority::Routine, &set(b'a')));
    net.host_a.push(write(OBS, Priority::Flash, b"apres"));
    net.a.step(at(net.now)).expect("a");

    assert_eq!(*net.commits.borrow(), [before]);
    assert_eq!(net.host_a.published().len(), before.1 + 2);
}

/// L'`obs` est rendue à l'hôte avant que le `state` du même tour n'arrive : elle n'est pas reprise.
#[test]
fn an_observation_published_before_a_state_arrives_stays_published_when_the_commit_fails() {
    let mut net = settled();
    net.host_b.push(write(STATE, Priority::Flash, &set(b'b')));
    net.b.step(at(net.now)).expect("b");
    let sent = net.wire_a.sent.borrow().len();
    *net.faults.borrow_mut() = Fault::Commits;
    net.host_a.push(write(OBS, Priority::Routine, b"ici"));

    assert_eq!(
        net.a.step(at(net.now)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: Vec::new(),
        })
    );
    assert_eq!(net.wire_a.sent.borrow().len(), sent, "aucune trame");
    assert_eq!(net.host_a.published(), [(OBS.to_owned(), b"ici".to_vec())]);
}

fn rejected(write: LocalWrite) -> Notice {
    Notice::WriteRejected {
        write,
        error: EngineError::Store(disk_full()),
    }
}

/// L'`obs` écrite avant le premier `state` est déjà rendue à l'hôte ; tout ce qui suit est retenu,
/// puis jeté et nommé.
fn check_that_a_failed_commit_names_what_it_drops(stopping: bool) {
    let mut net = settled();
    let sent = net.wire_a.sent.borrow().len();
    *net.faults.borrow_mut() = Fault::Commits;
    let dropped = [
        write(&entity("state", 0), Priority::Routine, &set(b'a')),
        write(&entity("state", 1), Priority::Flash, &set(b'b')),
        write(&entity("obs", 1), Priority::Flash, b"apres"),
    ];
    net.host_a.push(write(OBS, Priority::Routine, b"avant"));
    for held in &dropped {
        net.host_a.push(held.clone());
    }

    let failed = if stopping {
        net.a.shutdown(at(net.now))
    } else {
        net.a.step(at(net.now))
    };

    assert_eq!(
        failed,
        Err(NodeError::Storage {
            error: disk_full(),
            notices: dropped.map(rejected).to_vec(),
        })
    );
    assert_eq!(net.wire_a.sent.borrow().len(), sent, "aucune trame");
    assert_eq!(
        net.host_a.published(),
        [(OBS.to_owned(), b"avant".to_vec())]
    );
}

#[test]
fn a_failed_commit_names_in_order_every_write_it_drops() {
    check_that_a_failed_commit_names_what_it_drops(false);
}

#[test]
fn a_failed_commit_at_shutdown_names_in_order_every_write_it_drops() {
    check_that_a_failed_commit_names_what_it_drops(true);
}

#[test]
fn a_write_already_committed_is_not_named_by_a_later_failure() {
    let mut net = settled();
    net.host_a.push(write(STATE, Priority::Routine, &set(b'a')));
    net.a.step(at(net.now)).expect("a");
    *net.faults.borrow_mut() = Fault::Commits;
    let lost = write(STATE, Priority::Routine, &set(b'b'));
    net.host_a.push(lost.clone());
    assert_eq!(
        net.a.step(at(net.now)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: vec![rejected(lost)],
        })
    );
}

/// La seconde écriture ne s'enregistre pas : la première, acceptée, est jetée avec le tour.
#[test]
fn a_write_the_journal_cannot_record_names_the_writes_held_before_it() {
    let mut net = settled();
    *net.faults.borrow_mut() = Fault::Inserts { after: 1 };
    let lost = [0, 1].map(|n| write(&entity("state", n), Priority::Routine, &set(b'a')));
    for write in &lost {
        net.host_a.push(write.clone());
    }
    assert_eq!(
        net.a.step(at(net.now)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: lost.map(rejected).to_vec(),
        })
    );
}

/// L'erreur du moteur qui a coupé le tour est perdue : seul l'arrêt est rendu.
#[test]
fn a_failed_commit_hides_the_engine_failure_that_cut_the_turn() {
    let mut net = linked_on_unreadable_state();
    net.host_b.push(write(STATE, Priority::Flash, &set(b'b')));
    net.host_b
        .push(write(UNREADABLE, Priority::Flash, &set(b'c')));
    net.b.step(at(net.now)).expect("b");
    *net.faults.borrow_mut() = Fault::Commits;
    assert_eq!(
        net.a.step(at(net.now)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: Vec::new(),
        })
    );
}

/// Nœud sans voisin : seules les `obs` à valider ont une échéance.
struct Alone {
    node: Node<Host, Wire, Failing>,
    host: Host,
    faults: Faults,
    commits: Commits,
}

fn alone() -> Alone {
    let (host, wire) = (Host::default(), Wire::alone(1));
    let (faults, commits) = (Faults::default(), Commits::default());
    let node = builder(1, &host, &wire)
        .store(Failing {
            watch: Some(Watch {
                wire,
                host: host.clone(),
                commits: commits.clone(),
            }),
            inner: Rc::new(RefCell::new(MemStore::new())),
            faults: faults.clone(),
        })
        .build()
        .expect("nœud");
    Alone {
        node,
        host,
        faults,
        commits,
    }
}

impl Alone {
    fn write_and_step(&mut self, class: &str, priority: Priority, ms: u64) {
        let payload = set(b'v');
        self.host.push(write(&entity(class, 0), priority, &payload));
        self.node.step(at(ms)).expect("pas");
    }

    fn commits(&self) -> usize {
        self.commits.borrow().len()
    }
}

fn an_observation_alone(priority: Priority) {
    let mut alone = alone();
    alone.write_and_step("obs", priority, 0);
    assert_eq!(alone.node.next_deadline(), Some(at(30_000).unix));
    alone.write_and_step("obs", priority, 10_000);
    assert_eq!(alone.node.next_deadline(), Some(at(30_000).unix));
    alone.node.step(at(29_999)).expect("pas");
    assert_eq!(alone.commits(), 0);
    alone.node.step(at(30_000)).expect("pas");
    assert_eq!(alone.commits(), 1);
    assert_eq!(alone.node.next_deadline(), None);
}

#[test]
fn a_routine_observation_alone_is_committed_thirty_seconds_after_the_oldest_one() {
    an_observation_alone(Priority::Routine);
}

#[test]
fn an_immediate_observation_alone_is_committed_thirty_seconds_after_the_oldest_one() {
    an_observation_alone(Priority::Immediate);
}

#[test]
fn a_commit_restarts_the_thirty_seconds() {
    let mut alone = alone();
    alone.write_and_step("obs", Priority::Routine, 0);
    alone.write_and_step("state", Priority::Routine, 10_000);
    assert_eq!(alone.commits(), 1);
    assert_eq!(alone.node.next_deadline(), None);
    alone.write_and_step("obs", Priority::Routine, 20_000);
    assert_eq!(alone.node.next_deadline(), Some(at(50_000).unix));
    alone.node.step(at(30_000)).expect("pas");
    assert_eq!(alone.commits(), 1);
}

/// L'âge se compte au temps monotone ; l'échéance s'annonce à l'heure murale du dernier appel.
#[test]
fn a_wall_clock_jump_neither_hastens_nor_delays_the_commit() {
    let mut alone = alone();
    alone.write_and_step("obs", Priority::Routine, 0);
    let jumped = HostTime::new(UnixMillis(at(100).unix.0 + 3_600_000), Millis(100));
    alone.node.step(jumped).expect("pas");
    assert_eq!(alone.commits(), 0);
    assert_eq!(
        alone.node.next_deadline(),
        Some(UnixMillis(jumped.unix.0 + 29_900))
    );
    alone.node.confirm_wall_clock(at(200)).expect("confirmé");
    assert_eq!(alone.node.next_deadline(), Some(at(30_000).unix));
}

#[test]
fn the_deadline_of_the_observations_comes_before_the_reconciliation() {
    let mut net = settled();
    net.host_a.push(write(OBS, Priority::Routine, b"v"));
    net.a.step(at(net.now)).expect("a");
    net.wire_a.inbox.borrow_mut().clear();
    net.a.step(at(net.now + 10_000)).expect("a");
    assert_eq!(net.a.next_deadline(), Some(at(net.now + 30_000).unix));
}

/// Sans `state`, l'échéance et l'arrêt n'y changent rien : le tour émet, puis valide.
fn a_turn_without_a_state_emits_before_its_commit(stopping: bool) {
    let mut net = settled();
    net.host_a.push(write(OBS, Priority::Routine, b"v"));
    net.a.step(at(net.now)).expect("a");
    let before = out(&net.wire_a, &net.host_a);
    // `Immediate` : une `Routine` resterait en file à l'arrêt.
    net.host_a
        .push(write(&entity("obs", 1), Priority::Immediate, b"w"));
    if stopping {
        net.a.shutdown(at(net.now + 10)).expect("arrêt");
    } else {
        net.a.step(at(net.now + 30_000)).expect("échéance");
    }
    let after = out(&net.wire_a, &net.host_a);
    assert!(after.0 > before.0, "parties");
    assert_eq!(*net.commits.borrow(), [after], "arrêt : {stopping}");
}

#[test]
fn a_turn_without_a_state_emits_before_its_due_commit() {
    a_turn_without_a_state_emits_before_its_commit(false);
}

#[test]
fn a_turn_without_a_state_emits_before_its_final_commit() {
    a_turn_without_a_state_emits_before_its_commit(true);
}

#[test]
fn a_due_commit_that_fails_stops_the_node() {
    let mut alone = alone();
    alone.write_and_step("obs", Priority::Routine, 0);
    *alone.faults.borrow_mut() = Fault::Commits;
    assert_eq!(
        alone.node.step(at(30_000)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: Vec::new(),
        })
    );
    assert_eq!(alone.node.next_deadline(), None);
}

/// L'alerte est partie avant la validation : son échec arrête le nœud sans la reprendre.
#[test]
fn an_alert_already_sent_stays_sent_when_its_commit_fails() {
    let mut net = settled();
    let before = out(&net.wire_a, &net.host_a);
    *net.faults.borrow_mut() = Fault::Commits;
    net.host_a.push(write(OBS, Priority::Flash, b"alerte"));
    assert_eq!(
        net.a.step(at(net.now)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: Vec::new(),
        })
    );
    assert!(net.wire_a.sent.borrow().len() > before.0);
    assert_eq!(net.host_a.published().len(), before.1 + 1);
}

#[test]
fn shutdown_commits_the_pending_observations() {
    let mut pending = alone();
    pending.write_and_step("obs", Priority::Routine, 0);
    pending.node.shutdown(at(10)).expect("arrêt");
    assert_eq!(pending.commits(), 1);
}

#[test]
fn shutdown_with_nothing_pending_asks_no_commit() {
    let mut idle = alone();
    idle.node.step(at(0)).expect("pas");
    idle.node.shutdown(at(10)).expect("arrêt");
    assert_eq!(idle.commits(), 0);
}

#[test]
fn a_failed_commit_at_shutdown_leaves_published_what_was_already_returned() {
    let mut failing = alone();
    failing.write_and_step("obs", Priority::Routine, 0);
    *failing.faults.borrow_mut() = Fault::Commits;
    failing
        .host
        .push(write(&entity("obs", 1), Priority::Routine, b"v"));
    assert_eq!(
        failing.node.shutdown(at(10)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: Vec::new(),
        })
    );
    assert_eq!(failing.host.published().len(), 2, "rendue avant la panne");
}

/// `state` de la clé 2 que rien ne sait relire : le fusionner à nouveau échoue.
fn unreadable_state() -> VerifiedOp {
    let op = Operation::new(
        UNREADABLE.parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw(1_000),
        key(2),
        Priority::Routine,
        vec![0xff],
    )
    .expect("opération");
    open(seal(&op, &signer(2)).expect("scellement")).expect("ouverture")
}

fn linked_on_unreadable_state() -> Linked {
    let net = settled();
    net.journal
        .borrow_mut()
        .insert(unreadable_state())
        .expect("insertion");
    net
}

/// La révocation est rangée, puis le recalcul des entités de la clé 2 échoue.
#[test]
fn what_an_event_in_error_wrote_is_committed() {
    let mut net = linked_on_unreadable_state();
    let (entity, payload) =
        mx_registry::revocation("t1", &key(2), Hlc::from_raw(1 << 40)).expect("révocation");
    let revocation = Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(START << 16),
        key(0xad),
        Priority::Flash,
        payload,
    )
    .expect("opération");
    let envelope = seal(&revocation, &signer(0xad)).expect("scellement");
    let frame = mx_engine::encode_envelope_frame(&envelope, 400).expect("tient");
    net.wire_a
        .inbox
        .borrow_mut()
        .push_back((neighbor(2), frame));

    let failed = net.a.step(at(net.now));

    assert!(
        matches!(failed, Err(NodeError::Engine(EngineError::Mutation(_)))),
        "{failed:?}"
    );
    assert_eq!(net.commits.borrow().len(), 1);
}

/// Deux trames : la seconde en erreur, la première est validée puis émise.
#[test]
fn a_turn_cut_by_an_engine_failure_commits_and_emits_what_came_before() {
    let mut net = linked_on_unreadable_state();
    net.host_b.push(write(STATE, Priority::Flash, &set(b'b')));
    net.host_b
        .push(write(UNREADABLE, Priority::Flash, &set(b'c')));
    net.b.step(at(net.now)).expect("b");
    let before = out(&net.wire_a, &net.host_a);

    let failed = net.a.step(at(net.now));

    assert!(matches!(failed, Err(NodeError::Engine(_))), "{failed:?}");
    assert_eq!(*net.commits.borrow(), [before]);
    assert_eq!(net.host_a.published(), [(STATE.to_owned(), b"b".to_vec())]);
}

/// Une panne du stockage au milieu d'un tour le jette : seul reste ce qui est déjà rendu à l'hôte.
#[test]
fn a_turn_cut_by_a_storage_failure_sends_nothing() {
    let mut net = settled();
    let before = out(&net.wire_a, &net.host_a);
    *net.faults.borrow_mut() = Fault::Inserts { after: 1 };
    net.host_a.push(write(OBS, Priority::Flash, b"1"));
    net.host_a
        .push(write(&entity("obs", 1), Priority::Flash, b"2"));
    assert!(matches!(
        net.a.step(at(net.now)),
        Err(NodeError::Storage { .. })
    ));
    assert_eq!(out(&net.wire_a, &net.host_a), (before.0, before.1 + 1));
}

/// 1 000 `obs` par seconde pendant 30 s, sans `state` : une seule validation, à l'échéance.
#[test]
fn a_thousand_observations_a_second_wait_for_one_commit_in_thirty_seconds() {
    let mut alone = alone();
    for step in 0..3_000 {
        for n in 0..10 {
            alone
                .host
                .push(write(&entity("obs", n), Priority::Routine, b"v"));
        }
        alone.node.step(at(step * 10)).expect("pas");
    }
    assert_eq!(alone.commits(), 0);
    alone.node.step(at(30_000)).expect("pas");
    assert_eq!(alone.commits(), 1);
}
