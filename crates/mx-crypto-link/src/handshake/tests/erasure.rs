//! Quand les clés de session de lien sont effacées de la mémoire, vu par le témoin du chiffre.

use super::*;
use crate::cipher::witness::held;

/// Passé l'échéance des deux nœuds : 24 h, et 30 min de plus pour le secours.
const DAY: u64 = 88_200_000;

/// Le nombre de chiffres qui tiennent encore l'une des clés de `keys`.
fn still_held(keys: &[[u8; 32]]) -> usize {
    held().iter().filter(|&key| keys.contains(key)).count()
}

/// Les clés posées depuis `before`.
fn since(before: &[[u8; 32]]) -> Vec<[u8; 32]> {
    held()
        .into_iter()
        .filter(|key| !before.contains(key))
        .collect()
}

#[test]
fn a_finished_handshake_leaves_only_the_two_transport_keys_of_each_node() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    let keys = held();
    assert_eq!(keys.len(), 4);
    assert!(keys.iter().all(|key| *key != [0; 32]));
    // Deux sens, chacun tenu par les deux nœuds.
    assert!(keys.iter().all(|key| still_held(&[*key]) == 2));
}

#[test]
fn the_replaced_keys_are_erased_at_the_end_of_the_guard_and_not_before() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    let old = held();
    complete(&mut a, &mut b, Millis(DAY));
    assert_eq!(still_held(&old), 4);
    assert_eq!(since(&old).len(), 4);

    // `a` a lu une trame de données sous la nouvelle session : 10 s. `b` n'en a lu aucune : 5 min.
    a.session_proven(Millis(DAY), FrameKind::Data);
    a.poll(Millis(DAY + 9_999)).unwrap();
    assert_eq!(still_held(&old), 4);
    a.poll(Millis(DAY + 10_000)).unwrap();
    assert_eq!(still_held(&old), 2);
    b.poll(Millis(DAY + 299_999)).unwrap();
    assert_eq!(still_held(&old), 2);
    b.poll(Millis(DAY + 300_000)).unwrap();
    assert_eq!(still_held(&old), 0);
    assert_eq!(held().len(), 4);
}

#[test]
fn a_second_replacement_erases_the_oldest_keys_at_once() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    let first = held();
    complete(&mut a, &mut b, Millis(DAY));
    let second = since(&first);
    complete(&mut a, &mut b, Millis(2 * DAY));
    assert_eq!(still_held(&first), 0);
    assert_eq!(still_held(&second), 4);
    assert_eq!(held().len(), 8);
}

#[test]
fn closing_a_session_erases_its_keys_and_those_it_had_replaced() {
    let (mut a, mut node) = pair();
    complete(&mut a, &mut node, Millis(0));
    drop(a);
    node.timing.doubt_wait = DelayMillis(0);
    let ours = sent(node.unreadable_frame(Millis(1)).unwrap());
    let answer = sent(side(SEED_A, SEED_B).receive(Millis(1), &ours).unwrap());
    sent(node.receive(Millis(1), &answer).unwrap());
    let third = captured_third(&mut node, SEED_A, SEED_B, 0x70);
    node.receive(Millis(1), &third).unwrap();
    // La session fermée, celle qu'elle remplace et la nôtre, non confirmée.
    assert_eq!(held().len(), 6);
    for at in &SENDS[1..] {
        node.poll(Millis(1 + at)).unwrap();
    }
    assert_eq!(held().len(), 6);
    let closed = node.poll(Millis(1 + EXPIRY)).unwrap();
    assert!(matches!(closed[..], [Action::Closed(_)]));
    assert_eq!(held(), Vec::<[u8; 32]>::new());
}

#[test]
fn an_unconfirmed_handshake_given_up_erases_its_keys() {
    let (mut a, mut b) = pair();
    let message1 = sent(a.poll(Millis(0)).unwrap());
    let message2 = sent(b.receive(Millis(0), &message1).unwrap());
    sent(a.receive(Millis(0), &message2).unwrap());
    assert_eq!(held().len(), 2);
    for at in &SENDS[1..] {
        a.poll(Millis(*at)).unwrap();
    }
    assert_eq!(held().len(), 2);
    a.poll(Millis(EXPIRY)).unwrap();
    assert_eq!(a.unconfirmed(), None);
    assert_eq!(held(), Vec::<[u8; 32]>::new());
}

#[test]
fn dropping_the_link_erases_every_key() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    complete(&mut a, &mut b, Millis(DAY));
    let message1 = sent(a.poll(Millis(2 * DAY)).unwrap());
    let message2 = sent(b.receive(Millis(2 * DAY), &message1).unwrap());
    sent(a.receive(Millis(2 * DAY), &message2).unwrap());
    // Chez `a`, la session courante et la non confirmée : son `poll` a effacé la remplacée,
    // expirée. Chez `b`, sans `poll` depuis, la courante et la remplacée.
    assert_eq!(held().len(), 8);
    drop(a);
    drop(b);
    assert_eq!(held(), Vec::<[u8; 32]>::new());
}

#[test]
fn resetting_erases_the_current_replaced_and_unconfirmed_keys() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    complete(&mut a, &mut b, Millis(DAY));
    let message1 = sent(a.poll(Millis(2 * DAY)).unwrap());
    let message2 = sent(b.receive(Millis(2 * DAY), &message1).unwrap());
    sent(a.receive(Millis(2 * DAY), &message2).unwrap());
    drop(b);
    assert!(!held().is_empty());
    a.reset();
    assert_eq!(held(), Vec::<[u8; 32]>::new());
}
