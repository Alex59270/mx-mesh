//! Le lien XChaCha20-Poly1305 à clé partagée vu par `Transport`.

mod common;

use std::collections::BTreeSet;

use common::{Pipe, A, B};
use mx_core::{Millis, NodeId};
use mx_crypto_link::{
    AeadPskLink, Entropy, EntropyError, Epoch, EpochError, EpochStore, KeyError, KeyId, LinkBudget,
    LinkPeers, LinkStats, OpenError, Psk, ReleasedBytes, XChaChaPskLink, XCHACHA_OVERHEAD,
};
use mx_ports::{Destination, Frame, Transport, TransportError};
use proptest::prelude::*;

/// Aléa d'essai : tous les octets du préfixe tirent de `opening`.
struct Opening(u16);

impl Entropy for Opening {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        for (slot, byte) in dest
            .iter_mut()
            .zip(self.0.to_be_bytes().into_iter().cycle())
        {
            *slot = byte;
        }
        Ok(())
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
    link: XChaChaPskLink<Pipe>,
    wire: Pipe,
    neighbor: NodeId,
}

impl Node {
    /// Ouvre sous le préfixe de `opening`, avec la première clé de `numbers`, puis ajoute les
    /// suivantes.
    fn open(local: NodeId, opening: u16, numbers: &[u8]) -> Self {
        let neighbor = if local == A { B } else { A };
        let wire = Pipe::default();
        let [first, others @ ..] = numbers else {
            panic!("au moins une clé");
        };
        let link = XChaChaPskLink::open(
            wire.clone(),
            LinkPeers { local, neighbor },
            id(*first),
            &psk(*first),
            LinkBudget(1_232),
            &mut Opening(opening),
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

    /// La clé utilisée et la clé annoncée par la prochaine trame émise.
    fn next_octet(&mut self) -> (u8, u8) {
        let octet = self.send()[0];
        (octet >> 4, octet & 0x0f)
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
}

/// Une trame de chacune des ouvertures `openings` du voisin, sous la clé 1.
fn one_frame_each(openings: std::ops::Range<u16>) -> Vec<Vec<u8>> {
    openings.map(|n| Node::open(A, n, &[1]).send()).collect()
}

#[test]
fn a_restarted_receiver_fed_four_old_openings_still_reads_the_current_one() {
    let old = one_frame_each(1..5);
    let mut current = Node::open(A, 100, &[1]);
    let mut b = Node::open(B, 200, &[1]);
    let first = current.send();
    assert!(b.receive(&first));
    for frame in &old {
        assert!(b.receive(frame));
    }
    assert!(b.receive(&current.send()));
    for frame in old.iter().chain([&first]) {
        assert!(!b.receive(frame));
    }
    assert_eq!(b.link.stats().replayed, 5);
}

#[test]
fn a_frame_seen_before_a_frame_of_an_older_prefix_stays_refused() {
    let old = Node::open(A, 1, &[1]).send();
    let current = Node::open(A, 2, &[1]).send();
    let mut b = Node::open(B, 3, &[1]);
    assert!(b.receive(&current));
    assert!(b.receive(&old));
    assert!(!b.receive(&current));
    assert_eq!(b.link.stats().replayed, 1);
}

#[test]
fn a_hundred_forged_frames_under_new_prefixes_create_and_evict_no_window() {
    let mut b = Node::open(B, 200, &[1]);
    let seen = Node::open(A, 100, &[1]).send();
    assert!(b.receive(&seen));
    for mut forged in one_frame_each(1_000..1_100) {
        let last = forged.len() - 1;
        forged[last] ^= 0x01;
        assert!(!b.receive(&forged));
    }
    assert!(!b.receive(&seen));
    assert_eq!(b.link.stats().unauthenticated, 100);
    assert_eq!(b.link.stats().replayed, 1);
}

fn open_with(
    inner_budget: usize,
    entropy: &mut impl Entropy,
) -> (Result<XChaChaPskLink<Pipe>, OpenError>, Pipe) {
    open_to(B, inner_budget, entropy)
}

/// Ouvre depuis A vers `neighbor`.
fn open_to(
    neighbor: NodeId,
    inner_budget: usize,
    entropy: &mut impl Entropy,
) -> (Result<XChaChaPskLink<Pipe>, OpenError>, Pipe) {
    let pipe = Pipe::default();
    let link = XChaChaPskLink::open(
        pipe.clone(),
        LinkPeers { local: A, neighbor },
        id(1),
        &psk(1),
        LinkBudget(inner_budget),
        entropy,
    );
    (link, pipe)
}

/// Retient la taille de chaque tirage, et échoue si on le lui demande.
#[derive(Default)]
struct Counted {
    draws: Vec<usize>,
    failing: bool,
}

impl Entropy for Counted {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        self.draws.push(dest.len());
        if self.failing {
            Err(EntropyError)
        } else {
            Ok(())
        }
    }
}

#[test]
fn a_link_to_the_node_itself_is_refused_without_drawing_entropy_or_sending() {
    let mut entropy = Counted::default();
    let (refused, wire) = open_to(A, 1_232, &mut entropy);
    assert_eq!(entropy.draws, Vec::<usize>::new());
    assert_eq!(refused.err(), Some(OpenError::SelfNeighbor));
    assert_eq!(wire.take_sent(), Vec::<Vec<u8>>::new());
}

#[test]
fn a_link_to_the_node_itself_is_refused_before_the_budget_is_judged() {
    let mut entropy = Counted::default();
    let (refused, _) = open_to(A, 240, &mut entropy);
    assert_eq!(entropy.draws, Vec::<usize>::new());
    assert_eq!(refused.err(), Some(OpenError::SelfNeighbor));
}

#[test]
fn the_frame_adds_41_bytes_with_the_prefix_and_an_8_byte_counter_in_clear() {
    let mut a = Node::open(A, 0x0102, &[5]);
    let mut b = Node::open(B, 0x0304, &[5]);
    for (counter, len) in [0, 1, 23, 24, 255, 256, 1_191].into_iter().enumerate() {
        let frame = Frame {
            bytes: vec![0x5a; len],
        };
        a.link.send(&Destination::Peer(B), frame).expect("émise");
        let sent = a.wire.take_sent().pop().expect("une trame sur le fil");
        assert_eq!(sent.len(), len + 41);
        assert_eq!(sent[0], 0x55);
        assert_eq!(sent[1..17], [1, 2].repeat(8));
        let counter = u64::try_from(counter).expect("petit compteur");
        assert_eq!(sent[17..25], counter.to_be_bytes());
        b.wire.deliver(A, &sent);
        let (from, read) = b.link.poll_recv().expect("lue");
        assert_eq!((from, read.bytes), (A, vec![0x5a; len]));
    }
    assert_eq!(b.link.stats(), LinkStats::default());
}

#[test]
fn an_inner_budget_of_240_is_refused_and_241_and_242_leave_200_and_201() {
    let mut entropy = Counted::default();
    let (refused, _) = open_with(240, &mut entropy);
    let Some(OpenError::Budget(refused)) = refused.err() else {
        panic!("budget refusé attendu");
    };
    assert_eq!(
        (refused.inner, refused.overhead),
        (LinkBudget(240), XCHACHA_OVERHEAD)
    );
    assert!(entropy.draws.is_empty());
    for (inner, left) in [(241, 200), (242, 201), (1_232, 1_191)] {
        let (link, _) = open_with(inner, &mut entropy);
        assert_eq!(link.expect("lien ouvert").budget(), LinkBudget(left));
    }
    assert_eq!(entropy.draws, [16; 3]);
}

#[test]
fn a_frame_over_the_budget_is_refused() {
    let (link, wire) = open_with(241, &mut Opening(1));
    let mut link = link.expect("lien ouvert");
    let frame = Frame {
        bytes: vec![0; 201],
    };
    assert_eq!(
        link.send(&Destination::Peer(B), frame),
        Err(TransportError::FrameTooLarge { len: 201, max: 200 })
    );
    assert!(wire.take_sent().is_empty());
}

#[test]
fn without_entropy_the_link_does_not_open() {
    let mut entropy = Counted {
        failing: true,
        ..Counted::default()
    };
    let (link, wire) = open_with(1_232, &mut entropy);
    assert_eq!(link.err(), Some(OpenError::Entropy(EntropyError)));
    assert!(wire.take_sent().is_empty());
}

#[test]
fn the_drained_bytes_come_back_without_the_41_bytes_of_each_frame() {
    let mut a = Node::open(A, 1, &[1]);
    for _ in 0..2 {
        a.send();
    }
    a.wire.0.borrow_mut().drained = 2 * (6 + 41);
    assert_eq!(a.link.release(Millis(0)), ReleasedBytes(12));
}

#[test]
fn three_keys_are_added_and_removed_without_reopening_and_a_fourth_is_refused() {
    let mut a = Node::open(A, 1, &[1]);
    let mut b = Node::open(B, 2, &[1]);
    a.add(9);
    a.add(2);
    assert_eq!(a.link.add_key(id(4), &psk(4)), Err(KeyError::Full(id(4))));
    assert_eq!(a.keys(), [1, 9, 2]);
    b.add(9);
    b.add(2);
    a.remove(1);
    b.remove(1);
    assert!(b.receive(&a.send()));
    assert!(a.receive(&b.send()));
    assert_eq!(a.keys(), [9, 2]);
}

#[test]
fn the_latest_key_is_the_last_added_and_the_last_active_one_cannot_be_removed() {
    let mut a = Node::open(A, 1, &[9]);
    a.add(2);
    assert_eq!(a.next_octet(), (2, 2));
    a.remove(2);
    assert_eq!(a.link.remove_key(id(9)), Err(KeyError::LastKey(id(9))));
    assert_eq!(a.next_octet(), (9, 9));
}

#[test]
fn a_node_sends_with_the_announced_key_and_announces_its_own_latest() {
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
fn a_removed_key_is_refused_and_counted_at_once() {
    let mut a = Node::open(A, 1, &[1]);
    let mut b = Node::open(B, 2, &[1, 2]);
    let in_flight = a.send();
    b.remove(1);
    assert!(!b.receive(&in_flight));
    assert_eq!(b.link.stats().unknown_key, 1);
}

#[test]
fn a_forged_or_replayed_announcement_has_no_effect_and_a_true_one_can_go_down() {
    let mut a = Node::open(A, 1, &[1]);
    let mut b = Node::open(B, 2, &[1, 2, 3]);
    let first = a.send();
    assert!(b.receive(&first));
    a.add(2);
    let second = a.send();
    // Octet de clé, préfixe, compteur, corps et sceau.
    for at in [0, 1, 17, 25, second.len() - 1] {
        let mut altered = second.clone();
        altered[at] ^= 0x01;
        assert!(!b.receive(&altered), "octet {at}");
        assert_eq!(b.next_octet(), (1, 3), "octet {at}");
    }
    assert!(b.receive(&second));
    assert_eq!(b.next_octet(), (2, 3));
    assert!(!b.receive(&first));
    assert_eq!(b.next_octet(), (2, 3));
    a.remove(2);
    assert!(b.receive(&a.send()));
    assert_eq!(b.next_octet(), (1, 3));
}

#[test]
fn a_late_frame_of_the_same_prefix_leaves_the_announcement_and_another_prefix_is_not_late() {
    let mut a = Node::open(A, 7, &[1]);
    let mut b = Node::open(B, 1, &[1, 2, 3]);
    let late = a.send();
    a.add(2);
    a.send();
    assert!(b.receive(&a.send()));
    assert_eq!(b.next_octet(), (2, 3));
    // Première trame reçue sous la clé 1 : elle avance son préfixe sous cette clé, en retard.
    assert!(b.receive(&late));
    assert_eq!(b.next_octet(), (2, 3));
    // Compteur 0 lui aussi, sous un autre préfixe : les préfixes n'ont pas d'ordre.
    assert!(b.receive(&Node::open(A, 8, &[1]).send()));
    assert_eq!(b.next_octet(), (1, 3));
}

#[test]
fn a_frame_that_does_not_advance_its_prefix_leaves_the_announcement() {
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
fn a_restarted_neighbor_is_read_at_once() {
    let mut b = Node::open(B, 200, &[1]);
    let mut before = Node::open(A, 1, &[1]);
    for _ in 0..300 {
        assert!(b.receive(&before.send()));
    }
    let mut restarted = Node::open(A, 2, &[1]);
    for _ in 0..3 {
        assert!(b.receive(&restarted.send()));
    }
    assert_eq!(b.link.stats(), LinkStats::default());
}

#[test]
fn two_interleaved_prefixes_and_two_keys_are_read_at_equal_counters() {
    let mut b = Node::open(B, 200, &[1, 2]);
    let mut nodes = [
        Node::open(A, 1, &[1]),
        Node::open(A, 2, &[1]),
        Node::open(A, 1, &[2]),
    ];
    let mut frames = Vec::new();
    for _ in 0..3 {
        for node in &mut nodes {
            frames.push(node.send());
        }
    }
    assert_eq!(read(&mut b, &frames), 9);
    assert_eq!(read(&mut b, &frames), 0);
    assert_eq!(b.link.stats().replayed, 9);
}

struct At(u32);

impl EpochStore for At {
    fn next_epoch(&mut self) -> Result<Epoch, EpochError> {
        Ok(Epoch(self.0))
    }
}

#[test]
fn neither_mode_reads_the_other_under_the_same_psk() {
    let wire = Pipe::default();
    let mut aes = AeadPskLink::open(
        wire.clone(),
        LinkPeers {
            local: A,
            neighbor: B,
        },
        id(1),
        &psk(1),
        LinkBudget(1_232),
        &mut At(1),
    )
    .expect("lien ouvert");
    let mut b = Node::open(B, 2, &[1]);
    let mut x = Node::open(A, 3, &[1]);
    let long = Frame { bytes: vec![0; 64] };
    aes.send(&Destination::Peer(B), long).expect("émise");
    let from_aes = wire.take_sent().pop().expect("une trame sur le fil");
    let from_xchacha = x.send();
    assert!(!b.receive(&from_aes));
    assert_eq!(b.link.stats().unauthenticated, 1);
    // Le lien AES-GCM est celui de A : il lit les trames venant de B.
    let mut back = Node::open(B, 4, &[1]);
    wire.deliver(B, &back.send());
    assert!(aes.poll_recv().is_none());
    assert_eq!(aes.stats().unauthenticated, 1);
    // Sans effet : la trame XChaCha20 du même émetteur est toujours lue.
    assert!(b.receive(&from_xchacha));
}

#[test]
fn a_frame_under_41_bytes_is_malformed() {
    let mut b = Node::open(B, 2, &[1]);
    assert!(!b.receive(&[0x11; 40]));
    assert!(!b.receive(&[0x11; 41]));
    let stats = b.link.stats();
    assert_eq!((stats.malformed, stats.unauthenticated), (1, 1));
}

#[test]
fn debug_lists_the_key_numbers() {
    let a = Node::open(A, 1, &[5, 9]);
    let shown = format!("{:?}", a.link);
    assert!(shown.contains("keys: [KeyId(5), KeyId(9)]"), "{shown}");
}

/// Combien de `frames` sont lues.
fn read(node: &mut Node, frames: &[Vec<u8>]) -> usize {
    frames.iter().filter(|frame| node.receive(frame)).count()
}

// Constats sur la mémoire anti-rejeu bornée : au-delà de 68 ouvertures sous une même clé, ce que
// le lien fait n'est pas un comportement voulu.

#[test]
fn replayed_frames_of_68_openings_are_all_refused() {
    let frames = one_frame_each(0..68);
    let mut b = Node::open(B, 200, &[1]);
    assert_eq!(read(&mut b, &frames), 68);
    for _ in 0..3 {
        assert_eq!(read(&mut b, &frames), 0);
    }
}

#[test]
fn observed_past_68_openings_replayed_frames_are_read_again_and_again() {
    let frames = one_frame_each(0..69);
    let mut b = Node::open(B, 200, &[1]);
    assert_eq!(read(&mut b, &frames), 69);
    for _ in 0..3 {
        assert_eq!(read(&mut b, &frames), 69);
    }
    // La parade : la clé neuve, puis le retrait de l'ancienne.
    b.add(2);
    b.remove(1);
    assert_eq!(read(&mut b, &frames), 0);
}

#[test]
fn observed_after_68_old_openings_the_current_one_is_forgotten_and_its_new_frames_still_read() {
    for (injected, read_again) in [(67, 0), (68, 2)] {
        let mut current = Node::open(A, 100, &[1]);
        let mut b = Node::open(B, 200, &[1]);
        let seen = [current.send(), current.send()];
        assert_eq!(read(&mut b, &seen), 2);
        let old = one_frame_each(1_000..1_000 + injected);
        assert_eq!(read(&mut b, &old), usize::from(injected));
        assert!(b.receive(&current.send()), "{injected}");
        assert_eq!(read(&mut b, &seen), read_again, "{injected}");
    }
}

/// Dernier numéro du jeu : au-delà, plus aucune PSK n'est distribuée.
const LAST_NUMBER: u8 = 15;
/// Réouvertures au plus par nœud, sous les 68 ouvertures que la mémoire garde.
const REOPENINGS: u16 = 60;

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
    /// Le nœud redémarre : même jeu de clés, préfixe neuf, mémoire anti-rejeu vide.
    Reopen {
        side: usize,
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
        1 => side.clone().prop_map(|side| Step::Reopen { side }),
        3 => side.clone().prop_map(|side| Step::Send { side }),
        3 => (side, any::<usize>()).prop_map(|(side, at)| Step::Deliver { side, at }),
    ]
}

/// Deux liens, les trames en route vers chacun, et ce que l'ouverture courante de chacun a rendu.
struct Pair {
    nodes: [Node; 2],
    highest: [u8; 2],
    reopened: [u16; 2],
    in_flight: [Vec<Vec<u8>>; 2],
    accepted: [BTreeSet<Vec<u8>>; 2],
    /// Préfixe et compteur de chaque trame émise.
    sent: BTreeSet<(usize, Vec<u8>)>,
}

impl Pair {
    fn new() -> Self {
        Self {
            nodes: [Node::open(A, 0, &[0]), Node::open(B, 1_000, &[0])],
            highest: [0; 2],
            reopened: [0; 2],
            in_flight: Default::default(),
            accepted: Default::default(),
            sent: BTreeSet::new(),
        }
    }

    /// Faux si une trame est rendue deux fois par la même ouverture, ou si un préfixe et un
    /// compteur servent deux fois.
    fn apply(&mut self, step: &Step) -> bool {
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
            Step::Reopen { side } => {
                if self.reopened[side] < REOPENINGS {
                    self.reopened[side] += 1;
                    let (local, first) = [(A, 0), (B, 1_000)][side];
                    let keys = self.nodes[side].keys();
                    self.nodes[side] = Node::open(local, first + self.reopened[side], &keys);
                    self.accepted[side].clear();
                }
            }
            Step::Send { side } => {
                let frame = self.nodes[side].send();
                self.in_flight[1 - side].push(frame.clone());
                return self.sent.insert((side, frame[1..25].to_vec()));
            }
            Step::Deliver { side, at } => {
                if !self.in_flight[side].is_empty() {
                    let frame = self.in_flight[side][at % self.in_flight[side].len()].clone();
                    if self.nodes[side].receive(&frame) {
                        return self.accepted[side].insert(frame);
                    }
                }
            }
        }
        true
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

    /// Après des ajouts, des retraits, des réouvertures, des pertes et du désordre, sans plus
    /// aucun changement ni perte, deux liens qui partagent une clé se lisent.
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

    /// Sous 68 ouvertures du voisin, sans jamais remettre une PSK retirée.
    #[test]
    fn no_opening_accepts_a_frame_twice_and_no_nonce_is_reused(
        steps in prop::collection::vec(step(), 0..120),
    ) {
        let mut pair = Pair::new();
        for step in &steps {
            prop_assert!(pair.apply(step), "{:?}", step);
        }
        // Tout est rejoué : seules les trames que l'ouverture courante n'a pas rendues peuvent
        // l'être.
        for side in 0..2 {
            for frame in &pair.in_flight[side] {
                if pair.nodes[side].receive(frame) {
                    prop_assert!(pair.accepted[side].insert(frame.clone()));
                }
            }
        }
    }
}

#[test]
fn poll_released_names_the_neighbor_in_mx_bytes() {
    let mut a = Node::open(A, 1, &[1]);
    a.send();
    assert_eq!(a.link.poll_released(Millis(0)), None);
    a.wire.0.borrow_mut().drained = 6 + 41;
    assert_eq!(a.link.poll_released(Millis(0)), Some((B, ReleasedBytes(6))));
    assert_eq!(a.link.poll_released(Millis(0)), None);
}
