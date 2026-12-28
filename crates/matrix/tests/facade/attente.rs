//! Borne de vérifications atteinte : les trames attendent dans une file par voisin.

use matrix::mx_core::{Priority, UnixMillis};
use matrix::ports::Frame;
use matrix::{HostTime, NodeBuilder, Notice};

use crate::common::*;
use crate::node::{builder, TestNode};

/// Graines enrôlées : le nœud sous test et ses voisins qui parlent.
const SEEDS: [u8; 3] = [1, 2, 3];

/// Voisin qui émet vers le nœud sous test, par une file de réception qui n'est qu'à lui.
pub(crate) struct Sender {
    pub(crate) node: TestNode,
    pub(crate) host: Host,
    inbox: Queue,
    /// File de réception du nœud sous test.
    queue: Queue,
}

impl Sender {
    /// Voisin de graine `seed`, dont les trames vont dans la file que `wire` reçoit.
    fn new(seed: u8, wire: &Wire) -> Self {
        let host = Host::default();
        let own = Wire {
            outbox: wire.inbox.clone(),
            ..Wire::alone(seed)
        };
        let node = builder(seed, &host, &own)
            .registry(registry(&SEEDS))
            .neighbor(neighbor(2))
            .build()
            .expect("émetteur");
        Self {
            node,
            host,
            inbox: own.inbox,
            queue: wire.inbox.clone(),
        }
    }

    /// Met dans la file du nœud sous test `frames` trames d'objets distincts.
    pub(crate) fn burst(&mut self, frames: usize, track: &str) {
        for n in 0..frames {
            self.host.push(write(
                &format!("/t1/c42/obs/{track}/{n}"),
                Priority::Flash,
                b"v",
            ));
        }
        let queued = self.queue.borrow().len();
        self.flush();
        assert_eq!(self.queue.borrow().len() - queued, frames, "trames en file");
    }

    /// Fait toutes les écritures en attente. 200 pas de 64 écritures dépassent la plus grande
    /// rafale des tests : au-delà, le nœud ne les retire plus.
    fn flush(&mut self) {
        for _ in 0..200 {
            if self.host.pending() == 0 {
                return;
            }
            self.node.step(at(START_MS)).expect("émission");
        }
        panic!("{} écritures jamais faites", self.host.pending());
    }
}

/// Fin de l'ouverture des liens, en millisecondes après le départ.
pub(crate) const START_MS: u64 = 5;

/// Nœud de graine 2 aux voisins `neighbors`, et ceux de `talkers` dont le lien est ouvert.
pub(crate) fn receiver(
    host: &Host,
    wire: &Wire,
    neighbors: &[u8],
    talkers: &[u8],
) -> (TestNode, Vec<Sender>) {
    let mut builder = builder(2, host, wire).registry(registry(&SEEDS));
    for seed in neighbors {
        builder = builder.neighbor(neighbor(*seed));
    }
    let mut node = builder.build().expect("récepteur");
    let mut senders: Vec<Sender> = talkers
        .iter()
        .map(|seed| Sender::new(*seed, wire))
        .collect();
    for now in 0..START_MS {
        node.step(at(now)).expect("récepteur");
        let sent: Vec<_> = wire.outbox.borrow_mut().drain(..).collect();
        for sender in &mut senders {
            sender.inbox.borrow_mut().extend(sent.iter().cloned());
            sender.node.step(at(now)).expect("émetteur");
        }
    }
    node.step(at(START_MS)).expect("récepteur");
    assert!(wire.inbox.borrow().is_empty());
    (node, senders)
}

/// Nœud de graine 2 dont les trames ont 200 o de budget, voisin du seul 1.
fn small_frames_receiver(host: &Host, wire: &Wire) -> TestNode {
    NodeBuilder::new(config_for(2, "[transport]\nframe_bytes = 200\n"))
        .adapter(host.clone())
        .transport(wire.clone())
        .registry(registry(&SEEDS))
        .neighbor(neighbor(1))
        .build()
        .expect("récepteur")
}

