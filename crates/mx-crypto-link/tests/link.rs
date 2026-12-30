//! Le lien AEAD-PSK vu par `Transport`.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{Pipe, A, B};
use mx_core::{Millis, NodeId};
use mx_crypto_link::{
    AeadPskLink, BudgetTooSmall, Epoch, EpochError, EpochStore, KeyId, LinkBudget, LinkPeers,
    LinkStats, OpenError, Overhead, Psk, ReleasedBytes, AEAD_OVERHEAD, MAX_DISCARDS_PER_POLL,
};
use mx_ports::{Destination, Frame, Transport, TransportError};

const C: NodeId = NodeId([0xc3; 32]);

#[derive(Debug, Default)]
struct Disk {
    written: u32,
    failing: bool,
}

/// Compteur d'époques sur un « disque » qui survit au redémarrage du compteur.
#[derive(Debug, Clone, Default)]
struct Epochs(Rc<RefCell<Disk>>);

impl EpochStore for Epochs {
    fn next_epoch(&mut self) -> Result<Epoch, EpochError> {
        let mut disk = self.0.borrow_mut();
        let next = Epoch(disk.written).next().ok_or(EpochError::Exhausted)?;
        if disk.failing {
            return Err(EpochError::NotWritten);
        }
        disk.written = next.0;
        Ok(next)
    }
}

fn psk() -> Psk {
    let mut bytes = [0; 32];
    for (slot, value) in bytes.iter_mut().zip(0..) {
        *slot = value;
    }
    Psk::new(bytes)
}

fn key(number: u8) -> KeyId {
    KeyId::try_from(number).expect("numéro de clé")
}

type Link = AeadPskLink<Pipe>;

/// Lien de `local` vers `neighbor`, avec la clé et le numéro du test.
fn open(local: NodeId, neighbor: NodeId, epochs: &mut Epochs) -> (Link, Pipe) {
    let pipe = Pipe::default();
    let link = AeadPskLink::open(
        pipe.clone(),
        LinkPeers { local, neighbor },
        key(5),
        &psk(),
        LinkBudget(1_232),
        epochs,
    )
    .expect("lien ouvert");
    (link, pipe)
}

/// Émet `bytes` vers `to` et rend la trame chiffrée.
fn sealed(link: &mut Link, pipe: &Pipe, to: NodeId, bytes: &[u8]) -> Vec<u8> {
    let frame = Frame {
        bytes: bytes.to_vec(),
    };
    link.send(&Destination::Peer(to), frame).expect("émise");
    pipe.take_sent().pop().expect("une trame sur le fil")
}

/// Livre `bytes` comme venant de `from` et rend ce que le lien en tire.
fn received(link: &mut Link, pipe: &Pipe, from: NodeId, bytes: &[u8]) -> Option<Vec<u8>> {
    pipe.deliver(from, bytes);
    link.poll_recv().map(|(peer, frame)| {
        assert_eq!(peer, from);
        frame.bytes
    })
}

/// Fait écouler `bytes` au lien interne et rend ce que le lien chiffré en annonce.
fn release(link: &mut Link, pipe: &Pipe, bytes: usize) -> ReleasedBytes {
    pipe.0.borrow_mut().drained = bytes;
    link.release(Millis(0))
}

fn pair(epochs: &mut Epochs) -> ((Link, Pipe), (Link, Pipe)) {
    (open(A, B, epochs), open(B, A, epochs))
}

/// Les compteurs attendus après des refus d'un seul motif.
fn stats(set: impl FnOnce(&mut LinkStats)) -> LinkStats {
    let mut stats = LinkStats::default();
    set(&mut stats);
    stats
}

fn open_with(inner_budget: usize, epochs: &mut Epochs) -> (Result<Link, OpenError>, Pipe) {
    open_to(B, inner_budget, epochs)
}

/// Ouvre depuis A vers `neighbor`.
fn open_to(
    neighbor: NodeId,
    inner_budget: usize,
    epochs: &mut Epochs,
) -> (Result<Link, OpenError>, Pipe) {
    let pipe = Pipe::default();
    let link = AeadPskLink::open(
        pipe.clone(),
        LinkPeers { local: A, neighbor },
        key(5),
        &psk(),
        LinkBudget(inner_budget),
        epochs,
    );
    (link, pipe)
}

#[test]
fn a_link_to_the_node_itself_is_refused_and_sends_nothing() {
    let (refused, wire) = open_to(A, 1_232, &mut Epochs::default());
    assert_eq!(refused.err(), Some(OpenError::SelfNeighbor));
    assert_eq!(wire.take_sent(), Vec::<Vec<u8>>::new());
}

