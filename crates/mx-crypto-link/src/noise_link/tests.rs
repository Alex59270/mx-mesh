//! Ce qui demande la main sur les compteurs d'une session de lien.

extern crate std;

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use mx_crypto::Ed25519Signer;
use mx_ports::{SessionTransport, Signer};

use super::*;
use crate::cipher::witness::held;
use crate::credit::ENTRY_SIZE;
use crate::noise::{EntropyError, LinkKey};

#[derive(Default)]
struct Pipe {
    sent: Vec<Vec<u8>>,
    incoming: VecDeque<(NodeId, Vec<u8>)>,
}

impl Transport for Pipe {
    fn send(&mut self, _to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.sent.push(frame.bytes);
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let (from, bytes) = self.incoming.pop_front()?;
        Some((from, Frame { bytes }))
    }
}

struct Draws(u8);

impl Entropy for Draws {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        dest.fill(self.0);
        self.0 = self.0.wrapping_add(1);
        Ok(())
    }
}

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

fn id(seed: u8) -> NodeId {
    NodeId(signer(seed).public_key().0)
}

fn link(seed: u8, neighbor: u8) -> NoiseLink<Pipe, Draws> {
    let identity = NoiseIdentity::new(LinkKey::new([seed; 32]), &signer(seed)).unwrap();
    NoiseLink::open(
        Pipe::default(),
        identity,
        id(neighbor),
        HandshakeTiming::default(),
        Draws(seed * 40),
        LinkBudget(1_232),
    )
    .unwrap()
}

/// Deux liens sur une même session, sans rien en vol ni événement gardé.
fn opened() -> [NoiseLink<Pipe, Draws>; 2] {
    let mut links = [link(1, 2), link(2, 1)];
    for now in 0..20 {
        for (from, seed) in [(0, 1), (1, 2)] {
            while links[from].poll_event().is_some() || links[from].poll_recv().is_some() {}
            links[from].poll(Millis(now * 100)).unwrap();
            for bytes in core::mem::take(&mut links[from].inner.sent) {
                links[1 - from].inner.incoming.push_back((id(seed), bytes));
            }
        }
    }
    assert!(links[0].session().is_some() && links[0].session() == links[1].session());
    links
}

#[test]
fn the_last_counter_is_used_then_the_link_is_closed() {
    let [mut a, mut b] = opened();
    a.handshake.keys().unwrap().set_next_counter(u64::MAX - 1);
    let to = Destination::Peer(id(2));
    let frame = || Frame {
        bytes: b"mx".to_vec(),
    };
    assert_eq!(a.send(&to, frame()), Ok(()));
    for _ in 0..3 {
        assert_eq!(a.send(&to, frame()), Err(TransportError::Closed));
    }
    // Trame vide et autre destination comprises.
    let empty = Frame { bytes: Vec::new() };
    assert_eq!(a.send(&to, empty), Err(TransportError::Closed));
    assert_eq!(
        a.send(&Destination::Broadcast, frame()),
        Err(TransportError::Closed)
    );
    assert_eq!(a.inner.sent.len(), 1);
    assert_eq!(a.inner.sent[0][1..9], (u64::MAX - 1).to_be_bytes());
    // Ce que le lien interne n'a pas vu est rendu tout de suite.
    assert_eq!(a.credit.release(0), 4 * 2);

    // Plus rien n'est lu ni émis.
    b.send(&Destination::Peer(id(1)), frame()).unwrap();
    let sealed = b.inner.sent.pop().unwrap();
    a.inner.incoming.push_back((id(2), sealed));
    a.inner.sent.clear();
    assert_eq!(a.poll_recv(), None);
    assert!(!a.more_to_read());
    a.poll(Millis(1_000_000)).unwrap();
    assert!(a.inner.sent.is_empty());
    assert_eq!(a.inner.incoming.len(), 1);
}

