//! Rafale d'objets nouveaux sur un lien à 200 o : le voisin ne connaît aucun des noms.

use matrix::mx_core::Priority;

use crate::common::*;
use crate::node::{pair, run};

/// Objets nouveaux que le voisin a publiés, 5 s puis 40 s après qu'ils ont été écrits d'un coup.
/// La réconciliation périodique tombe entre les deux. `repeat` : renvoi des alertes actif.
fn burst(objects: usize, repeat: bool) -> (usize, usize) {
    let (mut a, host_a, mut b, host_b) = pair(repeat);
    let now = run(&mut a, &mut b, 0, 50);
    for n in 0..objects {
        // Plus de 90 o : la trame porte l'identifiant court du nom, pas le nom.
        let entity = format!("/t1/c42/obs/track/{n:02}");
        host_a.push(write(&entity, Priority::Flash, &[7; 100]));
    }
    let now = run(&mut a, &mut b, now, 50);
    let soon = host_b.published().len();
    run(&mut a, &mut b, now, 350);
    (soon, host_b.published().len())
}

#[test]
fn a_burst_of_20_new_objects_arrives_before_the_periodic_reconciliation() {
    assert_eq!(burst(20, false), (20, 20));
}

#[test]
fn a_burst_of_64_new_objects_arrives_before_the_periodic_reconciliation() {
    assert_eq!(burst(64, false), (64, 64));
}

/// La limite de la façade, renvoi coupé : au-delà de 64, le reste attend la réconciliation, sans
/// signalement.
#[test]
fn a_burst_of_65_new_objects_waits_for_the_periodic_reconciliation() {
    assert_eq!(burst(65, false), (64, 65));
}

#[test]
fn the_resends_deliver_the_object_a_burst_of_65_would_leave_waiting() {
    assert_eq!(burst(65, true), (65, 65));
}
