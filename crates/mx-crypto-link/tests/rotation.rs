//! Plusieurs clés partagées sur un même lien.

mod common;

use std::collections::BTreeSet;

use common::{Pipe, A, B};
use mx_core::NodeId;
use mx_crypto_link::{
    AeadPskLink, Epoch, EpochError, EpochStore, KeyError, KeyId, LinkBudget, LinkPeers, Psk,
};
use mx_ports::{Destination, Frame, Transport};
use proptest::prelude::*;

struct At(u32);

impl EpochStore for At {
    fn next_epoch(&mut self) -> Result<Epoch, EpochError> {
        Ok(Epoch(self.0))
    }
}

fn id(number: u8) -> KeyId {
    KeyId::try_from(number).expect("numéro de clé")
}

/// La PSK que l'opérateur distribue sous ce numéro.
fn psk(number: u8) -> Psk {
    Psk::new([number; 32])
}

struct Node {
    link: AeadPskLink<Pipe>,
    wire: Pipe,
    neighbor: NodeId,
}

impl Node {
    /// Ouvre à l'époque `epoch` avec la première clé de `numbers`, puis ajoute les suivantes.
    fn open(local: NodeId, epoch: u32, numbers: &[u8]) -> Self {
        let neighbor = if local == A { B } else { A };
        let wire = Pipe::default();
        let [first, others @ ..] = numbers else {
            panic!("au moins une clé");
        };
        let link = AeadPskLink::open(
            wire.clone(),
            LinkPeers { local, neighbor },
            id(*first),
            &psk(*first),
            LinkBudget(1_232),
            &mut At(epoch),
        )
        .expect("lien ouvert");
        let mut node = Self {
            link,
            wire,
            neighbor,
        };
        for &number in others {
            node.add(number);
        }
        node
    }

    fn add(&mut self, number: u8) {
        self.link
            .add_key(id(number), &psk(number))
            .expect("clé ajoutée");
    }

    fn remove(&mut self, number: u8) {
        self.link.remove_key(id(number)).expect("clé retirée");
    }

    fn keys(&self) -> Vec<u8> {
        self.link.key_ids().map(KeyId::get).collect()
    }

    fn send(&mut self) -> Vec<u8> {
        let frame = Frame {
            bytes: b"charge".to_vec(),
        };
        self.link
            .send(&Destination::Peer(self.neighbor), frame)
            .expect("émise");
        self.wire.take_sent().pop().expect("une trame sur le fil")
    }

    /// Vrai si la trame du voisin est rendue.
    fn receive(&mut self, frame: &[u8]) -> bool {
        self.wire.deliver(self.neighbor, frame);
        self.link.poll_recv().is_some()
    }

    /// La clé utilisée et la clé annoncée par la prochaine trame émise.
    fn next_octet(&mut self) -> (u8, u8) {
        let octet = self.send()[0];
        (octet >> 4, octet & 0x0f)
    }

    /// Les clés utilisées par les `count` prochaines trames.
    fn used(&mut self, count: usize) -> Vec<u8> {
        (0..count).map(|_| self.next_octet().0).collect()
    }
}

/// `base` seize fois, puis un essai toutes les quatre trames, `probes` dans l'ordre.
fn probing(base: u8, probes: &[u8]) -> Vec<u8> {
    let mut keys = vec![base; 16];
    for &probe in probes {
        keys.extend([probe, base, base, base]);
    }
    keys
}

#[test]
fn keys_are_listed_in_the_order_they_were_added_and_the_last_one_is_announced() {
    let mut a = Node::open(A, 1, &[5]);
    assert_eq!(a.keys(), [5]);
    assert_eq!(a.next_octet(), (5, 5));
    a.add(9);
    a.add(2);
    assert_eq!(a.keys(), [5, 9, 2]);
    assert_eq!(a.next_octet(), (2, 2));
}

