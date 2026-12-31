//! `Node::metrics` : ce que l'hôte lit des compteurs du moteur.

use matrix::mx_core::{Hlc, Operation};
use matrix::mx_core::{Priority, UnixMillis};
use matrix::mx_crypto::seal;
use matrix::ports::{Destination, Frame};
use matrix::{Category, EngineError, LinkKey, NodeError, Notice, RejectReason, Snapshot};

use crate::common::*;
use crate::node::{builder, connected, run, TestNode};
use crate::pas::{linked, set, Fault, STATE};

fn rejections(snapshot: &Snapshot) -> Vec<(RejectReason, u64)> {
    RejectReason::ALL
        .into_iter()
        .map(|reason| (reason, snapshot.rejected(reason)))
        .filter(|(_, count)| *count > 0)
        .collect()
}

#[test]
fn a_received_operation_the_node_refuses_is_counted_under_its_reason() {
    let (wire_a, wire_b) = Wire::pair(1, 2);
    let (host_a, host_b) = (Host::default(), Host::default());
    let mut a = builder(1, &host_a, &wire_a)
        .neighbor(neighbor(2))
        .build()
        .expect("a");
    // b connaît la clé de a, sans aucun droit d'écriture.
    let mut without_grant = anchored_registry("t1");
    let [enrolment, _] = provisioning("t1", 1);
    without_grant.admit(&enrolment).expect("admission");
    for op in provisioning("t1", 2) {
        without_grant.admit(&op).expect("admission");
    }
    let mut b = builder(2, &host_b, &wire_b)
        .registry(without_grant)
        .neighbor(neighbor(1))
        .build()
        .expect("b");
    let now = run(&mut a, &mut b, 0, 5);
    assert_eq!(rejections(&b.metrics()), []);

    host_a.push(write("/t1/c42/obs/track/a", Priority::Flash, b"1"));
    run(&mut a, &mut b, now, 1);

    assert_eq!(rejections(&b.metrics()), [(RejectReason::Authorization, 1)]);
    assert!(host_b.published().is_empty());
}

#[test]
fn a_write_of_the_host_the_node_refuses_is_no_rejection() {
    let host = Host::default();
    let mut node = builder(1, &host, &Wire::alone(1))
        .registry(anchored_registry("t1"))
        .build()
        .expect("nœud");
    node.step(at(0)).expect("pas");

    host.push(write("/t1/c42/obs/track/a", Priority::Flash, b"1"));
    let notices = node.step(at(10)).expect("pas");

    assert!(
        matches!(
            notices.as_slice(),
            [Notice::WriteRejected {
                error: EngineError::AccessDenied { .. },
                ..
            }]
        ),
        "{notices:?}"
    );
    // La notification la nomme ; l'instantané ne la compte ni rejetée ni émise.
    let snapshot = node.metrics();
    assert_eq!(rejections(&snapshot), []);
    assert_eq!(snapshot.energy().frames_tx, 0);
}

#[test]
fn an_unreadable_frame_is_counted_and_one_from_a_stranger_is_not() {
    let wire = Wire::alone(1);
    let mut node = builder(1, &Host::default(), &wire)
        .neighbor(neighbor(2))
        .build()
        .expect("nœud");
    node.step(at(0)).expect("pas");
    for from in [2, 9] {
        let frame = Frame { bytes: vec![0xff] };
        wire.inbox.borrow_mut().push_back((neighbor(from), frame));
    }
    assert_eq!(
        node.step(at(10)),
        Ok(vec![Notice::UnknownPeer(neighbor(9))])
    );
    assert_eq!(rejections(&node.metrics()), [(RejectReason::Frame, 1)]);
}

#[test]
fn a_wrong_signature_on_a_compressed_frame_is_counted_under_resolution() {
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
    host_a.push(write("/t1/c42/obs/track/a", Priority::Flash, b"signee"));
    a.step(at(now)).expect("a");
    {
        let mut inbox = wire_b.inbox.borrow_mut();
        let (_, frame) = inbox
            .iter_mut()
            .find(|(_, f)| f.bytes.windows(6).any(|w| w == b"signee"))
            .expect("la trame de l'écriture");
        // La signature termine la trame.
        *frame.bytes.last_mut().expect("octet") ^= 1;
    }
    b.step(at(now)).expect("b");

    assert_eq!(rejections(&b.metrics()), [(RejectReason::Resolution, 1)]);
    assert!(host_b.published().is_empty());
}

