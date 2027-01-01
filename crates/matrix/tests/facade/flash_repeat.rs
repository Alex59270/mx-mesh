//! Renvoi d'une alerte `Flash` depuis la façade : actif vers tout voisin, coupé par voisin.

use crate::common::*;
use crate::flash_relay::{Declare, Net};
use matrix::mx_core::Priority;
use matrix::{BuildError, LinkKind};

/// Un bout de chaîne, dont le lien n'est pas déclaré.
const END: Declare = |b| b.neighbor(neighbor(2));

/// Le premier écrit l'alerte à 0 et son envoi est perdu.
fn lost_alert(first: Declare) -> Net {
    let middle: Declare = |b| b.neighbor(neighbor(1)).neighbor(neighbor(3));
    let mut net = Net::new([first, middle, END]);
    net.write_lost(0, Priority::Flash, 0);
    net
}

#[test]
fn a_lost_alert_is_sent_again_to_every_neighbor_whatever_its_link() {
    let declared: [Declare; 3] = [
        END,
        |b| b.neighbor_over(neighbor(2), LinkKind::Ip),
        |b| b.neighbor_over(neighbor(2), LinkKind::Radio),
    ];
    for first in declared {
        let mut net = lost_alert(first);
        net.settle(2_999);
        assert_eq!(net.alerts(1), 0);
        net.settle(3_000);
        assert_eq!(net.alerts(1), 1);
        net.settle(8_000);
        assert_eq!(net.alerts(1), 1, "l'hôte n'en voit qu'une");
    }
}

#[test]
fn the_node_asks_to_be_stepped_when_the_resend_is_due() {
    let net = lost_alert(END);
    let due = net.next_deadline(0).expect("échéance");
    assert!(due <= at(3_000).unix, "{due:?}");
}

#[test]
fn the_host_turns_the_resend_off_for_one_neighbor() {
    let off: [Declare; 2] = [
        |b| b.neighbor(neighbor(2)).flash_repeat(neighbor(2), false),
        |b| {
            b.flash_repeat(neighbor(2), true)
                .flash_repeat(neighbor(2), false)
                .neighbor(neighbor(2))
        },
    ];
    for first in off {
        let mut net = lost_alert(first);
        net.settle(8_000);
        assert_eq!(net.alerts(1), 0);
    }
}

#[test]
fn turning_the_resend_off_for_one_neighbor_leaves_it_on_for_the_other() {
    let both: Declare = |b| {
        b.neighbor(neighbor(2))
            .neighbor(neighbor(3))
            .flash_repeat(neighbor(2), false)
    };
    let other: Declare = |b| b.neighbor(neighbor(1));
    let mut net = Net::new([both, other, other]);
    net.write_lost(0, Priority::Flash, 0);
    net.settle(8_000);
    assert_eq!([net.alerts(1), net.alerts(2)], [0, 1]);
}

#[test]
fn a_resend_setting_for_an_undeclared_neighbor_is_refused() {
    let (host, wire) = (Host::default(), Wire::alone(1));
    let built = crate::node::builder(1, &host, &wire)
        .neighbor(neighbor(2))
        .flash_repeat(neighbor(3), false)
        .build();
    assert!(
        matches!(built, Err(BuildError::UnknownNeighbor(id)) if id == neighbor(3)),
        "{built:?}"
    );
}