#[test]
fn a_fourth_key_and_a_number_already_active_are_refused_and_change_nothing() {
    let mut a = Node::open(A, 1, &[1, 2]);
    assert_eq!(
        a.link.add_key(id(1), &psk(7)),
        Err(KeyError::AlreadyActive(id(1)))
    );
    a.add(3);
    assert_eq!(a.link.add_key(id(4), &psk(4)), Err(KeyError::Full(id(4))));
    assert_eq!(
        a.link.add_key(id(3), &psk(3)),
        Err(KeyError::AlreadyActive(id(3)))
    );
    assert_eq!(a.keys(), [1, 2, 3]);
    assert_eq!(a.next_octet(), (3, 3));
}

#[test]
fn an_unknown_number_and_the_last_active_key_cannot_be_removed() {
    let mut a = Node::open(A, 1, &[1]);
    assert_eq!(a.link.remove_key(id(2)), Err(KeyError::Unknown(id(2))));
    assert_eq!(a.link.remove_key(id(1)), Err(KeyError::LastKey(id(1))));
    assert_eq!(a.keys(), [1]);
    assert_eq!(a.next_octet(), (1, 1));
}

#[test]
fn removing_a_key_keeps_the_order_of_the_others() {
    for (removed, left, latest) in [(1, [2, 3], 3), (2, [1, 3], 3), (3, [1, 2], 2)] {
        let mut a = Node::open(A, 1, &[1, 2, 3]);
        a.remove(removed);
        assert_eq!(a.keys(), left, "retrait de {removed}");
        assert_eq!(a.next_octet(), (latest, latest), "retrait de {removed}");
        a.add(4);
        assert_eq!(a.keys(), [left[0], left[1], 4]);
    }
}

#[test]
fn a_removed_key_is_refused_and_counted_at_once() {
    let mut a = Node::open(A, 1, &[1]);
    let mut b = Node::open(B, 2, &[1, 2]);
    let in_flight = a.send();
    b.remove(1);
    assert!(!b.receive(&in_flight));
    assert_eq!(b.link.stats().unknown_key, 1);
}

#[test]
fn a_node_uses_the_announced_key_when_it_has_it() {
    let mut a = Node::open(A, 1, &[1]);
    let mut b = Node::open(B, 2, &[1, 2]);
    assert_eq!(b.next_octet(), (2, 2));
    assert!(b.receive(&a.send()));
    assert_eq!(b.next_octet(), (1, 2));
    assert!(a.receive(&b.send()));
    assert_eq!(a.next_octet(), (1, 1));
    a.add(2);
    assert_eq!(a.next_octet(), (2, 2));
}

/// Sauvegarde restaurée chez le voisin : il change de PSK et son époque repart plus bas.
#[test]
fn a_new_key_at_a_lower_epoch_is_accepted_and_its_announcement_followed() {
    let mut a = Node::open(A, 100, &[1]);
    let mut b = Node::open(B, 1, &[1]);
    assert!(b.receive(&a.send()));
    b.add(2);
    let mut restored = Node::open(A, 5, &[2]);
    assert!(b.receive(&restored.send()));
    assert!(b.receive(&restored.send()));
    assert_eq!(b.next_octet(), (2, 2));
    assert_eq!(b.link.stats().old_epoch, 0);
}

#[test]
fn the_same_epoch_and_counter_under_two_keys_are_both_read() {
    let mut b = Node::open(B, 1, &[1, 2]);
    let first = Node::open(A, 7, &[1]).send();
    let second = Node::open(A, 7, &[2]).send();
    for frame in [&first, &second] {
        assert!(b.receive(frame));
    }
    for frame in [&first, &second] {
        assert!(!b.receive(frame));
    }
    assert_eq!(b.link.stats().replayed, 2);
}

#[test]
fn an_earlier_epoch_is_refused_under_its_own_key() {
    let mut b = Node::open(B, 1, &[1, 2]);
    let late = Node::open(A, 3, &[2]).send();
    assert!(b.receive(&Node::open(A, 4, &[2]).send()));
    assert!(b.receive(&Node::open(A, 2, &[1]).send()));
    assert!(!b.receive(&late));
    assert_eq!(b.link.stats().old_epoch, 1);
}