#[test]
fn a_link_to_the_node_itself_takes_no_epoch() {
    let epochs = &mut Epochs::default();
    let (refused, _) = open_to(A, 1_232, epochs);
    assert_eq!(epochs.0.borrow().written, 0);
    assert_eq!(refused.err(), Some(OpenError::SelfNeighbor));
}

#[test]
fn a_link_to_the_node_itself_is_refused_before_the_epoch_store_is_asked() {
    let epochs = &mut Epochs::default();
    epochs.0.borrow_mut().failing = true;
    let (refused, _) = open_to(A, 1_232, epochs);
    assert_eq!(refused.err(), Some(OpenError::SelfNeighbor));
}

#[test]
fn a_link_to_the_node_itself_is_refused_before_the_budget_is_judged() {
    let (refused, _) = open_to(A, 224, &mut Epochs::default());
    assert_eq!(refused.err(), Some(OpenError::SelfNeighbor));
}

#[test]
fn a_frame_crosses_the_link_both_ways_with_25_bytes_added() {
    let ((mut a, wire_a), (mut b, wire_b)) = pair(&mut Epochs::default());
    for len in [0, 1, 23, 24, 255, 256, 1_207] {
        let plain = vec![0x5a; len];
        let frame = sealed(&mut a, &wire_a, B, &plain);
        assert_eq!(frame.len(), len + 25);
        assert_eq!(received(&mut b, &wire_b, A, &frame), Some(plain));
    }
    let back = sealed(&mut b, &wire_b, A, b"retour");
    assert_eq!(
        received(&mut a, &wire_a, B, &back),
        Some(b"retour".to_vec())
    );
    assert_eq!(a.stats(), LinkStats::default());
    assert_eq!(b.stats(), LinkStats::default());
}

/// Octets calculés par `vecteurs/aead_psk.py`.
#[test]
fn whole_frames_match_the_reference_vectors() {
    const FIRST: [u8; 48] = [
        0x55, 0x01, 0x02, 0x03, 0x04, 0x00, 0x00, 0x00, 0x00, 0x7d, 0xd8, 0x90, 0x8d, 0xdb, 0x4c,
        0x4f, 0x90, 0x94, 0x27, 0x49, 0x39, 0xee, 0x06, 0x55, 0x4a, 0xc1, 0xba, 0x01, 0x9c, 0x79,
        0x9e, 0x89, 0x54, 0x66, 0x27, 0x1d, 0xb4, 0xdd, 0x7d, 0x9e, 0xc2, 0xee, 0x9f, 0x9d, 0x78,
        0x78, 0x72, 0x90,
    ];
    const SECOND: [u8; 48] = [
        0x55, 0x01, 0x02, 0x03, 0x04, 0x00, 0x00, 0x00, 0x01, 0x0d, 0x1e, 0x25, 0xd3, 0x38, 0x48,
        0xf9, 0x26, 0x0c, 0x46, 0x64, 0x7f, 0x4d, 0x91, 0x23, 0x65, 0x35, 0xb1, 0x66, 0xf4, 0x69,
        0x1a, 0xcb, 0x7a, 0x0d, 0xe5, 0x5b, 0xf5, 0xf9, 0xf1, 0x05, 0x87, 0x19, 0xe5, 0x9c, 0xc6,
        0x09, 0x00, 0xc1,
    ];
    let epochs = &mut Epochs::default();
    epochs.0.borrow_mut().written = 0x0102_0303;
    let (mut a, wire) = open(A, B, epochs);
    let plain = b"mx link reference frame";
    assert_eq!(sealed(&mut a, &wire, B, plain), FIRST);
    assert_eq!(sealed(&mut a, &wire, B, plain), SECOND);
}

#[test]
fn a_frame_for_one_node_is_refused_by_another_and_leaves_its_window_untouched() {
    let epochs = &mut Epochs::default();
    let (mut to_c, wire_to_c) = open(A, C, epochs);
    let (mut to_b, wire_to_b) = open(A, B, epochs);
    let (mut at_c, wire_at_c) = open(C, A, epochs);
    // Le lien vers B a l'époque la plus haute : la retenir écarterait les trames pour C.
    assert!(to_b.epoch() > to_c.epoch());
    let for_b = sealed(&mut to_b, &wire_to_b, B, b"pour B");
    assert_eq!(received(&mut at_c, &wire_at_c, A, &for_b), None);
    assert_eq!(at_c.stats(), stats(|s| s.unauthenticated = 1));
    let for_c = sealed(&mut to_c, &wire_to_c, C, b"pour C");
    assert_eq!(
        received(&mut at_c, &wire_at_c, A, &for_c),
        Some(b"pour C".to_vec())
    );
}

