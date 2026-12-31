//! Budget de trame et crédit réglés par voisin, octets annoncés par le transport.

use core::num::NonZeroUsize;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use matrix::mx_core::{Millis, NodeId, Priority};
use matrix::ports::{Destination, Frame, ReleasedBytes, Transport, TransportError};
use matrix::{BuildError, FrameBudget, Node, NodeBuilder};

use crate::common::{at, config_for, neighbor, registry, write, Host, Wire};

const ME: u8 = 1;
const NEAR: u8 = 2;
const FAR: u8 = 3;

#[derive(Debug, Default)]
struct RadioState {
    /// Voisin et taille de chaque trame remise à `send`.
    sent: Vec<(NodeId, usize)>,
    /// Trames remises à `send`, qu'un essai à deux nœuds achemine.
    wire: VecDeque<(NodeId, Frame)>,
    /// Annonces que `poll_released` rend, dans l'ordre.
    released: VecDeque<(NodeId, usize)>,
    refuses: bool,
    incoming: VecDeque<(NodeId, Frame)>,
    /// Première trame remise à `send`.
    opening: Option<Frame>,
    /// Annonce sans fin un octet de ce voisin.
    endless: Option<NodeId>,
    polls: usize,
}

/// Transport dont le test décide les annonces.
#[derive(Debug, Clone, Default)]
struct Radio(Rc<RefCell<RadioState>>);

impl Radio {
    fn sent_to(&self, seed: u8) -> Vec<usize> {
        let id = neighbor(seed);
        let state = self.0.borrow();
        state
            .sent
            .iter()
            .filter(|(to, _)| *to == id)
            .map(|(_, len)| *len)
            .collect()
    }

    fn bytes_to(&self, seed: u8) -> usize {
        self.sent_to(seed).iter().sum()
    }

    fn release(&self, seed: u8, bytes: usize) {
        let id = neighbor(seed);
        self.0.borrow_mut().released.push_back((id, bytes));
    }
}

impl Transport for Radio {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        let mut state = self.0.borrow_mut();
        let Destination::Peer(peer) = to else {
            return Err(TransportError::Unreachable);
        };
        state.sent.push((*peer, frame.bytes.len()));
        state.opening.get_or_insert_with(|| frame.clone());
        state.wire.push_back((*peer, frame.clone()));
        if state.refuses {
            return Err(TransportError::Unreachable);
        }
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.0.borrow_mut().incoming.pop_front()
    }

    fn poll_released(&mut self, _now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        let mut state = self.0.borrow_mut();
        state.polls += 1;
        // Arrêté bien après la borne de la façade : un essai ne boucle pas.
        if let Some(peer) = state.endless.filter(|_| state.polls <= 5_000) {
            return Some((peer, ReleasedBytes(1)));
        }
        state
            .released
            .pop_front()
            .map(|(peer, bytes)| (peer, ReleasedBytes(bytes)))
    }
}

type Bench = (Node<Host, Radio>, Host, Radio);

/// Nœud [`ME`] aux voisins [`NEAR`] et [`FAR`], réglé par `tune`, liens ouverts.
fn bench(
    frame_bytes: usize,
    tune: impl FnOnce(NodeBuilder<Host, Radio>) -> NodeBuilder<Host, Radio>,
) -> Bench {
    bench_in([NEAR, FAR], frame_bytes, tune)
}

/// Nœud [`ME`] qui déclare ses voisins dans l'ordre de `declared`, avant tout pas.
fn me(
    declared: [u8; 2],
    frame_bytes: usize,
    tune: impl FnOnce(NodeBuilder<Host, Radio>) -> NodeBuilder<Host, Radio>,
) -> Bench {
    let (host, radio) = (Host::default(), Radio::default());
    let extra = format!("[transport]\nframe_bytes = {frame_bytes}\n");
    let builder = NodeBuilder::new(config_for(ME, &extra))
        .adapter(host.clone())
        .transport(radio.clone())
        .registry(registry(&[ME, NEAR, FAR]))
        .neighbor(neighbor(declared[0]))
        .neighbor(neighbor(declared[1]));
    (tune(builder).build().expect("nœud"), host, radio)
}

/// [`bench`], les voisins déclarés dans l'ordre de `declared`.
fn bench_in(
    declared: [u8; 2],
    frame_bytes: usize,
    tune: impl FnOnce(NodeBuilder<Host, Radio>) -> NodeBuilder<Host, Radio>,
) -> Bench {
    let (mut node, host, radio) = me(declared, frame_bytes, tune);
    node.step(at(0)).expect("ouverture");
    // Le même registre des deux côtés : l'empreinte reçue en retour termine l'amorçage.
    let opening = radio.0.borrow().opening.clone().expect("empreinte");
    for seed in [NEAR, FAR] {
        let from = neighbor(seed);
        radio
            .0
            .borrow_mut()
            .incoming
            .push_back((from, opening.clone()));
    }
    node.step(at(1)).expect("amorçage");
    (node, host, radio)
}