#[test]
fn an_unseen_frame_of_an_earlier_opening_is_accepted_under_a_key_that_saw_nothing_later() {
    let mut b = Node::open(B, 1, &[1, 2]);
    let unseen = Node::open(A, 3, &[2]).send();
    assert!(b.receive(&Node::open(A, 4, &[1]).send()));
    assert_eq!(b.next_octet(), (1, 2));
    assert!(b.receive(&unseen));
    // Elle fait redescendre ou remonter l'annonce, jusqu'à la trame suivante du voisin.
    assert_eq!(b.next_octet(), (2, 2));
    assert!(!b.receive(&unseen));
    assert_eq!(b.link.stats().replayed, 1);
}

#[test]
fn removing_the_old_key_ends_the_late_announcement_of_an_earlier_opening() {
    let mut b = Node::open(B, 1, &[1, 2, 3]);
    let mut earlier = Node::open(A, 3, &[1]);
    let unseen = earlier.send();
    assert!(b.receive(&Node::open(A, 4, &[2]).send()));
    assert_eq!(b.next_octet(), (2, 3));
    b.remove(1);
    assert!(!b.receive(&unseen));
    assert_eq!(b.next_octet(), (2, 3));
}

/// Sauvegarde restaurée qui redonne au voisin l'époque de sa dernière annonce suivie.
#[test]
fn an_epoch_taken_again_freezes_the_announcement_until_the_counter_catches_up() {
    let mut b = Node::open(B, 1, &[1, 2]);
    let mut a = Node::open(A, 7, &[1]);
    for _ in 0..3 {
        assert!(b.receive(&a.send()));
    }
    let mut restored = Node::open(A, 7, &[2]);
    for used in [1, 1, 2] {
        assert!(b.receive(&restored.send()));
        assert_eq!(b.next_octet(), (used, 2));
    }
}

/// Un numéro retiré puis redonné, avec une autre PSK, repart sans rien avoir vu.
#[test]
fn a_number_removed_then_reused_gets_a_fresh_window() {
    let mut b = Node::open(B, 1, &[1, 2]);
    assert!(b.receive(&Node::open(A, 9, &[2]).send()));
    b.remove(2);
    let other = Psk::new([0x77; 32]);
    b.link.add_key(id(2), &other).expect("clé ajoutée");
    let mut a = Node::open(A, 3, &[1]);
    a.link
        .add_key(id(2), &Psk::new([0x77; 32]))
        .expect("clé ajoutée");
    assert!(b.receive(&a.send()));
    assert_eq!(b.link.stats().old_epoch, 0);
}

#[test]
fn a_late_frame_of_the_same_opening_leaves_the_announcement() {
    let mut a = Node::open(A, 7, &[1]);
    let mut b = Node::open(B, 1, &[1, 2, 3]);
    let late = a.send();
    a.add(2);
    assert!(b.receive(&a.send()));
    assert_eq!(b.next_octet(), (2, 3));
    // Première trame reçue sous la clé 1 : elle avance sa position, mais elle est en retard.
    assert!(b.receive(&late));
    assert_eq!(b.next_octet(), (2, 3));
    a.remove(2);
    assert!(b.receive(&a.send()));
    assert_eq!(b.next_octet(), (1, 3));
}

/// Deux liens ouverts à la même époque : à compteur égal, la trame n'est pas en retard.
#[test]
fn a_frame_at_the_counter_of_the_last_announcement_is_not_late() {
    let mut b = Node::open(B, 1, &[1, 2, 3]);
    assert!(b.receive(&Node::open(A, 7, &[1]).send()));
    assert_eq!(b.next_octet(), (1, 3));
    assert!(b.receive(&Node::open(A, 7, &[2]).send()));
    assert_eq!(b.next_octet(), (2, 3));
}

#[test]
fn a_frame_that_does_not_advance_its_key_leaves_the_announcement() {
    let mut old = Node::open(A, 1, &[1]);
    let mut new = Node::open(A, 2, &[3]);
    let mut b = Node::open(B, 1, &[1, 3, 2]);
    let earlier = old.send();
    assert!(b.receive(&old.send()));
    assert!(b.receive(&new.send()));
    assert_eq!(b.next_octet(), (3, 2));
    assert!(b.receive(&earlier));
    assert_eq!(b.next_octet(), (3, 2));
}