#[test]
fn two_senders_at_the_same_epoch_and_counter_produce_different_frames() {
    let mut frames = Vec::new();
    for sender in [A, B] {
        let (mut link, wire) = open(sender, C, &mut Epochs::default());
        assert_eq!(link.epoch(), Epoch(1));
        frames.push(sealed(&mut link, &wire, C, &[0; 32]));
    }
    let [first, second] = &frames[..] else {
        panic!("deux trames attendues");
    };
    assert_eq!(first[..9], second[..9]);
    assert_ne!(first[9..41], second[9..41]);
}

#[test]
fn two_links_open_at_once_and_a_restart_never_share_an_epoch() {
    let epochs = &mut Epochs::default();
    let (first, _) = open(A, B, epochs);
    let (second, _) = open(A, C, epochs);
    assert_eq!((first.epoch(), second.epoch()), (Epoch(1), Epoch(2)));
    // Redémarrage : un compteur neuf relit le même disque.
    let restarted = &mut Epochs(epochs.0.clone());
    let (again, _) = open(A, B, restarted);
    assert_eq!(again.epoch(), Epoch(3));
}

#[test]
fn a_link_is_refused_when_the_epoch_is_not_written() {
    let epochs = &mut Epochs::default();
    epochs.0.borrow_mut().failing = true;
    let (link, wire) = open_with(1_232, epochs);
    assert_eq!(
        link.map(|_| ()),
        Err(OpenError::Epoch(EpochError::NotWritten))
    );
    assert!(wire.take_sent().is_empty());
}

#[test]
fn the_last_epoch_opens_once_then_the_key_must_change() {
    let epochs = &mut Epochs::default();
    epochs.0.borrow_mut().written = u32::MAX - 1;
    let (mut link, wire) = open(A, B, epochs);
    assert_eq!(link.epoch(), Epoch(u32::MAX));
    assert_eq!(sealed(&mut link, &wire, B, b"x")[1..5], [0xff; 4]);
    let (refused, _) = open_with(1_232, epochs);
    assert_eq!(
        refused.map(|_| ()),
        Err(OpenError::Epoch(EpochError::Exhausted))
    );
}

#[test]
fn the_budget_loses_25_bytes_and_a_link_under_200_takes_no_epoch() {
    assert_eq!(AEAD_OVERHEAD, Overhead(25));
    let epochs = &mut Epochs::default();
    let (refused, _) = open_with(224, epochs);
    let Err(OpenError::Budget(error)) = refused else {
        panic!("224 o laissent 199 o");
    };
    let BudgetTooSmall {
        inner, overhead, ..
    } = error;
    assert_eq!((inner, overhead), (LinkBudget(224), Overhead(25)));
    assert_eq!(epochs.0.borrow().written, 0);
    for (inner, budget) in [(225, 200), (226, 201)] {
        let (link, _) = open_with(inner, epochs);
        assert_eq!(link.expect("lien ouvert").budget(), LinkBudget(budget));
    }
}

#[test]
fn the_inner_link_stays_readable() {
    let (a, wire) = open(A, B, &mut Epochs::default());
    wire.0.borrow_mut().drained = 3;
    assert_eq!(a.inner().0.borrow().drained, 3);
}

#[test]
fn a_frame_over_the_budget_is_not_sent() {
    let (link, wire) = open_with(226, &mut Epochs::default());
    let mut link = link.expect("lien ouvert");
    let to = Destination::Peer(B);
    let too_long = Frame {
        bytes: vec![0; 202],
    };
    assert_eq!(
        link.send(&to, too_long),
        Err(TransportError::FrameTooLarge { len: 202, max: 201 })
    );
    assert!(wire.take_sent().is_empty());
    assert_eq!(sealed(&mut link, &wire, B, &[0; 201]).len(), 226);
}

#[test]
fn only_the_neighbor_can_be_addressed() {
    let (mut a, wire) = open(A, B, &mut Epochs::default());
    for to in [
        Destination::Broadcast,
        Destination::Peer(C),
        Destination::Peer(A),
    ] {
        let frame = Frame { bytes: vec![1; 3] };
        assert_eq!(a.send(&to, frame), Err(TransportError::Unreachable));
    }
    assert!(wire.take_sent().is_empty());
    assert_eq!(release(&mut a, &wire, 0), ReleasedBytes(9));
}

