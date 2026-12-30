//! Retour d'un lien, dit par l'hôte : liaison sans perte, à latence nulle.

use matrix::mx_core::{NodeId, Priority};
use matrix::{Node, NodeBuilder, NodeError};

use crate::common::{at, config_for, neighbor, registry, write, Host, Wire};

type Peer = (Node<Host, Wire>, Host, Wire);

fn node(seed: u8, peer: u8, wire: Wire) -> Peer {
    let host = Host::default();
    let node = NodeBuilder::new(config_for(seed, ""))
        .adapter(host.clone())
        .transport(wire.clone())
        .registry(registry(&[1, 2]))
        .neighbor(neighbor(peer))
        .build()
        .expect("nœud");
    (node, host, wire)
}

fn pair() -> (Peer, Peer) {
    let (a, b) = Wire::pair(1, 2);
    (node(1, 2, a), node(2, 1, b))
}

/// Pas de 10 ms de `from` à `to` ; pendant une coupure, tout ce qui est émis se perd.
fn run(a: &mut Peer, b: &mut Peer, from: u64, to: u64, cut: bool) {
    for ms in (from..to).step_by(10) {
        for side in [&mut *a, &mut *b] {
            side.0.step(at(ms)).expect("pas");
            if cut {
                side.2.outbox.borrow_mut().clear();
            }
        }
    }
}

/// Deux nœuds qui se sont parlé, puis une coupure de 5 s où chacun écrit une `obs` `Flash`, une
/// `obs` `Routine` et un `state`. Rend ce que chacun a reçu dans la seconde qui suit le retour.
fn received_within_a_second(restored: bool) -> [usize; 2] {
    let (mut a, mut b) = pair();
    run(&mut a, &mut b, 0, 2_000, false);
    for (side, me) in [(&a, "a"), (&b, "b")] {
        let set = [0x82, 0x00, 0x41, 0x33];
        for (entity, priority, payload) in [
            (
                format!("/t1/c42/obs/alert/{me}"),
                Priority::Flash,
                &b"1"[..],
            ),
            (format!("/t1/c42/obs/track/{me}"), Priority::Routine, b"2"),
            (
                format!("/t1/c42/state/status/{me}"),
                Priority::Immediate,
                &set,
            ),
        ] {
            side.1.push(write(&entity, priority, payload));
        }
    }
    run(&mut a, &mut b, 2_000, 7_000, true);
    let count = |side: &Peer| side.1.published().len();
    let before = [count(&a), count(&b)];
    if restored {
        a.0.link_restored(neighbor(2)).expect("appel");
    }
    run(&mut a, &mut b, 7_000, 8_000, false);
    [count(&a) - before[0], count(&b) - before[1]]
}

#[test]
fn without_the_call_nothing_crosses_before_the_periodic_exchange() {
    assert_eq!(received_within_a_second(false), [0, 0]);
}

#[test]
fn one_call_on_one_node_brings_everything_to_both_within_a_second() {
    assert_eq!(received_within_a_second(true), [3, 3]);
}

#[test]
fn a_call_asks_for_a_step_at_once() {
    let (mut a, mut b) = pair();
    run(&mut a, &mut b, 0, 2_000, false);
    assert_ne!(a.0.next_deadline().map(|at| at.0), Some(0));
    a.0.link_restored(neighbor(2)).expect("appel");
    assert_eq!(a.0.next_deadline().map(|at| at.0), Some(0));
}

#[test]
fn a_call_before_the_first_step_adds_no_frame() {
    let sent = |call: bool| {
        let (mut a, _b) = pair();
        if call {
            a.0.link_restored(neighbor(2)).expect("appel");
        }
        a.0.step(at(0)).expect("pas");
        a.0.step(at(10)).expect("pas");
        let sizes: Vec<usize> = a.2.sent.borrow().iter().map(|sent| sent.1).collect();
        sizes
    };
    assert_eq!(sent(true), sent(false));
}