#[test]
fn a_wrong_signature_on_a_canonical_frame_is_counted_under_signature() {
    let wire = Wire::alone(2);
    let mut node = builder(2, &Host::default(), &wire)
        .neighbor(neighbor(1))
        .build()
        .expect("nœud");
    node.step(at(0)).expect("pas");
    let op = Operation::new(
        "/t1/c42/obs/track/a".parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw(START << 16),
        key(1),
        Priority::Flash,
        b"1".to_vec(),
    )
    .expect("opération");
    // Type `00` : une enveloppe, ici canonique.
    let mut bytes = vec![0];
    bytes.extend(seal(&op, &signer(1)).expect("scellement").encode());
    *bytes.last_mut().expect("octet") ^= 1;
    wire.inbox
        .borrow_mut()
        .push_back((neighbor(1), Frame { bytes }));
    node.step(at(10)).expect("pas");

    assert_eq!(rejections(&node.metrics()), [(RejectReason::Signature, 1)]);
}

#[test]
fn no_link_is_listed_before_the_first_step() {
    let node = builder(1, &Host::default(), &Wire::alone(1))
        .neighbor(neighbor(2))
        .build()
        .expect("nœud");
    let snapshot = node.metrics();
    assert!(snapshot.links().is_empty());
    assert_eq!(snapshot.link(LinkKey(0)), None);
}

#[test]
fn an_accepted_write_still_queued_is_not_counted_as_sent() {
    let (mut a, host_a, mut b, host_b) = connected();
    // b n'a pas encore fait de pas : son lien n'est pas ouvert, l'écriture attend chez a.
    a.step(at(0)).expect("a");
    host_a.push(write("/t1/c42/obs/track/a", Priority::Routine, b"1"));
    assert_eq!(a.step(at(10)), Ok(Vec::new()));

    let snapshot = a.metrics();
    assert_eq!(snapshot.node().items(Category::Obs), 0);
    assert_eq!(rejections(&snapshot), []);

    run(&mut a, &mut b, 100, 20);
    assert_eq!(a.metrics().node().items(Category::Obs), 1);
    assert_eq!(host_b.published().len(), 1);
}

#[test]
fn a_request_sent_again_shows_in_the_snapshot_then_is_given_up() {
    const UNIT: &str = "/t1/c42/state/unit/a";
    let (wire_a, wire_b) = Wire::pair(1, 2);
    let host_a = Host::default();
    let mut a = builder(1, &host_a, &wire_a)
        .neighbor(neighbor(2))
        .build()
        .expect("a");
    let mut b = builder(2, &Host::default(), &wire_b)
        .neighbor(neighbor(1))
        .build()
        .expect("b");
    let now = run(&mut a, &mut b, 0, 5);
    // La première version se perd : la seconde arrive sans son parent.
    host_a.push(write(UNIT, Priority::Flash, &set(1)));
    a.step(at(now)).expect("a");
    wire_b.inbox.borrow_mut().clear();
    host_a.push(write(UNIT, Priority::Flash, &set(2)));
    a.step(at(now + 100)).expect("a");
    b.step(at(now + 100)).expect("b");
    let waiting = |s: &Snapshot| s.levels().awaiting_parents + s.levels().awaiting_references;
    assert_eq!(waiting(&b.metrics()), 1, "{:?}", b.metrics());
    assert_eq!(
        rejections(&b.metrics()),
        [],
        "une attente n'est pas un rejet"
    );
    assert_eq!(b.metrics().parent_retries(), 0);

    // Plus rien ne vient de a : b redemande, puis abandonne.
    for second in 1..=1_000 {
        b.step(at(now + second * 1_000)).expect("b");
    }

    let snapshot = b.metrics();
    assert!(snapshot.parent_retries() > 0, "{snapshot:?}");
    assert_eq!(snapshot.levels().abandoned, 1);
    assert_eq!(waiting(&snapshot), 0);
}

#[test]
fn a_link_is_numbered_by_the_order_in_which_its_neighbor_was_declared() {
    let (wire_a, wire_b) = Wire::pair(1, 2);
    let mut a = builder(1, &Host::default(), &wire_a)
        .neighbor(neighbor(3))
        .neighbor(neighbor(2))
        .build()
        .expect("a");
    let mut b = builder(2, &Host::default(), &wire_b)
        .neighbor(neighbor(1))
        .build()
        .expect("b");
    // Seul le second voisin répond : les deux liens n'ont pas le même compte.
    run(&mut a, &mut b, 0, 5);

    let sent_to = |seed| {
        let to = Destination::Peer(neighbor(seed));
        let count = wire_a.sent.borrow().iter().filter(|s| s.0 == to).count();
        u64::try_from(count).expect("compte")
    };
    assert_ne!(sent_to(3), sent_to(2));
    let snapshot = a.metrics();
    for (key, seed) in [(0, 3), (1, 2)] {
        let link = snapshot.link(LinkKey(key)).expect("lien ouvert");
        assert_eq!(link.frames(), sent_to(seed));
    }
    assert_eq!(snapshot.links().len(), 2);
}

