//! `Node::shutdown` : les écritures en attente, puis plus rien.

use matrix::mx_core::Priority;
use matrix::NodeError;

use crate::common::*;
use crate::node::{builder, connected, run};

#[test]
fn shutdown_makes_the_pending_writes_then_refuses_every_call() {
    let (mut a, host_a, mut b, host_b) = connected();
    let now = run(&mut a, &mut b, 0, 5);
    host_a.push(write("/t1/c42/obs/track/a", Priority::Flash, b"1"));
    host_a.push(write("/t1/c42/obs/track/b", Priority::Flash, b"2"));
    host_a.push(write("/t1/c42/obs/track/r", Priority::Routine, b"r"));

    assert_eq!(a.shutdown(at(now)), Ok(Vec::new()));
    assert_eq!(host_a.published().len(), 3);
    assert_eq!(host_a.pending(), 0);

    host_a.push(write("/t1/c42/obs/track/c", Priority::Flash, b"3"));
    assert_eq!(a.step(at(now + 10)), Err(NodeError::Stopped));
    assert_eq!(a.shutdown(at(now + 20)), Err(NodeError::Stopped));
    assert_eq!(a.confirm_wall_clock(at(now + 30)), Err(NodeError::Stopped));
    assert_eq!(a.next_deadline(), None);
    assert_eq!(host_a.pending(), 1, "l'écriture reste chez l'hôte");

    b.step(at(now + 1_000)).expect("pas de b");
    let received: Vec<Vec<u8>> = host_b.published().into_iter().map(|p| p.1).collect();
    assert_eq!(
        received,
        [b"1".to_vec(), b"2".to_vec()],
        "les `Flash` sont partis, pas la `Routine`"
    );
}

/// `Ok` ne garantit pas l'émission : sans réponse du voisin, le lien n'est pas encore ouvert.
#[test]
fn shutdown_emits_nothing_on_a_link_the_neighbor_never_answered() {
    let (host, wire) = (Host::default(), Wire::alone(1));
    let mut node = builder(1, &host, &wire)
        .neighbor(neighbor(2))
        .build()
        .expect("nœud");
    node.step(at(0)).expect("pas");
    let opened = wire.sent.borrow().len();
    host.push(write("/t1/c42/obs/track/a", Priority::Flash, b"1"));
    assert_eq!(node.shutdown(at(10)), Ok(Vec::new()));
    assert_eq!(host.published().len(), 1);
    assert_eq!(wire.sent.borrow().len(), opened);
}