fn open_links(node: &mut TestNode, wire: &Wire, sender: &mut Sender) {
    for now in 0..START_MS {
        node.step(at(now)).expect("récepteur");
        let sent: Vec<_> = wire.outbox.borrow_mut().drain(..).collect();
        sender.inbox.borrow_mut().extend(sent);
        sender.node.step(at(now)).expect("émetteur");
    }
    node.step(at(START_MS)).expect("récepteur");
    assert!(wire.inbox.borrow().is_empty());
}

/// Appelle `step` à `now` tant que le nœud le réclame tout de suite, comme un hôte qui écoute
/// `next_deadline`. Aucune rafale des tests ne demande 200 pas au même instant.
pub(crate) fn step_until_idle(node: &mut TestNode, now: HostTime) {
    for _ in 0..200 {
        node.step(now).expect("pas");
        if node.next_deadline().is_none_or(|d| d.0 > now.unix.0) {
            return;
        }
    }
    panic!("le nœud réclame un pas sans fin à {now:?}");
}

/// Instant annoncé par le nœud, au plus tôt `now`, en millisecondes après le départ.
fn announced(node: &TestNode, now: u64) -> u64 {
    let deadline = node.next_deadline().expect("échéance");
    deadline.0.saturating_sub(at(0).unix.0).max(now)
}

/// Bien avant la première réconciliation périodique, qui masquerait une trame perdue.
const WINDOW_MS: u64 = 2_000;

/// Appelle `step` à l'arrivée puis à chaque instant annoncé jusqu'à ce que `done`, et rend le
/// temps écoulé. Jamais deux pas de suite sans lire une trame ni publier : celui qui fait
/// reprendre les voisins en attente peut ne rien faire d'autre.
fn follow(node: &mut TestNode, host: &Host, wire: &Wire, done: impl Fn() -> bool) -> u64 {
    let mut now = START_MS;
    // `next_deadline` ne signale pas une arrivée.
    node.step(at(now)).expect("pas");
    let mut idle = false;
    for _ in 0..5_000 {
        if done() {
            return now - START_MS;
        }
        now = announced(node, now);
        let lost = host.published().len();
        assert!(now < WINDOW_MS, "{lost} publiées, le reste perdu");
        let before = (wire.inbox.borrow().len(), host.published().len());
        node.step(at(now)).expect("pas");
        let after = (wire.inbox.borrow().len(), host.published().len());
        assert!(!(idle && before == after), "boucle à vide à {now} ms");
        idle = before == after;
    }
    panic!("inachevé à {now} ms : {} publiées", host.published().len());
}

/// `frames` trames du voisin 1, seul à parler parmi les voisins `neighbors` : temps pour les
/// publier toutes.
fn burst_among(neighbors: u8, frames: usize) -> u64 {
    let (host, wire) = (Host::default(), Wire::alone(2));
    // La graine 2 est celle du nœud sous test.
    let declared: Vec<u8> = (1..=neighbors + 1).filter(|seed| *seed != 2).collect();
    let (mut node, mut senders) = receiver(&host, &wire, &declared, &[1]);
    senders[0].burst(frames, "track");
    follow(&mut node, &host, &wire, || host.published().len() == frames)
}

/// Noms publiés sous `track`, dans l'ordre.
pub(crate) fn published_under(host: &Host, track: &str) -> Vec<usize> {
    let prefix = format!("/t1/c42/obs/{track}/");
    host.published()
        .iter()
        .filter_map(|(entity, _)| entity.strip_prefix(&prefix))
        .map(|n| n.parse().expect("numéro"))
        .collect()
}

// 256 d'avance puis 10 par milliseconde.
#[test]
fn a_burst_far_beyond_the_bucket_waits_in_the_queue_and_is_all_published_in_order() {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1], &[1]);
    senders[0].burst(1_000, "track");
    let end = follow(&mut node, &host, &wire, || host.published().len() == 1_000);
    assert!((74..150).contains(&end), "{end} ms");
    assert_eq!(
        published_under(&host, "track"),
        (0..1_000).collect::<Vec<_>>()
    );
}

