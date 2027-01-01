//! Un nœud piloté par la façade publique : écritures, trames, publications.

use crate::common::*;
use matrix::mx_core::Priority;
use matrix::ports::{Destination, Store};
use matrix::{EngineError, Node, NodeBuilder, Notice};
use mx_store_mem::MemStore;

pub(crate) type TestNode = Node<Host, Wire, MemStore>;

pub(crate) fn builder(seed: u8, host: &Host, wire: &Wire) -> NodeBuilder<Host, Wire> {
    NodeBuilder::new(config_for(seed, ""))
        .adapter(host.clone())
        .transport(wire.clone())
        .registry(registry(&[1, 2]))
}

/// Deux nœuds voisins, un pas chacun toutes les 100 ms pendant `rounds` tours.
pub(crate) fn run<S: Store, R: Store>(
    a: &mut Node<Host, Wire, S>,
    b: &mut Node<Host, Wire, R>,
    from: u64,
    rounds: u64,
) -> u64 {
    for round in 0..rounds {
        let now = from + round * 100;
        a.step(at(now)).expect("pas de a");
        b.step(at(now)).expect("pas de b");
    }
    from + rounds * 100
}

pub(crate) fn connected() -> (TestNode, Host, TestNode, Host) {
    pair(true)
}

/// Comme [`connected`], avec le renvoi des alertes `Flash` actif ou coupé des deux côtés.
pub(crate) fn pair(repeat: bool) -> (TestNode, Host, TestNode, Host) {
    let (wire_a, wire_b) = Wire::pair(1, 2);
    let (host_a, host_b) = (Host::default(), Host::default());
    let a = builder(1, &host_a, &wire_a)
        .neighbor(neighbor(2))
        .flash_repeat(neighbor(2), repeat)
        .build()
        .expect("a");
    let b = builder(2, &host_b, &wire_b)
        .neighbor(neighbor(1))
        .flash_repeat(neighbor(1), repeat)
        .build()
        .expect("b");
    (a, host_a, b, host_b)
}

#[test]
fn a_node_with_a_fake_adapter_publishes_its_own_writes() {
    let host = Host::default();
    let mut node = builder(1, &host, &Wire::alone(1)).build().expect("nœud");
    host.push(write("/t1/c42/obs/track/a", Priority::Routine, b"ici"));
    assert_eq!(node.step(at(0)), Ok(Vec::new()));
    assert_eq!(
        host.published(),
        [("/t1/c42/obs/track/a".to_owned(), b"ici".to_vec())]
    );
    assert_eq!(host.pending(), 0);
}

#[test]
fn two_nodes_on_a_memory_transport_exchange_a_write() {
    let (mut a, host_a, mut b, host_b) = connected();
    let now = run(&mut a, &mut b, 0, 5);
    host_a.push(write("/t1/c42/obs/track/a", Priority::Routine, b"de a"));
    run(&mut a, &mut b, now, 10);
    assert_eq!(
        host_b.published(),
        [("/t1/c42/obs/track/a".to_owned(), b"de a".to_vec())]
    );
}

#[test]
fn the_first_step_opens_one_link_per_neighbor() {
    let wire = Wire::alone(1);
    let mut node = builder(1, &Host::default(), &wire)
        .neighbor(neighbor(2))
        .neighbor(neighbor(3))
        .build()
        .expect("nœud");
    node.step(at(0)).expect("pas");
    let mut to: Vec<Destination> = wire.sent.borrow().iter().map(|s| s.0.clone()).collect();
    to.dedup();
    assert_eq!(
        to,
        [
            Destination::Peer(neighbor(2)),
            Destination::Peer(neighbor(3))
        ]
    );
    let sent = wire.sent.borrow().len();
    node.step(at(1)).expect("pas");
    assert_eq!(
        wire.sent.borrow().len(),
        sent,
        "les liens ne s'ouvrent qu'une fois"
    );
}

#[test]
fn without_a_grant_the_write_comes_back_to_the_host() {
    let host = Host::default();
    let mut node = builder(1, &host, &Wire::alone(1))
        .registry(anchored_registry("t1"))
        .build()
        .expect("nœud");
    let refused = write("/t1/c42/obs/track/a", Priority::Routine, b"ici");
    host.push(refused.clone());
    let notices = node.step(at(0)).expect("pas");
    assert!(
        matches!(
            notices.as_slice(),
            [Notice::WriteRejected {
                write,
                error: EngineError::AccessDenied { .. }
            }] if *write == refused
        ),
        "{notices:?}"
    );
    assert!(host.published().is_empty());
}

#[test]
fn grants_learnt_before_a_restart_are_read_back_from_the_journal() {
    let mut store = MemStore::new();
    for op in provisioning("t1", 1) {
        store.insert(op).expect("insertion");
    }
    let host = Host::default();
    let mut node = builder(1, &host, &Wire::alone(1))
        .registry(anchored_registry("t1"))
        .store(store)
        .build()
        .expect("nœud");
    host.push(write("/t1/c42/obs/track/a", Priority::Routine, b"ici"));
    assert_eq!(node.step(at(0)), Ok(Vec::new()));
    assert_eq!(host.published().len(), 1);
}

#[test]
fn a_write_refused_for_its_right_or_its_size_leaves_the_node_running() {
    let (host, wire) = (Host::default(), Wire::alone(1));
    let mut node = builder(1, &host, &wire).build().expect("nœud");
    let too_big = write("/t1/c42/obs/track/a", Priority::Routine, &[0; 70_000]);
    host.push(too_big.clone());
    let notices = node.step(at(0)).expect("pas");
    assert!(
        matches!(
            notices.as_slice(),
            [Notice::WriteRejected {
                write,
                error: EngineError::Frame(_)
            }] if *write == too_big
        ),
        "{notices:?}"
    );
    host.push(write("/t1/c42/obs/track/b", Priority::Routine, b"ici"));
    assert_eq!(node.step(at(1)), Ok(Vec::new()));
    assert_eq!(host.published().len(), 1);

    let denied = Host::default();
    let mut node = builder(1, &denied, &Wire::alone(1))
        .registry(anchored_registry("t1"))
        .build()
        .expect("nœud");
    denied.push(write("/t1/c42/obs/track/a", Priority::Routine, b"ici"));
    assert!(matches!(
        node.step(at(0)).expect("pas").as_slice(),
        [Notice::WriteRejected {
            error: EngineError::AccessDenied { .. },
            ..
        }]
    ));
    assert_eq!(node.step(at(1)), Ok(Vec::new()));
    assert_eq!(node.shutdown(at(2)), Ok(Vec::new()));
}