#[test]
fn the_announcement_goes_down_when_one_node_removes_its_latest_key() {
    let mut a = Node::open(A, 1, &[1, 2, 3]);
    let mut b = Node::open(B, 2, &[1, 2, 3]);
    assert!(b.receive(&a.send()));
    assert!(a.receive(&b.send()));
    a.remove(3);
    assert!(b.receive(&a.send()));
    assert_eq!(b.next_octet(), (2, 3));
    assert!(a.receive(&b.send()));
    assert_eq!(a.next_octet(), (2, 2));
}

#[test]
fn an_announcement_naming_a_key_removed_here_since_leaves_the_latest_in_use() {
    let mut a = Node::open(A, 1, &[1, 2]);
    let mut b = Node::open(B, 2, &[1, 2, 3]);
    assert!(b.receive(&a.send()));
    assert_eq!(b.next_octet(), (2, 3));
    b.remove(2);
    assert_eq!(b.next_octet(), (3, 3));
}

#[test]
fn a_forged_altered_or_replayed_announcement_has_no_effect() {
    let mut a = Node::open(A, 1, &[1]);
    let mut b = Node::open(B, 2, &[1, 2, 3]);
    let first = a.send();
    assert!(b.receive(&first));
    a.add(2);
    let second = a.send();
    // Annonce réécrite, corps altéré, sceau altéré : l'annonce de la clé 1 reste.
    for at in [0, 9, second.len() - 1] {
        let mut altered = second.clone();
        altered[at] ^= 0x01;
        assert!(!b.receive(&altered), "octet {at}");
        assert_eq!(b.next_octet(), (1, 3), "octet {at}");
    }
    assert_eq!(b.link.stats().unauthenticated, 3);
    assert!(b.receive(&second));
    assert_eq!(b.next_octet(), (2, 3));
    assert!(!b.receive(&first));
    assert_eq!(b.next_octet(), (2, 3));
    assert_eq!(b.link.stats().replayed, 1);
}

/// A : K1, K2 ; B : K2, K3 ; chacun a suivi une annonce de K1. K2 est commune.
#[test]
fn two_nodes_sharing_a_key_still_read_each_other() {
    let mut a = Node::open(A, 1, &[1]);
    let mut b = Node::open(B, 2, &[1]);
    assert!(b.receive(&a.send()));
    assert!(a.receive(&b.send()));
    a.add(2);
    b.add(2);
    b.add(3);
    b.remove(1);
    let (mut to_b, mut to_a) = (0, 0);
    for _ in 0..64 {
        let frame = a.send();
        to_b += u32::from(b.receive(&frame));
        let frame = b.send();
        to_a += u32::from(a.receive(&frame));
    }
    assert!(to_b > 0 && to_a > 0, "vers B : {to_b}, vers A : {to_a}");
}

/// B porte encore sous le numéro 2 une autre PSK que A.
#[test]
fn a_number_given_again_before_every_node_dropped_it_can_leave_one_direction_mute() {
    let mut a = Node::open(A, 1, &[1, 2]);
    let mut b = Node::open(B, 2, &[1]);
    b.link.add_key(id(2), &psk(9)).expect("clé ajoutée");
    let (mut to_b, mut to_a) = (0, 0);
    for _ in 0..64 {
        let frame = a.send();
        to_b += u32::from(b.receive(&frame));
        let frame = b.send();
        to_a += u32::from(a.receive(&frame));
    }
    // B lit un essai de A toutes les quatre trames : il ne reste jamais assez longtemps sans lecture
    // pour essayer une autre clé, et émet toujours avec la 2.
    assert_eq!((to_b, to_a), (12, 0));
    b.remove(2);
    b.add(2);
    for _ in 0..8 {
        let frame = a.send();
        assert!(b.receive(&frame));
        let frame = b.send();
        assert!(a.receive(&frame));
    }
}

#[test]
fn sixteen_frames_leave_without_a_reading_before_one_in_four_tries_another_key() {
    let mut a = Node::open(A, 1, &[1, 2]);
    assert_eq!(a.used(28), probing(2, &[1, 1, 1]));
}