#[test]
fn is_up_is_false_once_the_counters_are_exhausted() {
    let [mut a, _] = opened();
    a.handshake.keys().unwrap().set_next_counter(u64::MAX);
    let frame = Frame {
        bytes: b"mx".to_vec(),
    };
    let to = Destination::Peer(id(2));
    assert_eq!(a.send(&to, frame), Err(TransportError::Closed));
    let link: &dyn SessionTransport<Error = HandshakeError> = &a;
    assert!(!link.is_up(&id(2)));
}

#[test]
fn is_up_follows_the_head_of_a_closure_then_an_opening() {
    let [mut a, _] = opened();
    let session = a.session().unwrap();
    // File bâtie à la main : après un événement, le lien n'ajoute lui-même qu'une fermeture.
    a.events.push_back(LinkEvent::Closed(session));
    a.events.push_back(LinkEvent::Opened(session));
    let link: &mut dyn SessionTransport<Error = HandshakeError> = &mut a;
    assert!(link.is_up(&id(2)));
    assert!(link.poll_event().is_some());
    assert!(!link.is_up(&id(2)));
    assert!(link.poll_event().is_some());
    assert!(link.is_up(&id(2)));
}

/// Une demande due au doute attend sa réponse quand les compteurs s'épuisent : elle n'est plus
/// renvoyée.
#[test]
fn an_exhausted_link_resends_nothing() {
    let [mut a, _] = opened();
    a.poll(Millis(31_000)).unwrap();
    let mut unreadable = alloc::vec![0x5a; 40];
    unreadable[0] = 4;
    a.inner.incoming.push_back((id(2), unreadable));
    assert_eq!(a.poll_recv(), None);
    assert_eq!(a.inner.sent.len(), 1, "pas de demande");
    a.handshake.keys().unwrap().set_next_counter(u64::MAX);
    let frame = Frame {
        bytes: b"mx".to_vec(),
    };
    assert_eq!(
        a.send(&Destination::Peer(id(2)), frame),
        Err(TransportError::Closed)
    );
    a.poll(Millis(40_000)).unwrap();
    assert_eq!(a.inner.sent.len(), 1);
}

#[test]
fn an_exhausted_link_has_nothing_more_to_read() {
    let [mut a, _] = opened();
    // Plus de trames écartées qu'un appel n'en lit.
    for _ in 0..=MAX_DISCARDS_PER_POLL {
        a.inner.incoming.push_back((id(2), alloc::vec![0; 1]));
    }
    assert_eq!(a.poll_recv(), None);
    assert!(a.more_to_read());
    a.handshake.keys().unwrap().set_next_counter(u64::MAX);
    let frame = Frame {
        bytes: b"mx".to_vec(),
    };
    assert_eq!(
        a.send(&Destination::Peer(id(2)), frame),
        Err(TransportError::Closed)
    );
    assert!(!a.more_to_read());
}

/// La file du crédit sous une demande par tour pendant 60 s, sur un lien qui écoule 120 o par tour,
/// avec un appelant à crédit de 4 budgets qui émet des trames de `len` octets mx.
fn credit_queue_under_requests(len: usize) -> [usize; 4] {
    let [mut a, _] = opened();
    a.credit = Credit::default();
    let mut other = link(2, 1);
    other.poll(Millis(0)).unwrap();
    let request = other.inner.sent.remove(0);
    let to = Destination::Peer(id(2));
    let before = a.stats().answered_requests;
    let mut credit = 4 * a.budget().0;
    let (mut handed, mut drained) = (0, 0);
    // Fin de chaque trame mx dans ce qui a été remis.
    let mut ends = VecDeque::new();
    let mut most = [0; 4];
    for turn in 0..600 {
        a.inner.incoming.push_back((id(2), request.clone()));
        assert_eq!(a.poll_recv(), None);
        a.poll(Millis(10_000 + turn * 100)).unwrap();
        handed += a.inner.sent.drain(..).map(|sent| sent.len()).sum::<usize>();
        while credit >= len {
            let frame = Frame {
                bytes: alloc::vec![0; len],
            };
            a.send(&to, frame).unwrap();
            credit -= len;
            handed += a.inner.sent.pop().unwrap().len();
            ends.push_back(handed);
        }
        let step = (handed - drained).min(120);
        drained += step;
        credit += a.credit.release(step);
        while ends.front().is_some_and(|&end| end <= drained) {
            ends.pop_front();
        }
        let (entries, bytes) = a.credit.pending();
        assert_eq!(bytes, handed - drained);
        assert!(entries <= ends.len() + 1, "{entries} {}", ends.len());
        for (most, now) in most
            .iter_mut()
            .zip([entries, entries * ENTRY_SIZE, bytes, ends.len()])
        {
            *most = now.max(*most);
        }
    }
    assert_eq!(a.stats().answered_requests - before, 600);
    most
}