/// Écrit `count` alertes d'entités neuves, de 100 o chacune, et fait un pas.
fn alerts(node: &mut Node<Host, Radio>, host: &Host, from: usize, count: usize, ms: u64) {
    for n in from..from + count {
        let name = format!("/t1/c42/obs/track/{n}");
        host.push(write(&name, Priority::Flash, &[7; 100]));
    }
    node.step(at(ms)).expect("pas");
}

fn frames(count: usize) -> NonZeroUsize {
    NonZeroUsize::new(count).expect("non nul")
}

#[test]
fn no_frame_exceeds_the_budget_of_its_link() {
    let (mut node, host, radio) = bench(1_200, |b| b.frame_budget(neighbor(FAR), FrameBudget(250)));
    // `Routine` : les écritures attendent le regroupement et partent en composites.
    for n in 0..100 {
        let name = format!("/t1/c42/obs/track/{n}");
        host.push(write(&name, Priority::Routine, &[7; 100]));
    }
    node.step(at(1_000)).expect("pas");
    node.step(at(2_000)).expect("pas");
    let (near, far) = (radio.sent_to(NEAR), radio.sent_to(FAR));
    assert!(far.iter().all(|len| *len <= 250), "{far:?}");
    assert!(near.iter().all(|len| *len <= 1_200), "{near:?}");
    assert!(near.iter().any(|len| *len > 250), "{near:?}");
    assert!(!far.is_empty());
}

#[test]
fn a_link_that_announces_nothing_is_never_blocked_by_default() {
    let (mut node, host, radio) = bench(200, |b| b);
    let mut before = 0;
    for n in 0..20 {
        alerts(&mut node, &host, n * 10, 10, 1_000 * (n as u64 + 1));
        assert!(radio.bytes_to(NEAR) > before, "pas {n}");
        before = radio.bytes_to(NEAR);
    }
}

#[test]
fn with_credit_a_link_waits_for_its_announcements_and_the_other_does_not() {
    let (mut node, host, radio) = bench(200, |b| b.link_credit(neighbor(FAR), frames(2)));
    alerts(&mut node, &host, 0, 40, 1_000);
    let (near, far) = (radio.bytes_to(NEAR), radio.bytes_to(FAR));
    // Deux trames de 200 o de crédit, plus au plus la trame d'ouverture.
    assert!(far <= 400, "{far}");
    assert!(near > 4_000, "{near}");

    node.step(at(2_000)).expect("pas");
    assert_eq!(radio.bytes_to(FAR), far);

    radio.release(FAR, far);
    node.step(at(3_000)).expect("pas");
    let after = radio.bytes_to(FAR);
    assert!(after > far && after - far <= 400, "{far} {after}");
    assert_eq!(radio.bytes_to(NEAR), near);
}

/// Annonce à chaque tour tout ce qui est parti vers [`FAR`] depuis le précédent.
fn drain(node: &mut Node<Host, Radio>, radio: &Radio, from_ms: u64, turns: u64) {
    let mut announced = 0;
    for turn in 0..turns {
        let bytes = radio.bytes_to(FAR);
        radio.release(FAR, bytes - announced);
        announced = bytes;
        node.step(at(from_ms + turn * 100)).expect("pas");
    }
}

#[test]
fn refused_frames_that_are_counted_do_not_block_the_link() {
    let (mut node, host, radio) = bench(200, |b| b.link_credit(neighbor(FAR), frames(2)));
    radio.0.borrow_mut().refuses = true;
    alerts(&mut node, &host, 0, 20, 1_000);
    drain(&mut node, &radio, 1_100, 60);
    radio.0.borrow_mut().refuses = false;
    let before = radio.bytes_to(FAR);
    alerts(&mut node, &host, 100, 1, 10_000);
    assert!(radio.bytes_to(FAR) > before);
}

#[test]
fn an_announcement_for_a_stranger_or_of_nothing_changes_nothing() {
    let (mut node, host, radio) = bench(1_200, |b| b.link_credit(neighbor(FAR), frames(4)));
    drain(&mut node, &radio, 100, 3);
    host.push(write("/t1/c42/obs/track/r", Priority::Routine, b"r"));
    node.step(at(1_000)).expect("pas");
    let before = radio.0.borrow().sent.len();
    radio.release(9, 10_000);
    radio.release(FAR, 0);
    // Sans crédit sur ce voisin : l'annonce ne vide pas sa file avant l'heure.
    radio.release(NEAR, 500);
    node.step(at(1_000)).expect("pas");
    assert_eq!(radio.0.borrow().sent.len(), before);
}

#[test]
fn an_announcement_of_a_link_without_credit_credits_no_other_link() {
    for declared in [[NEAR, FAR], [FAR, NEAR]] {
        let (mut node, host, radio) =
            bench_in(declared, 200, |b| b.link_credit(neighbor(FAR), frames(2)));
        alerts(&mut node, &host, 0, 40, 1_000);
        let held = radio.bytes_to(FAR);
        assert!(held <= 400, "{declared:?} {held}");
        radio.release(NEAR, held);
        node.step(at(2_000)).expect("pas");
        assert_eq!(radio.bytes_to(FAR), held, "{declared:?}");
    }
}