/// Le silence commence à un compteur quelconque du lien.
#[test]
fn the_seventeenth_frame_of_a_silence_tries_another_key_wherever_the_counter_stands() {
    for sent_before in 0..4 {
        let mut a = Node::open(A, 1, &[1, 2]);
        let mut b = Node::open(B, 2, &[2]);
        a.used(sent_before);
        assert!(a.receive(&b.send()));
        assert_eq!(a.used(24), probing(2, &[1, 1]), "{sent_before} avant");
    }
}

#[test]
fn the_other_keys_are_tried_in_turn_and_the_latest_stays_announced() {
    let mut a = Node::open(A, 1, &[1, 2, 3]);
    let octets: Vec<(u8, u8)> = (0..28).map(|_| a.next_octet()).collect();
    let used: Vec<u8> = octets.iter().map(|&(used, _)| used).collect();
    assert_eq!(used, probing(3, &[1, 2, 1]));
    assert!(octets.iter().all(|&(_, latest)| latest == 3));
}

#[test]
fn a_single_key_is_used_whatever_the_silence() {
    let mut a = Node::open(A, 1, &[7]);
    assert_eq!(a.used(40), [7; 40]);
}

#[test]
fn a_frame_refused_before_sealing_is_not_counted_as_silence() {
    let mut a = Node::open(A, 1, &[1, 2]);
    assert_eq!(a.used(10), [2; 10]);
    for _ in 0..10 {
        let frame = Frame {
            bytes: b"charge".to_vec(),
        };
        assert!(a.link.send(&Destination::Peer(A), frame).is_err());
    }
    assert_eq!(a.used(7), [2, 2, 2, 2, 2, 2, 1]);
}

#[test]
fn the_first_frame_read_stops_the_tries() {
    let mut a = Node::open(A, 1, &[1, 2]);
    let mut b = Node::open(B, 2, &[2]);
    assert_eq!(a.used(20), probing(2, &[1]));
    assert!(a.receive(&b.send()));
    assert_eq!(a.used(20), probing(2, &[1]));
}

/// Une trame en retard est rendue sans avancer la position de sa clé.
#[test]
fn a_frame_read_late_stops_the_tries_too() {
    let mut a = Node::open(A, 1, &[1, 2]);
    let mut b = Node::open(B, 2, &[2]);
    let late = b.send();
    assert!(a.receive(&b.send()));
    assert_eq!(a.used(20), probing(2, &[1]));
    assert!(a.receive(&late));
    assert_eq!(a.used(20), probing(2, &[1]));
}

#[test]
fn an_altered_replayed_or_foreign_frame_does_not_stop_the_tries() {
    let mut a = Node::open(A, 1, &[1, 2]);
    let mut b = Node::open(B, 2, &[2]);
    let first = b.send();
    let mut altered = b.send();
    let last = altered.len() - 1;
    altered[last] ^= 0x01;
    let other = b.send();
    assert!(a.receive(&first));
    assert_eq!(a.used(10), [2; 10]);
    assert!(!a.receive(&first));
    assert!(!a.receive(&altered));
    a.wire.deliver(NodeId([0xcc; 32]), &other);
    assert!(a.link.poll_recv().is_none());
    assert_eq!(a.used(10), [2, 2, 2, 2, 2, 2, 1, 2, 2, 2]);
}

/// Une trame du voisin sous la clé 1, qui annonce la clé 3.
fn under_key_1_announcing_key_3(epoch: u32) -> Vec<u8> {
    let mut b = Node::open(B, epoch, &[1]);
    assert!(b.receive(&Node::open(A, 1, &[1]).send()));
    b.add(3);
    for _ in 0..4 {
        b.send();
    }
    b.send()
}

#[test]
fn the_last_key_read_is_used_when_the_announced_one_is_absent_until_it_is_removed() {
    let mut a = Node::open(A, 1, &[1, 4, 2]);
    assert!(a.receive(&under_key_1_announcing_key_3(9)));
    assert_eq!(a.next_octet(), (1, 2));
    a.remove(1);
    assert_eq!(a.next_octet(), (2, 2));
}