/// Trames publiées d'une rafale instantanée de `frames` trames du voisin 1, quand chacun des
/// `neighbors` voisins a déjà fait vérifier une trame : sa part d'avance est alors `256 /
/// neighbors`.
fn published_of_a_burst(neighbors: u8, frames: usize) -> Vec<usize> {
    let (host, wire) = (Host::default(), Wire::alone(2));
    // La graine 2 est celle du nœud sous test.
    let declared: Vec<u8> = (1..=neighbors + 1).filter(|seed| *seed != 2).collect();
    let (mut node, mut senders) = receiver(&host, &wire, &declared, &[1]);
    senders[0].burst(declared.len(), "warmup");
    let greetings: Vec<_> = wire
        .inbox
        .borrow_mut()
        .drain(..)
        .zip(&declared)
        .map(|((_, frame), seed)| (neighbor(*seed), frame))
        .collect();
    wire.inbox.borrow_mut().extend(greetings);
    node.step(at(1_000)).expect("pas");
    node.step(at(2_000)).expect("pas");
    senders[0].burst(frames, "track");
    for now in 2_000..2_500 {
        for _ in 0..20 {
            node.step(at(now)).expect("pas");
        }
    }
    published_under(&host, "track")
}

/// Sont gardées : l'avance de la part, la trame que le moteur diffère et les 1 000 de la file. La
/// trame suivante fait perdre la plus ancienne de la file.
fn assert_largest_lossless_burst(neighbors: u8, share: usize) {
    let largest = share + 1 + 1_000;
    let published = published_of_a_burst(neighbors, largest);
    assert_eq!(published, (0..largest).collect::<Vec<_>>());
    let published = published_of_a_burst(neighbors, largest + 1);
    let kept: Vec<_> = (0..=largest).filter(|n| *n != share + 1).collect();
    assert_eq!(published, kept);
}

#[test]
fn the_largest_lossless_burst_with_one_neighbor() {
    assert_largest_lossless_burst(1, 256);
}

#[test]
fn the_largest_lossless_burst_with_ten_neighbors() {
    assert_largest_lossless_burst(10, 25);
}

#[test]
fn the_largest_lossless_burst_with_twenty_five_neighbors() {
    assert_largest_lossless_burst(25, 10);
}

/// Seul l'auteur de la rafale perd, et ce sont ses trames les plus anciennes qui attendaient.
#[test]
fn a_full_queue_costs_only_its_author() {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1, 3], &[1, 3]);
    senders[0].burst(5_000, "flood");
    senders[1].burst(300, "quiet");
    follow(&mut node, &host, &wire, || {
        published_under(&host, "quiet").len() == 300 && wire.inbox.borrow().is_empty()
    });
    for now in 1_000..1_600 {
        node.step(at(now)).expect("pas");
    }
    assert_eq!(
        published_under(&host, "quiet"),
        (0..300).collect::<Vec<_>>()
    );
    let flood = published_under(&host, "flood");
    assert!(flood.windows(2).all(|w| w[0] < w[1]), "ordre gardé");
    assert_eq!(flood.last(), Some(&4_999));
    println!("rafale de 5 000 : {} publiées", flood.len());
    assert!((1_000..2_000).contains(&flood.len()), "{}", flood.len());
}

#[test]
fn a_single_talker_among_ten_declared_neighbors_loses_nothing() {
    assert!(burst_among(10, 200) < 100);
    assert!(burst_among(10, 1_000) < 300);
}

/// Avec 25 voisins, un jeton par lien prend plus d'une milliseconde.
#[test]
fn a_single_talker_among_twenty_five_declared_neighbors_loses_nothing() {
    assert!(burst_among(25, 1_000) < 600);
}

/// Un hôte à pas fixe, qui n'écoute pas `next_deadline`.
#[test]
fn a_host_stepping_every_ten_milliseconds_loses_nothing() {
    for neighbors in [vec![1], vec![1, 3, 4, 5, 6, 7, 8, 9, 10, 11]] {
        let (host, wire) = (Host::default(), Wire::alone(2));
        let (mut node, mut senders) = receiver(&host, &wire, &neighbors, &[1]);
        senders[0].burst(1_000, "track");
        let mut now = START_MS;
        while host.published().len() < 1_000 {
            node.step(at(now)).expect("pas");
            now += 10;
            let got = host.published().len();
            assert!(now < WINDOW_MS, "{got} publiées, le reste perdu");
        }
    }
}