#[test]
fn a_counter_is_not_reused_after_the_inner_link_fails() {
    let (mut a, wire) = open(A, B, &mut Epochs::default());
    wire.0.borrow_mut().failing = true;
    let frame = Frame { bytes: vec![1] };
    assert_eq!(
        a.send(&Destination::Peer(B), frame),
        Err(TransportError::Unreachable)
    );
    assert_eq!(wire.take_sent()[0][5..9], [0, 0, 0, 0]);
    wire.0.borrow_mut().failing = false;
    assert_eq!(sealed(&mut a, &wire, B, &[1])[5..9], [0, 0, 0, 1]);
}

#[test]
fn an_altered_field_drops_the_frame_without_advancing_anything() {
    let ((mut a, wire_a), (mut b, wire_b)) = pair(&mut Epochs::default());
    let genuine = sealed(&mut a, &wire_a, B, b"intacte");
    // Octet altéré, puis les compteurs attendus : clé inconnue, sceau faux. Les octets 1 et 5 sont
    // les poids forts de l'époque et du compteur : la position annoncée avance beaucoup.
    let cases = [
        (0, 1, 0),
        (1, 1, 1),
        (5, 1, 2),
        (9, 1, 3),
        (genuine.len() - 16, 1, 4),
        (genuine.len() - 1, 1, 5),
    ];
    for (at, unknown_key, unauthenticated) in cases {
        let mut altered = genuine.clone();
        altered[at] ^= 0x80;
        assert_eq!(received(&mut b, &wire_b, A, &altered), None, "octet {at}");
        let expected = stats(|s| {
            s.unknown_key = unknown_key;
            s.unauthenticated = unauthenticated;
        });
        assert_eq!(b.stats(), expected, "octet {at}");
    }
    assert_eq!(
        received(&mut b, &wire_b, A, &genuine),
        Some(b"intacte".to_vec())
    );
}

#[test]
fn a_truncated_frame_is_dropped_and_counted() {
    let ((mut a, wire_a), (mut b, wire_b)) = pair(&mut Epochs::default());
    let genuine = sealed(&mut a, &wire_a, B, b"entiere");
    for len in [0, 1, 24] {
        assert_eq!(received(&mut b, &wire_b, A, &genuine[..len]), None);
    }
    assert_eq!(b.stats(), stats(|s| s.malformed = 3));
    assert_eq!(received(&mut b, &wire_b, A, &genuine[..25]), None);
    assert_eq!(
        b.stats(),
        stats(|s| {
            s.malformed = 3;
            s.unauthenticated = 1;
        })
    );
}

#[test]
fn a_replayed_frame_is_dropped_and_counted() {
    let ((mut a, wire_a), (mut b, wire_b)) = pair(&mut Epochs::default());
    let frame = sealed(&mut a, &wire_a, B, b"une fois");
    assert!(received(&mut b, &wire_b, A, &frame).is_some());
    for count in [1, 2] {
        assert_eq!(received(&mut b, &wire_b, A, &frame), None);
        assert_eq!(b.stats(), stats(|s| s.replayed = count));
    }
}

#[test]
fn a_frame_of_an_earlier_epoch_is_dropped_and_counted() {
    let epochs = &mut Epochs::default();
    let (mut old, wire_old) = open(A, B, epochs);
    let (mut new, wire_new) = open(A, B, epochs);
    let (mut b, wire_b) = open(B, A, epochs);
    let late = sealed(&mut old, &wire_old, B, b"ancienne");
    let fresh = sealed(&mut new, &wire_new, B, b"neuve");
    assert!(received(&mut b, &wire_b, A, &fresh).is_some());
    assert_eq!(received(&mut b, &wire_b, A, &late), None);
    assert_eq!(b.stats(), stats(|s| s.old_epoch = 1));
}

#[test]
fn a_restarted_receiver_joins_mid_epoch_then_refuses_earlier_epochs() {
    let epochs = &mut Epochs::default();
    let (mut old, wire_old) = open(A, B, epochs);
    let (mut a, wire_a) = open(A, B, epochs);
    let late = sealed(&mut old, &wire_old, B, b"ancienne");
    {
        let (mut before, wire_before) = open(B, A, epochs);
        for _ in 0..3 {
            let frame = sealed(&mut a, &wire_a, B, b"avant");
            assert!(received(&mut before, &wire_before, A, &frame).is_some());
        }
    }
    let (mut b, wire_b) = open(B, A, epochs);
    for value in [b"reprise", b"ensuite"] {
        let frame = sealed(&mut a, &wire_a, B, value);
        assert_eq!(received(&mut b, &wire_b, A, &frame), Some(value.to_vec()));
    }
    assert_eq!(received(&mut b, &wire_b, A, &late), None);
    assert_eq!(b.stats(), stats(|s| s.old_epoch = 1));
}