#[test]
fn an_undeclared_neighbor_and_a_stopped_node_are_refused() {
    let (mut a, _b) = pair();
    let stranger = NodeId([9; 32]);
    assert_eq!(
        a.0.link_restored(stranger),
        Err(NodeError::UnknownNeighbor(stranger))
    );
    a.0.shutdown(at(0)).expect("arrêt");
    assert_eq!(a.0.link_restored(neighbor(2)), Err(NodeError::Stopped));
}

/// Nombre de trames que A a émises à chaque pas qui en a émis, de `from` à `to`.
fn sent_by_a(a: &mut Peer, b: &mut Peer, from: u64, to: u64) -> Vec<(u64, usize)> {
    let mut steps = Vec::new();
    for ms in (from..to).step_by(10) {
        let before = a.2.sent.borrow().len();
        run(a, b, ms, ms + 10, false);
        let sent = a.2.sent.borrow().len() - before;
        if sent > 0 {
            steps.push((ms, sent));
        }
    }
    steps
}

#[test]
fn a_second_call_200_ms_later_is_done_once_a_second_after_the_first() {
    let (mut a, mut b) = pair();
    run(&mut a, &mut b, 0, 2_000, false);
    a.0.link_restored(neighbor(2)).expect("appel");
    let first = sent_by_a(&mut a, &mut b, 2_000, 2_200);
    a.0.link_restored(neighbor(2)).expect("appel");
    assert_eq!(sent_by_a(&mut a, &mut b, 2_200, 2_210), []);
    assert_eq!(a.0.next_deadline().map(|due| due.0), Some(at(3_000).unix.0));
    let second = sent_by_a(&mut a, &mut b, 2_210, 6_000);
    // Une relance : deux trames au pas demandé, puis la suite de l'échange au pas suivant.
    assert_eq!(first, [(2_000, 2), (2_010, 1)]);
    assert_eq!(second, [(3_000, 2), (3_010, 1)]);
}

#[test]
fn a_hundred_calls_in_a_second_send_few_frames() {
    let (mut a, mut b) = pair();
    run(&mut a, &mut b, 0, 2_000, false);
    a.2.sent.borrow_mut().clear();
    b.2.sent.borrow_mut().clear();
    for ms in (2_000..3_000).step_by(10) {
        a.0.link_restored(neighbor(2)).expect("appel");
        run(&mut a, &mut b, ms, ms + 10, false);
    }
    run(&mut a, &mut b, 3_000, 6_000, false);
    let sent = [&a, &b].map(|side| side.2.sent.borrow().len());
    eprintln!("100 appels en 1 s : trames {sent:?}");
    // Deux relances : au premier appel, puis au terme de la seconde.
    assert!(sent[0] == 6 && sent[1] <= 5, "{sent:?}");
}

#[test]
fn what_waits_for_the_neighbor_still_leaves_after_a_call() {
    let left = |call: bool| {
        let (mut a, mut b) = pair();
        a.0.step(at(0)).expect("pas");
        a.1.push(write("/t1/c42/obs/track/a", Priority::Routine, &[7; 40]));
        a.0.step(at(10)).expect("pas");
        if call {
            a.0.link_restored(neighbor(2)).expect("appel");
            a.0.step(at(20)).expect("pas");
        }
        // Ce que A a émis s'est perdu ; B n'envoie que son empreinte.
        a.2.outbox.borrow_mut().clear();
        b.0.step(at(30)).expect("pas");
        a.2.sent.borrow_mut().clear();
        a.0.step(at(40)).expect("pas");
        let sizes: Vec<usize> = a.2.sent.borrow().iter().map(|sent| sent.1).collect();
        sizes
    };
    let held = left(false);
    assert_eq!(held.len(), 1, "{held:?}");
    assert!(left(true).contains(&held[0]), "{:?}", left(true));
}