/// Un hôte qui appelle `step` à chaque arrivée, sans que le temps avance.
#[test]
fn calling_step_again_before_the_next_token_empties_the_transport_and_loses_nothing() {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1], &[1]);
    senders[0].burst(1_000, "track");
    for _ in 0..10 {
        node.step(at(START_MS)).expect("pas");
    }
    assert!(wire.inbox.borrow().is_empty());
    let published = host.published().len();
    assert!(published < 300, "{published}");
    assert_eq!(
        node.next_deadline(),
        Some(at(START_MS + 1).unix),
        "prochain jeton"
    );
    for _ in 0..200 {
        node.step(at(START_MS)).expect("pas");
    }
    assert_eq!(host.published().len(), published);
    assert_eq!(node.next_deadline(), Some(at(START_MS + 1).unix));

    follow(&mut node, &host, &wire, || host.published().len() == 1_000);
}

#[test]
fn a_waiting_neighbor_holds_back_neither_local_writes_nor_the_next_token() {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1], &[1]);
    senders[0].burst(600, "track");
    for _ in 0..10 {
        node.step(at(START_MS)).expect("pas");
    }
    let before = host.published().len();
    host.push(write("/t1/c42/obs/local/a", Priority::Flash, b"ici"));
    let notices: Vec<Notice> = node.step(at(START_MS)).expect("pas");
    assert_eq!(notices, []);
    assert_eq!(host.published().len(), before + 1);
    assert_eq!(node.next_deadline(), Some(at(START_MS + 1).unix));
}

/// L'instant annoncé suit l'horloge murale de l'hôte, le jeton le temps monotone.
#[test]
fn a_wall_clock_set_back_does_not_postpone_the_next_frame() {
    use matrix::mx_core::Millis;
    use matrix::HostTime;

    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1], &[1]);
    senders[0].burst(600, "track");
    for _ in 0..10 {
        node.step(at(START_MS)).expect("pas");
    }
    let back = UnixMillis(at(START_MS).unix.0 - 3_600_000);
    node.step(HostTime::new(back, Millis(START_MS)))
        .expect("pas");
    let deadline = node.next_deadline().expect("échéance");
    assert!(deadline.0 <= back.0 + 1, "{deadline:?}");
}

/// Temps avant la publication de la trame d'un voisin placée derrière `flood` trames d'un autre
/// dans la file du transport.
fn delay_behind(flood: usize) -> u64 {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1, 3], &[1, 3]);
    senders[0].burst(flood, "flood");
    senders[1].burst(1, "quiet");
    let quiet = || !published_under(&host, "quiet").is_empty();
    follow(&mut node, &host, &wire, quiet)
}

#[test]
fn a_flooding_neighbor_does_not_delay_the_frame_of_another() {
    for flood in [1_000, 5_000] {
        let delay = delay_behind(flood);
        assert!(delay <= 1, "{flood} : {delay} ms");
    }
}

/// Plus de voisins en attente que les 64 trames différées gardées par défaut : aucune n'est
/// évincée.
#[test]
fn seventy_neighbors_waiting_at_once_lose_nothing() {
    use std::collections::VecDeque;

    const LINKS: usize = 70;
    const EACH: usize = 10;
    let (host, wire) = (Host::default(), Wire::alone(2));
    // La graine 2 est celle du nœud sous test.
    let declared: Vec<u8> = (100..).take(LINKS - 1).chain([1]).collect();
    let (mut node, mut senders) = receiver(&host, &wire, &declared, &[1]);
    senders[0].burst(LINKS * EACH, "track");
    let relabelled: VecDeque<_> = wire
        .inbox
        .borrow_mut()
        .drain(..)
        .enumerate()
        .map(|(n, (_, frame))| (neighbor(declared[n % LINKS]), frame))
        .collect();
    *wire.inbox.borrow_mut() = relabelled;
    follow(&mut node, &host, &wire, || {
        host.published().len() == LINKS * EACH
    });
}

