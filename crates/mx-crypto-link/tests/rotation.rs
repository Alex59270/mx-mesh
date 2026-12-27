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
    assert!(b.receive(&unseen));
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

proptest! {
    /// Ajouts, retraits, pertes et désordre des deux côtés, sans jamais remettre une PSK retirée.
    #[test]
    fn no_frame_is_accepted_twice_and_no_nonce_is_reused(
        steps in prop::collection::vec(step(), 0..120),
    ) {
        let mut nodes = [Node::open(A, 1, &[0]), Node::open(B, 2, &[0])];
        let mut highest = [0u8; 2];
        let mut in_flight: [Vec<Vec<u8>>; 2] = Default::default();
        let mut sent = BTreeSet::new();
        let mut accepted = BTreeSet::new();
        for step in steps {
            match step {
                Step::Add { side, skip } => {
                    let number = highest[side] + 1 + skip;
                    if number <= LAST_NUMBER && nodes[side].keys().len() < 3 {
                        highest[side] = number;
                        nodes[side].add(number);
                    }
                }
                Step::Remove { side, at } => {
                    let keys = nodes[side].keys();
                    if keys.len() > 1 {
                        nodes[side].remove(keys[at % keys.len()]);
                    }
                }
                Step::Send { side } => {
                    let frame = nodes[side].send();
                    // Époque et compteur, propres à l'émetteur : jamais repris, quelle que soit
                    // la clé.
                    prop_assert!(sent.insert((side, frame[1..9].to_vec())));
                    in_flight[1 - side].push(frame);
                }
                Step::Deliver { side, at } => {
                    if !in_flight[side].is_empty() {
                        let frame = in_flight[side][at % in_flight[side].len()].clone();
                        if nodes[side].receive(&frame) {
                            prop_assert!(accepted.insert(frame));
                        }
                    }
                }
            }
        }
        // Tout est rejoué : seules les trames jamais rendues peuvent encore l'être.
        for (node, frames) in nodes.iter_mut().zip(&in_flight) {
            for frame in frames {
                if node.receive(frame) {
                    prop_assert!(accepted.insert(frame.clone()));
                }
            }
        }
    }
}
