//! Relance sur réception, allumée par la nature du lien.

use crate::common::*;
use crate::node::builder;
use matrix::mx_core::Priority;
use matrix::LinkKind;
use matrix::NodeBuilder;
use mx_engine::{decode_frame, FrameBody};

/// Vrai si `a`, qui déclare `b` par `declare`, lui redit l'empreinte de son registre en recevant
/// sa première écriture après 5 s de silence.
fn restores(declare: fn(NodeBuilder<Host, Wire>) -> NodeBuilder<Host, Wire>) -> bool {
    let (wire_a, wire_b) = Wire::pair(1, 2);
    let (host_a, host_b) = (Host::default(), Host::default());
    let mut a = declare(builder(1, &host_a, &wire_a)).build().expect("nœud");
    let mut b = builder(2, &host_b, &wire_b)
        .neighbor(neighbor(1))
        .build()
        .expect("nœud");
    for _ in 0..10 {
        a.step(at(0)).expect("pas");
        b.step(at(0)).expect("pas");
    }
    a.step(at(0)).expect("pas");
    wire_b.inbox.borrow_mut().clear();

    host_b.push(write("/t1/c42/obs/track/a", Priority::Routine, b"ici"));
    b.step(at(5_000)).expect("pas");
    a.step(at(5_000)).expect("pas");
    let sent = wire_a.outbox.borrow();
    sent.iter()
        .any(|(_, frame)| matches!(decode_frame(frame), Ok(FrameBody::RegistryFingerprint(_))))
}

#[test]
fn an_ip_neighbor_heard_again_restores_the_exchange() {
    assert!(restores(|b| b.neighbor_over(neighbor(2), LinkKind::Ip)));
    // Le réglage du relais `Flash` ne l'éteint pas.
    assert!(restores(|b| b
        .neighbor_over(neighbor(2), LinkKind::Ip)
        .flash_relay(neighbor(2), false)));
}

#[test]
fn a_radio_or_undeclared_neighbor_heard_again_restores_nothing() {
    assert!(!restores(|b| b.neighbor_over(neighbor(2), LinkKind::Radio)));
    assert!(!restores(|b| b.neighbor(neighbor(2))));
    // Forcer le relais `Flash` n'allume pas la relance.
    assert!(!restores(|b| b
        .neighbor_over(neighbor(2), LinkKind::Radio)
        .flash_relay(neighbor(2), true)));
}