#[test]
fn a_frame_the_transport_refuses_is_counted_as_sent() {
    let wire = Wire::alone(1);
    let mut node = builder(1, &Host::default(), &wire)
        .neighbor(neighbor(2))
        .build()
        .expect("nœud");
    *wire.broken.borrow_mut() = true;
    let notices = node.step(at(0)).expect("pas");

    assert!(wire.sent.borrow().is_empty());
    assert_eq!(
        node.metrics().energy().frames_tx,
        u64::try_from(notices.len()).expect("compte")
    );
    assert!(!notices.is_empty());
}

type Session = (
    Vec<(Destination, usize)>,
    Vec<(String, Vec<u8>)>,
    Vec<(Option<UnixMillis>, Option<UnixMillis>)>,
    Snapshot,
);

/// Ce que les nœuds échangent et publient, lu ou non entre les pas.
fn session(read: bool) -> Session {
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
    host_a.push(write("/t1/c42/obs/track/a", Priority::Flash, b"1"));
    let mut deadlines = Vec::new();
    for round in 0..50 {
        a.step(at(round * 1_000)).expect("a");
        if read {
            let _ = (a.metrics(), b.metrics());
        }
        b.step(at(round * 1_000)).expect("b");
        deadlines.push((a.next_deadline(), b.next_deadline()));
    }
    let sent = wire_a.sent.borrow().clone();
    (sent, host_b.published(), deadlines, a.metrics())
}

#[test]
fn reading_the_snapshot_changes_nothing_in_the_node() {
    assert_eq!(session(true), session(false));
}

/// Deux nœuds qui échangent une écriture dans les deux sens.
fn exchange(entity: &str, payload: &[u8]) -> (TestNode, TestNode) {
    let (mut a, host_a, mut b, host_b) = connected();
    let now = run(&mut a, &mut b, 0, 5);
    host_a.push(write(entity, Priority::Flash, payload));
    host_b.push(write(entity, Priority::Routine, payload));
    run(&mut a, &mut b, now, 20);
    assert!(host_b.published().iter().any(|p| p.1 == payload));
    (a, b)
}

#[test]
fn the_snapshot_holds_no_key_content_or_entity_name() {
    let first = exchange("/t1/c42/obs/track/alpha", b"secret-un");
    let second = exchange("/t1/c42/obs/track/bravo", b"autre-mot");

    // Même taille, autres noms et contenus : rien de l'instantané ne les distingue.
    assert_eq!(first.0.metrics(), second.0.metrics());
    assert_eq!(first.1.metrics(), second.1.metrics());

    assert!(first.0.metrics().energy().frames_tx > 0);
    let shown = format!("{:?}", first.0.metrics());
    for secret in ["alpha", "track", "secret-un"] {
        assert!(!shown.contains(secret), "{shown}");
    }
    for bytes in [&key(1).0[..], &key(2).0[..], b"secret-un", b"alpha"] {
        let listed = format!("{bytes:?}");
        assert!(!shown.contains(listed.trim_matches(['[', ']'])), "{shown}");
    }
}

#[test]
fn the_snapshot_is_still_read_after_shutdown() {
    let (mut a, host_a, mut b, _) = connected();
    let now = run(&mut a, &mut b, 0, 5);
    let before = a.metrics().energy().frames_tx;
    host_a.push(write("/t1/c42/obs/track/a", Priority::Flash, b"1"));
    a.shutdown(at(now)).expect("arrêt");

    let after = a.metrics();
    assert!(after.energy().frames_tx > before, "l'arrêt a émis");
    assert_eq!(a.step(at(now + 10)), Err(NodeError::Stopped));
    assert_eq!(a.metrics(), after);
}

#[test]
fn the_snapshot_is_still_read_after_a_storage_failure() {
    let mut net = linked();
    let before = net.a.metrics();
    assert!(before.energy().frames_tx > 0);
    *net.faults.borrow_mut() = Fault::Inserts { after: 0 };
    net.host_a
        .push(write("/t1/c42/obs/track/a", Priority::Flash, b"1"));
    assert!(matches!(
        net.a.step(at(net.now)),
        Err(NodeError::Storage { .. })
    ));
    assert_eq!(
        net.a.metrics().energy().frames_tx,
        before.energy().frames_tx
    );
}

#[test]
fn frames_dropped_by_a_failed_commit_are_already_counted_as_sent() {
    let mut net = linked();
    let counted = net.a.metrics().energy().frames_tx;
    let sent = net.wire_a.sent.borrow().len();
    *net.faults.borrow_mut() = Fault::Commits;
    net.host_a.push(write(STATE, Priority::Flash, &set(1)));
    assert!(matches!(
        net.a.step(at(net.now)),
        Err(NodeError::Storage { .. })
    ));

    assert_eq!(net.wire_a.sent.borrow().len(), sent, "rien de remis");
    assert!(net.a.metrics().energy().frames_tx > counted);
}