#[test]
fn a_frame_whose_announcement_is_late_still_gives_the_last_key_read() {
    let mut a = Node::open(A, 1, &[1, 2, 4]);
    let late = Node::open(B, 9, &[2]).send();
    assert!(a.receive(&under_key_1_announcing_key_3(9)));
    assert_eq!(a.next_octet(), (1, 4));
    assert!(a.receive(&late));
    assert_eq!(a.next_octet(), (2, 4));
}

#[test]
fn a_frame_that_does_not_advance_its_key_leaves_the_last_key_read() {
    let mut a = Node::open(A, 1, &[1, 2, 4]);
    let mut b = Node::open(B, 9, &[2]);
    let late = b.send();
    assert!(a.receive(&b.send()));
    assert!(a.receive(&under_key_1_announcing_key_3(9)));
    assert!(a.receive(&late));
    assert_eq!(a.next_octet(), (1, 4));
}

/// Sauvegarde restaurée : le voisin change de PSK et reprend l'époque de la dernière annonce
/// suivie. Nous le lisons, donc nous n'essayons aucune autre clé, mais il refuse nos trames.
#[test]
fn a_restored_neighbor_refuses_our_frames_until_the_old_key_is_removed() {
    let mut b = Node::open(B, 1, &[1, 2]);
    let mut a = Node::open(A, 7, &[1]);
    for _ in 0..100 {
        assert!(b.receive(&a.send()));
    }
    let mut restored = Node::open(A, 7, &[2]);
    for _ in 0..40 {
        assert!(b.receive(&restored.send()));
        let frame = b.send();
        assert!(!restored.receive(&frame));
    }
    assert_eq!(restored.link.stats().unknown_key, 40);
    b.remove(1);
    let frame = b.send();
    assert!(restored.receive(&frame));
}

#[test]
fn one_frame_in_four_is_refused_by_a_neighbor_that_holds_only_the_latest_key() {
    let mut a = Node::open(A, 1, &[1, 2]);
    let mut b = Node::open(B, 2, &[2]);
    for _ in 0..16 {
        assert!(b.receive(&a.send()));
    }
    let read = (0..40).filter(|_| b.receive(&a.send())).count();
    assert_eq!(read, 30);
    assert_eq!(b.link.stats().unknown_key, 10);
}

#[test]
fn debug_lists_the_key_numbers() {
    let a = Node::open(A, 1, &[5, 9]);
    let shown = format!("{:?}", a.link);
    assert!(shown.contains("keys: [KeyId(5), KeyId(9)]"), "{shown}");
}

#[test]
fn every_refusal_names_its_key_number() {
    for (error, text) in [
        (KeyError::Full(id(4)), "jeu de clés plein, numéro 4 refusé"),
        (KeyError::AlreadyActive(id(4)), "numéro de clé 4 déjà actif"),
        (KeyError::Unknown(id(4)), "numéro de clé 4 inconnu"),
        (
            KeyError::LastKey(id(4)),
            "clé 4 : la dernière active ne se retire pas",
        ),
    ] {
        assert_eq!(error.to_string(), text);
    }
}

/// Dernier numéro du jeu : au-delà, plus aucune PSK n'est distribuée.
const LAST_NUMBER: u8 = 15;

#[derive(Debug, Clone)]
enum Step {
    /// L'opérateur donne au nœud la clé suivante de sa série, `skip` numéros plus loin.
    Add {
        side: usize,
        skip: u8,
    },
    Remove {
        side: usize,
        at: usize,
    },
    Send {
        side: usize,
    },
    /// Livre au nœud l'une des trames en route vers lui ; les autres attendent ou se perdent.
    Deliver {
        side: usize,
        at: usize,
    },
}

fn step() -> impl Strategy<Value = Step> {
    let side = 0usize..2;
    prop_oneof![
        1 => (side.clone(), 0u8..2).prop_map(|(side, skip)| Step::Add { side, skip }),
        1 => (side.clone(), 0usize..3).prop_map(|(side, at)| Step::Remove { side, at }),
        3 => side.clone().prop_map(|side| Step::Send { side }),
        3 => (side, any::<usize>()).prop_map(|(side, at)| Step::Deliver { side, at }),
    ]
}