const ENVELOPE: u8 = 0x00;
const COMPOSITE: u8 = 0x02;

/// Éléments d'une trame, chacun précédé de son type et de sa longueur.
fn items(frame: &Frame) -> Vec<Vec<u8>> {
    let (tag, body) = frame.bytes.split_first().expect("trame");
    if *tag != COMPOSITE {
        let len = u16::try_from(body.len()).expect("longueur").to_be_bytes();
        return vec![[&[*tag, len[0], len[1]], body].concat()];
    }
    let mut rest = body;
    let mut found = Vec::new();
    while let [_, high, low, ..] = rest {
        let (item, after) = rest.split_at(3 + usize::from(u16::from_be_bytes([*high, *low])));
        found.push(item.to_vec());
        rest = after;
    }
    found
}

/// Refait la file de réception du nœud en trames composites de 8 éléments.
pub(crate) fn compose(wire: &Wire) {
    let singles: Vec<_> = wire.inbox.borrow_mut().drain(..).collect();
    let peer = singles.first().expect("trames").0;
    let all: Vec<_> = singles.iter().flat_map(|(_, frame)| items(frame)).collect();
    for group in all.chunks(8) {
        let bytes = [&[COMPOSITE][..], &group.concat()].concat();
        wire.inbox.borrow_mut().push_back((peer, Frame { bytes }));
    }
}

/// Opérations que porte la trame.
fn operations(frame: &Frame) -> usize {
    items(frame)
        .iter()
        .filter(|item| item[0] == ENVELOPE)
        .count()
}

/// Le voisin bavard envoie des composites, qui demandent plusieurs vérifications, et le voisin
/// discret a lui-même épuisé sa part.
#[test]
fn composites_of_a_flooding_neighbor_do_not_stop_another_that_is_waiting_too() {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1, 3], &[1, 3]);
    senders[0].burst(1_600, "flood");
    compose(&wire);
    senders[1].burst(400, "quiet");
    // 400 moins les 128 d'avance, à 5 par milliseconde : 55 ms.
    let quiet = follow(&mut node, &host, &wire, || {
        published_under(&host, "quiet").len() == 400
    });
    assert!(quiet < 100, "{quiet} ms");
    for now in START_MS + quiet + 1..1_000 {
        node.step(at(now)).expect("pas");
    }
    assert_eq!(published_under(&host, "flood").len(), 1_600);
}

/// Le plafond en octets est de 1 000 trames au budget de la configuration : des trames plus
/// grosses que ce budget sont gardées en moins grand nombre.
#[test]
fn a_queue_is_bounded_in_bytes_too() {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let mut node = small_frames_receiver(&host, &wire);
    let mut sender = Sender::new(1, &wire);
    open_links(&mut node, &wire, &mut sender);
    sender.burst(3_200, "track");
    compose(&wire);
    let (mut kept, mut operations_kept, mut bytes) = (0, 0, 0);
    for (_, frame) in wire.inbox.borrow().iter().rev() {
        bytes += frame.bytes.len();
        if bytes > 1_000 * 200 {
            break;
        }
        kept += 1;
        operations_kept += operations(frame);
    }
    assert!((50..600).contains(&kept), "{kept}");
    follow(&mut node, &host, &wire, || {
        host.published().len() >= operations_kept
    });
    for now in 1_000..1_100 {
        node.step(at(now)).expect("pas");
    }
    // Les plus anciennes vont au moteur tant que la part a des jetons, puis sont jetées.
    let published = published_under(&host, "track");
    let ahead = published.len() - operations_kept;
    assert!((256..300).contains(&ahead), "{ahead}");
    let kept: Vec<_> = (0..ahead).chain(3_200 - operations_kept..3_200).collect();
    assert_eq!(published, kept);
}