/// Octets partis vers [`NEAR`] à chaque pas, pendant qu'un vrai nœud lui réclame les versions
/// qui lui manquent : les réponses attendent leur tour dans la file de ce lien. Chaque pas lit
/// d'abord l'annonce `announced`.
fn answers_to_near(declared: [u8; 2], credited: u8, announced: Option<(u8, usize)>) -> Vec<usize> {
    let (mut node, host, radio) = me(declared, 300, |b| {
        b.link_credit(neighbor(credited), frames(1_000))
    });
    let wire = Wire::alone(NEAR);
    let mut peer = NodeBuilder::new(config_for(NEAR, "[transport]\nframe_bytes = 300\n"))
        .adapter(Host::default())
        .transport(wire.clone())
        .registry(registry(&[ME, NEAR, FAR]))
        .neighbor(neighbor(ME))
        .build()
        .expect("pair");
    let mut steps = Vec::new();
    for turn in 0..40 {
        let now = at(turn * 100);
        // La première version de chaque entité est perdue, la seconde arrive.
        if turn == 10 || turn == 11 {
            for n in 0..20 {
                let name = format!("/t1/c42/state/unit/{n}");
                host.push(write(&name, Priority::Immediate, &[0x82, 0x00, 0x41, 0x33]));
            }
        }
        peer.step(now).expect("pas du pair");
        radio
            .0
            .borrow_mut()
            .incoming
            .extend(wire.outbox.borrow_mut().drain(..));
        if let Some((from, bytes)) = announced {
            radio.release(from, bytes);
        }
        let before = radio.bytes_to(NEAR);
        node.step(now).expect("pas");
        steps.push(radio.bytes_to(NEAR) - before);
        let sent = core::mem::take(&mut radio.0.borrow_mut().wire);
        if turn != 10 {
            wire.inbox.borrow_mut().extend(
                sent.into_iter()
                    .filter(|(to, _)| *to == neighbor(NEAR))
                    .map(|(_, frame)| (neighbor(ME), frame)),
            );
        }
    }
    // Les réponses s'étalent sur plusieurs pas, sinon la comparaison ne verrait rien.
    let spread = steps[12..].iter().filter(|bytes| **bytes > 0).count();
    assert!(announced.is_some() || spread > 3, "{steps:?}");
    steps
}

#[test]
fn an_announcement_of_a_link_without_credit_does_not_hurry_its_own_queue() {
    assert_eq!(
        answers_to_near([NEAR, FAR], FAR, Some((NEAR, 500))),
        answers_to_near([NEAR, FAR], FAR, None)
    );
}

#[test]
fn an_announcement_of_nothing_does_not_hurry_the_queue_of_a_credited_link() {
    assert_eq!(
        answers_to_near([NEAR, FAR], NEAR, Some((NEAR, 0))),
        answers_to_near([NEAR, FAR], NEAR, None)
    );
}

#[test]
fn a_transport_that_announces_without_end_does_not_hold_the_step() {
    let (mut node, _, radio) = bench(200, |b| b);
    radio.0.borrow_mut().polls = 0;
    node.step(at(1_000)).expect("pas");
    assert_eq!(radio.0.borrow().polls, 1, "rien à annoncer : un appel");
    assert_ne!(node.next_deadline().map(|d| d.0), Some(0));

    radio.0.borrow_mut().endless = Some(neighbor(NEAR));
    radio.0.borrow_mut().polls = 0;
    node.step(at(2_000)).expect("pas");
    assert_eq!(radio.0.borrow().polls, 1_024);
    assert_eq!(node.next_deadline().map(|d| d.0), Some(0));
}

#[test]
fn settings_for_an_undeclared_neighbor_or_an_unusable_budget_are_refused() {
    let build = |tune: fn(NodeBuilder<Host, Radio>) -> NodeBuilder<Host, Radio>| {
        let builder = NodeBuilder::new(config_for(ME, ""))
            .adapter(Host::default())
            .transport(Radio::default())
            .registry(registry(&[ME]))
            .neighbor(neighbor(NEAR));
        tune(builder).build().map(drop)
    };
    let stranger = BuildError::UnknownNeighbor(neighbor(FAR));
    assert_eq!(
        build(|b| b.frame_budget(neighbor(FAR), FrameBudget(200))),
        Err(stranger.clone())
    );
    assert_eq!(
        build(|b| b.link_credit(neighbor(FAR), NonZeroUsize::MIN)),
        Err(stranger)
    );
    for bytes in [199, 65_536] {
        let refused = BuildError::FrameBudgetOutOfBounds {
            neighbor: neighbor(NEAR),
            budget: FrameBudget(bytes),
        };
        let got = match bytes {
            199 => build(|b| b.frame_budget(neighbor(NEAR), FrameBudget(199))),
            _ => build(|b| b.frame_budget(neighbor(NEAR), FrameBudget(65_536))),
        };
        assert_eq!(got, Err(refused));
    }
    for bytes in [200, 65_535] {
        let got = match bytes {
            200 => build(|b| b.frame_budget(neighbor(NEAR), FrameBudget(200))),
            _ => build(|b| b.frame_budget(neighbor(NEAR), FrameBudget(65_535))),
        };
        assert_eq!(got, Ok(()));
    }
}