#[test]
fn another_key_or_another_key_number_is_dropped_and_counted() {
    let epochs = &mut Epochs::default();
    let (mut b, wire_b) = open(B, A, epochs);
    for (number, key_bytes) in [(5, psk_other()), (6, psk())] {
        let pipe = Pipe::default();
        let mut a = AeadPskLink::open(
            pipe.clone(),
            LinkPeers {
                local: A,
                neighbor: B,
            },
            key(number),
            &key_bytes,
            LinkBudget(1_232),
            epochs,
        )
        .expect("lien ouvert");
        let frame = sealed(&mut a, &pipe, B, b"autre");
        assert_eq!(received(&mut b, &wire_b, A, &frame), None);
    }
    assert_eq!(
        b.stats(),
        stats(|s| {
            s.unauthenticated = 1;
            s.unknown_key = 1;
        })
    );
}

fn psk_other() -> Psk {
    Psk::new([9; 32])
}

#[test]
fn a_frame_announced_by_another_peer_is_dropped_and_counted() {
    let ((mut a, wire_a), (mut b, wire_b)) = pair(&mut Epochs::default());
    let frame = sealed(&mut a, &wire_a, B, b"de A");
    assert_eq!(received(&mut b, &wire_b, C, &frame), None);
    assert_eq!(b.stats(), stats(|s| s.foreign_peer = 1));
    assert!(received(&mut b, &wire_b, A, &frame).is_some());
}

#[test]
fn out_of_order_frames_are_admitted_up_to_a_gap_of_127() {
    let ((mut a, wire_a), (mut b, wire_b)) = pair(&mut Epochs::default());
    let frames: Vec<_> = (0..129)
        .map(|_| sealed(&mut a, &wire_a, B, b"rafale"))
        .collect();
    assert!(received(&mut b, &wire_b, A, &frames[128]).is_some());
    assert!(received(&mut b, &wire_b, A, &frames[1]).is_some());
    assert_eq!(received(&mut b, &wire_b, A, &frames[0]), None);
    assert_eq!(b.stats(), stats(|s| s.replayed = 1));
}

#[test]
fn one_poll_drops_a_bounded_number_of_frames() {
    for (junk, first_poll) in [
        (MAX_DISCARDS_PER_POLL - 1, true),
        (MAX_DISCARDS_PER_POLL, false),
    ] {
        let ((mut a, wire_a), (mut b, wire_b)) = pair(&mut Epochs::default());
        let frame = sealed(&mut a, &wire_a, B, b"apres le bruit");
        for _ in 0..junk {
            wire_b.deliver(A, &[]);
        }
        wire_b.deliver(A, &frame);
        assert_eq!(b.poll_recv().is_some(), first_poll);
        assert_eq!(b.poll_recv().is_some(), !first_poll);
    }
}

#[test]
fn the_released_bytes_are_those_of_the_mx_frames() {
    let (mut a, wire) = open(A, B, &mut Epochs::default());
    sealed(&mut a, &wire, B, &[0; 100]);
    assert_eq!(release(&mut a, &wire, 25), ReleasedBytes(0));
    assert_eq!(release(&mut a, &wire, 100), ReleasedBytes(100));
    wire.0.borrow_mut().failing = true;
    let frame = Frame { bytes: vec![0; 7] };
    assert!(a.send(&Destination::Peer(B), frame).is_err());
    assert_eq!(release(&mut a, &wire, 32), ReleasedBytes(7));
}

#[test]
fn debug_shows_neither_the_key_nor_a_subkey() {
    let (link, _) = open(A, B, &mut Epochs::default());
    let shown = format!("{link:?}");
    assert!(shown.starts_with("AeadPskLink"), "{shown}");
    for secret in ["sealing", "opening", "146, 191", "0, 1, 2, 3"] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

#[test]
fn poll_released_names_the_neighbor_in_mx_bytes() {
    let (mut a, wire) = open(B, A, &mut Epochs::default());
    sealed(&mut a, &wire, A, &[0; 100]);
    assert_eq!(a.poll_released(Millis(0)), None);
    wire.0.borrow_mut().drained = 125;
    assert_eq!(a.poll_released(Millis(0)), Some((A, ReleasedBytes(100))));
    // Refusée avant le lien interne, qui n'en annonce rien.
    let frame = Frame { bytes: vec![0; 7] };
    assert!(a.send(&Destination::Peer(C), frame).is_err());
    assert_eq!(a.poll_released(Millis(0)), Some((A, ReleasedBytes(7))));
    assert_eq!(a.poll_released(Millis(0)), None);
}