#[test]
fn a_frame_larger_than_the_byte_cap_is_dropped_alone() {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let mut node = small_frames_receiver(&host, &wire);
    let mut sender = Sender::new(1, &wire);
    open_links(&mut node, &wire, &mut sender);
    sender.burst(20, "track");
    let huge = Frame {
        bytes: vec![0; 1_000 * 200 + 1],
    };
    wire.inbox.borrow_mut().insert(10, (neighbor(1), huge));
    follow(&mut node, &host, &wire, || host.published().len() == 20);
}

/// Trames publiées quand une trame que le moteur refuserait arrive d'un voisin qui attend un jeton
/// avec 343 trames en file. `size` en donne les octets d'après ceux de ces 343.
fn published_after_a_frame_of(size: impl Fn(usize) -> usize) -> usize {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let mut node = small_frames_receiver(&host, &wire);
    let mut sender = Sender::new(1, &wire);
    open_links(&mut node, &wire, &mut sender);
    sender.burst(600, "track");
    // Les 256 d'avance et la trame différée quittent la file.
    let waiting = wire
        .inbox
        .borrow()
        .iter()
        .skip(257)
        .map(|(_, frame)| frame.bytes.len())
        .sum();
    for _ in 0..5 {
        node.step(at(START_MS)).expect("pas");
    }
    assert!(wire.inbox.borrow().is_empty());
    let frame = Frame {
        bytes: vec![0; size(waiting)],
    };
    wire.inbox.borrow_mut().push_back((neighbor(1), frame));
    node.step(at(START_MS)).expect("pas");
    for now in START_MS + 1..1_000 {
        node.step(at(now)).expect("pas");
    }
    host.published().len()
}

/// Elle tient dans la file, mais seulement seule : les 343 en attente sont jetées. Restent les 256
/// d'avance et la trame différée.
#[test]
fn a_frame_of_exactly_the_byte_cap_pushes_the_waiting_ones_out() {
    assert_eq!(published_after_a_frame_of(|_| 1_000 * 200), 257);
}

#[test]
fn a_frame_one_byte_over_the_cap_costs_none_of_the_waiting_ones() {
    assert_eq!(published_after_a_frame_of(|_| 1_000 * 200 + 1), 600);
}

#[test]
fn a_queue_filled_to_exactly_the_byte_cap_keeps_every_frame() {
    let fill = |waiting| 1_000 * 200 - waiting;
    assert_eq!(published_after_a_frame_of(fill), 600);
}

#[test]
fn a_queue_one_byte_over_the_cap_drops_its_oldest_frame() {
    let fill = |waiting| 1_000 * 200 - waiting + 1;
    assert_eq!(published_after_a_frame_of(fill), 599);
}

/// Des trames illisibles, que le moteur refuse sans rien vérifier : la borne par pas s'observe
/// sans que la part du voisin s'épuise. Le premier pas en lit 1 024 et en donne 152 ; au second, la
/// file déborde de 896 trames, dont les 128 plus anciennes vont au moteur et les autres sont
/// jetées : la 280e trame reçue est la dernière que ce débordement donne, la 281e la première jetée.
#[test]
fn a_full_queue_gives_the_engine_128_more_frames_then_drops() {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1], &[1]);
    senders[0].burst(2, "track");
    let real: Vec<_> = wire.inbox.borrow_mut().drain(..).collect();
    let unreadable = (neighbor(1), Frame { bytes: vec![1] });
    let mut flood = vec![unreadable; 2_048];
    flood[279] = real[0].clone();
    flood[280] = real[1].clone();
    wire.inbox.borrow_mut().extend(flood);
    for _ in 0..20 {
        node.step(at(START_MS)).expect("pas");
    }
    assert!(wire.inbox.borrow().is_empty());
    assert_eq!(published_under(&host, "track"), [0]);
}