/// Ce qu'un pas a produit.
enum Outcome {
    Nothing,
    Emitted { side: usize, frame: Vec<u8> },
    Rendered(Vec<u8>),
}

/// Deux liens et les trames en route vers chacun.
struct Pair {
    nodes: [Node; 2],
    highest: [u8; 2],
    in_flight: [Vec<Vec<u8>>; 2],
}

impl Pair {
    fn new() -> Self {
        Self {
            nodes: [Node::open(A, 1, &[0]), Node::open(B, 2, &[0])],
            highest: [0; 2],
            in_flight: Default::default(),
        }
    }

    fn apply(&mut self, step: &Step) -> Outcome {
        match *step {
            Step::Add { side, skip } => {
                let number = self.highest[side] + 1 + skip;
                if number <= LAST_NUMBER && self.nodes[side].keys().len() < 3 {
                    self.highest[side] = number;
                    self.nodes[side].add(number);
                }
            }
            Step::Remove { side, at } => {
                let keys = self.nodes[side].keys();
                if keys.len() > 1 {
                    self.nodes[side].remove(keys[at % keys.len()]);
                }
            }
            Step::Send { side } => {
                let frame = self.nodes[side].send();
                self.in_flight[1 - side].push(frame.clone());
                return Outcome::Emitted { side, frame };
            }
            Step::Deliver { side, at } => {
                if !self.in_flight[side].is_empty() {
                    let frame = self.in_flight[side][at % self.in_flight[side].len()].clone();
                    if self.nodes[side].receive(&frame) {
                        return Outcome::Rendered(frame);
                    }
                }
            }
        }
        Outcome::Nothing
    }

    fn share_a_key(&self) -> bool {
        let theirs = self.nodes[1].keys();
        self.nodes[0].keys().iter().any(|key| theirs.contains(key))
    }
}

proptest! {
    // Environ un tirage sur deux ne laisse aucune clé commune et ne compte pas.
    #![proptest_config(ProptestConfig {
        cases: 2_048,
        max_global_rejects: 8_192,
        ..ProptestConfig::default()
    })]

    /// Après des ajouts, des retraits, des pertes et du désordre, sans plus aucun changement ni
    /// perte, deux liens qui partagent une clé se lisent. Les époques ne reculent pas.
    #[test]
    fn two_links_sharing_a_key_are_never_stuck(
        steps in prop::collection::vec(step(), 0..120),
        first in 0usize..2,
    ) {
        let mut pair = Pair::new();
        for step in &steps {
            pair.apply(step);
        }
        prop_assume!(pair.share_a_key());
        let mut read = [false; 2];
        for _ in 0..32 {
            for side in [first, 1 - first] {
                let frame = pair.nodes[side].send();
                read[1 - side] |= pair.nodes[1 - side].receive(&frame);
            }
        }
        prop_assert_eq!(read, [true; 2], "{:?} et {:?}", pair.nodes[0].keys(), pair.nodes[1].keys());
    }

    /// Ajouts, retraits, pertes et désordre des deux côtés, sans jamais remettre une PSK retirée.
    #[test]
    fn no_frame_is_accepted_twice_and_no_nonce_is_reused(
        steps in prop::collection::vec(step(), 0..120),
    ) {
        let mut pair = Pair::new();
        let mut sent = BTreeSet::new();
        let mut accepted = BTreeSet::new();
        for step in &steps {
            match pair.apply(step) {
                // Époque et compteur, propres à l'émetteur : jamais repris, quelle que soit la
                // clé.
                Outcome::Emitted { side, frame } => {
                    prop_assert!(sent.insert((side, frame[1..9].to_vec())));
                }
                Outcome::Rendered(frame) => prop_assert!(accepted.insert(frame)),
                Outcome::Nothing => {}
            }
        }
        // Tout est rejoué : seules les trames jamais rendues peuvent encore l'être.
        for (node, frames) in pair.nodes.iter_mut().zip(&pair.in_flight) {
            for frame in frames {
                if node.receive(frame) {
                    prop_assert!(accepted.insert(frame.clone()));
                }
            }
        }
    }
}