#[test]
fn the_credit_queue_grows_with_the_pending_frames_not_with_the_answers() {
    for len in [40, 200] {
        let [entries, memory, bytes, frames] = credit_queue_under_requests(len);
        std::eprintln!(
            "trames de {len} o : au plus {entries} entrées ({memory} o), {bytes} o attendus du lien, {frames} trames mx en attente"
        );
        assert!(entries <= frames + 1);
        // Les réponses s'accumulent dans le lien interne, pas dans la file.
        assert!(bytes > 40_000, "{bytes}");
    }
}

#[test]
fn debug_names_the_link_and_shows_no_key() {
    let shown = alloc::format!("{:?}", link(1, 2));
    assert!(shown.starts_with("NoiseLink"), "{shown}");
    assert!(
        shown.contains("neighbor") && shown.contains("stats"),
        "{shown}"
    );
    assert!(!shown.contains("Handshake"), "{shown}");
}

#[test]
fn closing_erases_the_keys_of_the_link() {
    let [mut a, _b] = opened();
    assert_eq!(held().len(), 4);
    a.close(&id(2));
    assert_eq!(held().len(), 2);
}

fn mx() -> Frame {
    Frame {
        bytes: b"mx".to_vec(),
    }
}

#[test]
fn what_was_handed_over_before_a_closing_is_not_rendered_after_it() {
    let [mut a, _] = opened();
    a.credit = Credit::default();
    a.send(&Destination::Peer(id(2)), mx()).unwrap();
    a.close(&id(2));
    assert_eq!(a.credit.release(1_000), 0);
}

#[test]
fn an_announced_credit_is_not_forgotten_by_a_closing() {
    let [mut a, _] = opened();
    a.credit = Credit::default();
    assert_eq!(a.poll_released(Millis(2_000)), None);
    a.send(&Destination::Peer(id(2)), mx()).unwrap();
    a.close(&id(2));
    assert_eq!(a.credit.release(1_000), 2);
}

#[test]
fn a_second_closing_keeps_what_was_refused_since_the_first() {
    let [mut a, _] = opened();
    a.credit = Credit::default();
    a.close(&id(2));
    assert_eq!(
        a.send(&Destination::Peer(id(2)), mx()),
        Err(TransportError::Unreachable)
    );
    a.close(&id(2));
    assert_eq!(a.credit.release(0), 2);
}

#[test]
fn a_reopening_restarts_a_link_with_exhausted_counters() {
    let [mut a, mut b] = opened();
    a.handshake.keys().unwrap().set_next_counter(u64::MAX);
    let to = Destination::Peer(id(2));
    assert_eq!(a.send(&to, mx()), Err(TransportError::Closed));
    a.close(&id(2));
    assert_eq!(a.send(&to, mx()), Err(TransportError::Unreachable));
    a.reopen(&id(2));
    a.inner.sent.clear();
    a.poll(Millis(5_000)).unwrap();
    for _ in 0..4 {
        for bytes in core::mem::take(&mut a.inner.sent) {
            b.inner.incoming.push_back((id(1), bytes));
        }
        while b.poll_event().is_some() || b.poll_recv().is_some() {}
        for bytes in core::mem::take(&mut b.inner.sent) {
            a.inner.incoming.push_back((id(2), bytes));
        }
        while a.poll_event().is_some() || a.poll_recv().is_some() {}
    }
    assert!(SessionTransport::is_up(&a, &id(2)));
    assert_eq!(a.send(&to, mx()), Ok(()));
}