/// La file d'attente des noms est pleine : le voisin n'attend pas pour autant, sinon l'indice de
/// nom qui la débloque n'arriverait jamais.
#[test]
fn a_queue_full_of_unknown_names_does_not_stop_the_reading_of_the_name_hint() {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1], &[1]);
    let sender = &mut senders[0];
    for n in 0..64 {
        // Plus de 90 o : la trame porte l'identifiant court du nom, pas le nom.
        let entity = format!("/t1/c42/obs/track/{n:02}");
        sender.host.push(write(&entity, Priority::Flash, &[7; 100]));
    }
    sender.node.step(at(START_MS)).expect("a");
    node.step(at(START_MS)).expect("b");
    assert!(host.published().is_empty(), "64 formes en attente d'un nom");

    // Les demandes en attente sont limitées par les jetons du lien : les 64 noms arrivent en une
    // quarantaine de millisecondes.
    for now in START_MS + 1..START_MS + 50 {
        let answers: Vec<_> = wire.outbox.borrow_mut().drain(..).collect();
        sender.inbox.borrow_mut().extend(answers);
        sender.node.step(at(now)).expect("a");
        node.step(at(now)).expect("b");
    }
    assert_eq!(host.published().len(), 64);
}

/// Entités dont le nom est assez long pour que la trame n'en porte que l'identifiant court.
fn long_names(sender: &mut Sender) {
    for n in 0..20 {
        let entity = format!("/t1/c42/obs/named/{n:02}");
        sender.host.push(write(&entity, Priority::Flash, &[7; 100]));
    }
    sender.flush();
}

/// Échange les demandes et les réponses de nom jusqu'à ce que les 20 entités soient publiées.
fn resolve(node: &mut TestNode, host: &Host, wire: &Wire, sender: &mut Sender, from: u64) {
    let named = || {
        host.published()
            .iter()
            .filter(|(entity, _)| entity.starts_with("/t1/c42/obs/named/"))
            .count()
    };
    for now in (from..from + 60_000).step_by(10) {
        let answers: Vec<_> = wire.outbox.borrow_mut().drain(..).collect();
        sender.inbox.borrow_mut().extend(answers);
        sender.node.step(at(now)).expect("a");
        node.step(at(now)).expect("b");
        if named() == 20 {
            return;
        }
    }
    panic!("{} noms résolus sur 20", named());
}

#[test]
fn a_name_hint_waits_behind_the_frames_of_a_neighbor_out_of_tokens() {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1], &[1]);
    long_names(&mut senders[0]);
    senders[0].burst(900, "track");
    resolve(&mut node, &host, &wire, &mut senders[0], START_MS);
}

/// Trames d'une seule entité : de quoi remplir une file sans chasser les noms que l'émetteur
/// sait encore donner.
fn updates(sender: &mut Sender, frames: usize) {
    for _ in 0..frames {
        sender
            .host
            .push(write("/t1/c42/obs/track/x", Priority::Flash, b"v"));
    }
    sender.flush();
}

/// La réponse au nom est jetée avec les plus anciennes trames d'une file pleine : la demande est
/// refaite.
#[test]
fn a_name_hint_lost_in_a_full_queue_is_asked_again() {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1], &[1]);
    long_names(&mut senders[0]);
    node.step(at(START_MS)).expect("b");
    let asked: Vec<_> = wire.outbox.borrow_mut().drain(..).collect();
    assert!(!asked.is_empty(), "noms demandés");
    senders[0].inbox.borrow_mut().extend(asked);
    // Les réponses, suivies d'une rafale qui remplit la file devant elles et les chasse.
    for _ in 0..5 {
        senders[0].node.step(at(START_MS)).expect("a");
    }
    let answers: Vec<_> = wire.inbox.borrow_mut().drain(..).collect();
    assert!(!answers.is_empty(), "noms donnés");
    updates(&mut senders[0], 600);
    node.step(at(START_MS)).expect("b");
    wire.inbox.borrow_mut().extend(answers.iter().cloned());
    updates(&mut senders[0], 1_400);
    node.step(at(START_MS)).expect("b");
    assert!(
        !host
            .published()
            .iter()
            .any(|(e, _)| e.starts_with("/t1/c42/obs/named/")),
        "réponses jetées"
    );
    resolve(&mut node, &host, &wire, &mut senders[0], START_MS);
}
