//! Deux nœuds sur un lien simulé à temps virtuel, avec pertes et redémarrages.
//!
//! Une trame de données, dont la confirmation vide du répondeur, est ici un message qui porte
//! l'identifiant de session et se perd comme les autres. Un nœud ne la prend en compte que pour la
//! session qu'il tient ou attend, comme le ferait son authentification.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use super::*;

const TICK: u64 = 100;
/// Au-delà, le lien est tenu pour bloqué.
const LIMIT: u64 = 3_600_000;
/// Durée pendant laquelle une session établie doit ensuite rester la même.
const SETTLING: u64 = 200_000;

/// Retard d'une transmission : `min`, plus un tirage d'au plus `jitter`.
#[derive(Debug, Clone, Copy)]
struct Link {
    tick: u64,
    min: u64,
    jitter: u64,
}

/// Remise au tour suivant.
const INSTANT: Link = Link {
    tick: TICK,
    min: 0,
    jitter: 0,
};
/// 20 à 40 ms.
const FAST: Link = Link {
    tick: 10,
    min: 20,
    jitter: 20,
};
/// Aller-retour d'environ 10 s.
const SLOW: Link = Link {
    tick: TICK,
    min: 4_500,
    jitter: 1_000,
};

/// Générateur à graine des pertes, des retards et des instants de départ.
#[derive(Debug, Clone, Copy)]
struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % (bound + 1)
    }
}

enum Wire {
    Message(Vec<u8>),
    Frame(SessionId),
}

/// Réponses à attestation refusée adressées à un nœud qui demande.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Forging {
    Never,
    /// Une à chaque nœud, à sa première demande.
    Once,
    /// Une à chaque demande émise, et une autre en même temps que chaque vraie réponse.
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    /// Le nœud d'indice donné demande ; l'autre n'est pas sollicité avant de l'avoir entendu.
    One(usize),
    Both,
}

struct Network {
    nodes: [Handshake<Draws>; 2],
    awake: [bool; 2],
    link: Link,
    delays: Rng,
    /// Nœud sollicité à partir de cet instant seulement, s'il n'a rien reçu avant.
    wakes_at: Option<(usize, u64)>,
    /// Instant d'arrivée, destinataire et contenu.
    in_flight: Vec<(u64, usize, Wire)>,
    now: u64,
    sent: usize,
    delivered: usize,
    sessions: BTreeSet<[u8; 32]>,
    closed: usize,
    /// Chaque nœud qui tient une session de lien envoie une trame à cet intervalle, comme le
    /// ferait le moteur. Ces trames ne comptent pas parmi les transmissions.
    traffic_every: Option<u64>,
    /// Instants des messages de poignée de main émis.
    emitted: Vec<u64>,
    /// Chaque nœud reçoit aussi, à intervalle régulier, une poignée de main dont l'attestation
    /// est refusée au troisième message.
    refused_exchanges: bool,
    refusals: usize,
    forging: Forging,
    /// Les réponses refusées arrivent avant les vrais messages du même instant, ou après.
    forged_first: bool,
    forged: Vec<(usize, Wire)>,
    /// Chaque nœud reçoit, à cet intervalle, une demande que son voisin n'attend pas : des
    /// octets quelconques et une demande d'une ancienne instance du voisin, en alternance.
    stray_every: Option<u64>,
    strays: usize,
    /// Dernière demande émise par chaque nœud.
    requests: [Option<Vec<u8>>; 2],
    forgeries: [usize; 2],
}

impl Network {
    fn new(start: Start) -> Self {
        let (a, b) = pair();
        let awake = match start {
            Start::One(node) => [node == 0, node == 1],
            Start::Both => [true, true],
        };
        Self {
            nodes: [a, b],
            awake,
            link: INSTANT,
            delays: Rng(0),
            wakes_at: None,
            in_flight: Vec::new(),
            now: 0,
            sent: 0,
            delivered: 0,
            sessions: BTreeSet::new(),
            closed: 0,
            traffic_every: None,
            emitted: Vec::new(),
            refused_exchanges: false,
            refusals: 0,
            forging: Forging::Never,
            forged_first: false,
            forged: Vec::new(),
            stray_every: None,
            strays: 0,
            requests: [None, None],
            forgeries: [0, 0],
        }
    }

    /// Met en vol les actions du nœud `from`, sauf les transmissions que `lost` désigne par
    /// leur rang.
    fn carry(&mut self, from: usize, actions: Vec<Action>, lost: &mut impl FnMut(usize) -> bool) {
        for action in actions {
            let wire = match action {
                Action::Send(message) => Wire::Message(message),
                Action::Confirm => Wire::Frame(self.nodes[from].session().unwrap()),
                Action::Established(id) => {
                    self.sessions.insert(id.0);
                    continue;
                }
                Action::Closed(_) => {
                    self.closed += 1;
                    continue;
                }
            };
            if let Wire::Message(message) = &wire {
                self.emitted.push(self.now);
                self.forge(from, message);
            }
            let rank = self.sent;
            self.sent += 1;
            if !lost(rank) {
                let at = self.now + self.link.min + self.delays.below(self.link.jitter);
                self.in_flight.push((at, 1 - from, wire));
            }
        }
    }

    /// Ce qu'un tiers sans la clé du voisin met en vol quand `from` émet `message`. Ces réponses
    /// ne comptent pas parmi les transmissions des nœuds.
    fn forge(&mut self, from: usize, message: &[u8]) {
        let victim = match message.first() {
            Some(&super::super::MESSAGE_1) => {
                self.requests[from] = Some(message.to_vec());
                from
            }
            Some(&super::super::MESSAGE_2) if self.forging == Forging::Always => 1 - from,
            _ => return,
        };
        let wanted = match self.forging {
            Forging::Never => false,
            Forging::Once => self.forgeries[victim] == 0,
            Forging::Always => true,
        };
        let Some(request) = self.requests[victim].as_ref().filter(|_| wanted) else {
            return;
        };
        let seeds = [SEED_A, SEED_B];
        let mut other = side(seeds[1 - victim], seeds[victim]);
        other.identity = faulty_identities(seeds[1 - victim]).remove(0).0;
        other.entropy.next = 0x90_u8.wrapping_add(u8::try_from(self.sent % 64).unwrap());
        let answer = sent(other.receive(Millis(self.now), request).unwrap());
        self.forgeries[victim] += 1;
        self.forged.push((victim, Wire::Message(answer)));
    }

    /// Les nœuds qui écartent la demande, la leur l'emportant ou la poignée en attente étant
    /// récente, ne reçoivent pas de troisième message cette fois.
    fn refused_exchange(&mut self, node: usize) {
        let seeds = [SEED_A, SEED_B];
        let mut other = side(seeds[1 - node], seeds[node]);
        other.identity = faulty_identities(seeds[1 - node]).remove(0).0;
        other.entropy.next = 0x90_u8.wrapping_add(u8::try_from(self.refusals % 64).unwrap());
        let now = Millis(self.now);
        let request = sent(other.poll(now).unwrap());
        let Ok(answer) = self.nodes[node].receive(now, &request) else {
            return;
        };
        let third = sent(other.receive(now, &sent(answer)).unwrap());
        assert!(matches!(
            self.nodes[node].receive(now, &third),
            Err(HandshakeError::Attestation(_))
        ));
        self.refusals += 1;
    }

    /// Une demande que le voisin de `node` n'attend pas.
    fn stray(&mut self) -> Vec<(usize, Wire)> {
        let Some(every) = self.stray_every else {
            return Vec::new();
        };
        if !self.now.is_multiple_of(every) {
            return Vec::new();
        }
        (0..2)
            .map(|node| {
                self.strays += 1;
                let fill = u8::try_from(self.strays % 251).unwrap();
                let request = if self.strays % 4 < 2 {
                    other_request(fill)
                } else {
                    let seeds = [SEED_A, SEED_B];
                    let mut old = side(seeds[1 - node], seeds[node]);
                    old.entropy.next = 0xc0 + u8::try_from(self.strays % 5).unwrap();
                    sent(old.poll(Millis(0)).unwrap())
                };
                (node, Wire::Message(request))
            })
            .collect()
    }

    fn tick(&mut self, lost: &mut impl FnMut(usize) -> bool) {
        if self.refused_exchanges && self.now % 5_000 == 0 {
            self.refused_exchange(0);
            self.refused_exchange(1);
        }
        let now = self.now;
        let (due, later): (Vec<_>, Vec<_>) = core::mem::take(&mut self.in_flight)
            .into_iter()
            .partition(|&(at, ..)| at <= now);
        self.in_flight = later;
        let mut arriving: Vec<_> = due.into_iter().map(|(_, to, wire)| (to, wire)).collect();
        arriving.extend(self.stray());
        let forged = core::mem::take(&mut self.forged);
        let at = if self.forged_first { 0 } else { arriving.len() };
        arriving.splice(at..at, forged);
        for (to, wire) in arriving {
            self.delivered += 1;
            self.awake[to] = true;
            let node = &mut self.nodes[to];
            match wire {
                Wire::Message(message) => {
                    // Un message qui ne convient plus est refusé : c'est le cas normal d'un
                    // doublon ou d'un retard.
                    let actions = node.receive(Millis(self.now), &message).unwrap_or_default();
                    self.carry(to, actions, lost);
                }
                Wire::Frame(id) => {
                    if node.unconfirmed() == Some(id) {
                        let actions = node.peer_confirmed().unwrap().into_iter().collect();
                        self.carry(to, actions, lost);
                    } else if node.session() == Some(id) {
                        node.session_proven();
                    }
                }
            }
        }
        if let Some((node, at)) = self.wakes_at {
            self.awake[node] |= self.now >= at;
        }
        for node in 0..2 {
            if self.awake[node] {
                let actions = self.nodes[node].poll(Millis(self.now)).unwrap();
                self.carry(node, actions, lost);
            }
        }
        if self
            .traffic_every
            .is_some_and(|every| self.now.is_multiple_of(every))
        {
            for node in 0..2 {
                let Some(id) = self.nodes[node].session() else {
                    continue;
                };
                if !lost(usize::MAX) {
                    let at = self.now + self.link.min + self.delays.below(self.link.jitter);
                    self.in_flight.push((at, 1 - node, Wire::Frame(id)));
                }
            }
        }
        self.now += self.link.tick;
    }

    fn agreed(&self) -> Option<SessionId> {
        let [a, b] = &self.nodes;
        let idle = a.unconfirmed().is_none() && b.unconfirmed().is_none();
        a.session().filter(|id| idle && b.session() == Some(*id))
    }

    /// La session commune, qui doit ensuite tenir sans autre changement.
    fn settle(&mut self, lost: &mut impl FnMut(usize) -> bool) -> SessionId {
        let deadline = self.now + LIMIT;
        while self.agreed().is_none() {
            assert!(self.now < deadline, "aucune session commune");
            self.tick(lost);
        }
        let agreed = self.agreed().unwrap();
        for _ in 0..SETTLING / self.link.tick {
            self.tick(lost);
            assert_eq!(self.nodes[0].session(), Some(agreed));
            assert_eq!(self.nodes[1].session(), Some(agreed));
        }
        agreed
    }

    /// L'instant de la session commune, si elle vient au plus tard à `deadline`.
    fn agreed_by(&mut self, deadline: u64, lost: &mut impl FnMut(usize) -> bool) -> Option<u64> {
        while self.agreed().is_none() {
            if self.now > deadline {
                return None;
            }
            self.tick(lost);
        }
        Some(self.now - self.link.tick)
    }

    fn restart(&mut self, node: usize, entropy: u8) {
        let (seed, neighbor) = [(SEED_A, SEED_B), (SEED_B, SEED_A)][node];
        self.nodes[node] = side(seed, neighbor);
        self.nodes[node].entropy.next = entropy;
        self.awake[node] = true;
    }
}

const STARTS: [Start; 3] = [Start::One(0), Start::One(1), Start::Both];

/// Celui qui n'a pas commencé émet aussi sa demande : il ne garde rien de sa réponse.
#[test]
fn without_loss_one_session_comes_in_a_fixed_number_of_transmissions() {
    for (start, sent) in STARTS.into_iter().zip([6, 6, 5]) {
        let mut network = Network::new(start);
        network.settle(&mut |_| false);
        assert_eq!(network.sessions.len(), 1, "{start:?}");
        assert_eq!(network.sent, sent, "{start:?}");
    }
}

/// La plus petite identité peut ouvrir la session de son voisin avant de revenir à la sienne :
/// deux au plus.
#[test]
fn any_one_lost_transmission_still_gives_a_common_session() {
    for start in STARTS {
        for lost_rank in 0..10 {
            let mut network = Network::new(start);
            network.settle(&mut |rank| rank == lost_rank);
            assert!(network.sessions.len() <= 2, "{start:?}, rang {lost_rank}");
        }
    }
}

#[test]
fn every_combination_of_losses_among_the_first_eight_gives_a_common_session() {
    for start in STARTS {
        for pattern in 0_u32..256 {
            let mut network = Network::new(start);
            network.settle(&mut |rank| rank < 8 && pattern & (1 << rank) != 0);
            assert!(
                network.sessions.len() <= 2,
                "{start:?}, pertes {pattern:08b}"
            );
        }
    }
}

/// Trois transmissions perdues sur dix, au choix d'un générateur à graine.
fn thirty_percent(seed: u64) -> impl FnMut(usize) -> bool {
    let mut state = seed;
    move |_| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % 10 < 3
    }
}

#[test]
fn third_messages_refused_at_regular_intervals_leave_a_common_session() {
    for start in STARTS {
        let mut network = Network::new(start);
        network.refused_exchanges = true;
        network.settle(&mut |_| false);
        assert!(network.refusals > 10, "{start:?} : {}", network.refusals);
    }
}

#[test]
fn a_neighbor_that_restarts_at_any_step_is_joined_again() {
    for start in STARTS {
        for node in 0..2 {
            for after in 0..=6 {
                let mut network = Network::new(start);
                let mut lost = |_| false;
                while network.delivered < after && network.now < 5_000 {
                    network.tick(&mut lost);
                }
                network.restart(node, 0x80);
                let agreed = network.settle(&mut lost);
                assert_eq!(network.nodes[node].session(), Some(agreed));
            }
        }
    }
}

#[test]
fn a_restart_while_the_third_message_is_unconfirmed_blocks_nothing() {
    for node in 0..2 {
        let mut network = Network::new(Start::One(0));
        // La confirmation, sixième transmission, est perdue.
        let mut lost = |rank| rank == 5;
        while network.sent < 6 && network.now < 5_000 {
            network.tick(&mut lost);
        }
        assert_eq!(network.sent, 6);
        assert!(network.nodes[0].unconfirmed().is_some());
        network.restart(node, 0x80);
        network.settle(&mut lost);
    }
}

/// Les quatre façons de glisser des réponses refusées parmi les vrais messages.
const FORGED: [(Forging, bool); 4] = [
    (Forging::Once, true),
    (Forging::Once, false),
    (Forging::Always, true),
    (Forging::Always, false),
];

/// Avec les mêmes pertes, des réponses refusées ne changent ni l'instant de la session commune ni
/// le nombre de transmissions des nœuds.
fn assert_forged_answers_change_nothing<L: FnMut(usize) -> bool>(
    start: Start,
    losses: impl Fn() -> L,
    context: &str,
) {
    let mut quiet = Network::new(start);
    let at = quiet.agreed_by(LIMIT, &mut losses()).unwrap();
    for (forging, first) in FORGED {
        let mut network = Network::new(start);
        network.forging = forging;
        network.forged_first = first;
        let context = alloc::format!("{context}, {start:?}, {forging:?}, avant : {first}");
        assert_eq!(network.agreed_by(at, &mut losses()), Some(at), "{context}");
        assert_eq!(network.sent, quiet.sent, "{context}");
        assert!(network.forgeries != [0, 0], "{context}");
    }
}

#[test]
fn refused_answers_do_not_delay_the_session() {
    for start in STARTS {
        let mut quiet = Network::new(start);
        assert!(quiet.agreed_by(500, &mut |_| false).is_some(), "{start:?}");
        assert_forged_answers_change_nothing(start, || |_| false, "sans perte");
    }
}

#[test]
fn refused_answers_to_both_nodes_leave_a_common_session() {
    let mut network = Network::new(Start::Both);
    network.forging = Forging::Always;
    assert!(network.agreed_by(1_000, &mut |_| false).is_some());
    assert!(network.forgeries.iter().all(|&count| count > 0));
}

#[test]
fn refused_answers_with_one_lost_transmission_change_nothing() {
    for start in STARTS {
        for lost_rank in 0..6 {
            assert_forged_answers_change_nothing(
                start,
                || move |rank| rank == lost_rank,
                &alloc::format!("rang {lost_rank}"),
            );
        }
    }
}

#[test]
fn refused_answers_at_thirty_percent_loss_change_nothing() {
    for seed in 0..8 {
        for start in STARTS {
            assert_forged_answers_change_nothing(
                start,
                || thirty_percent(seed),
                &alloc::format!("graine {seed}"),
            );
        }
    }
}

/// Perte de `percent` pour cent des transmissions, au choix d'un générateur à graine.
fn losing(seed: u64, percent: u64) -> impl FnMut(usize) -> bool {
    let mut draws = Rng(seed ^ 0x5151_5151);
    move |_| draws.below(99) < percent
}

/// Sous des demandes inconnues ou anciennes toutes les 2 s vers les deux nœuds.
fn assert_stray_requests_leave_a_common_session(link: Link) {
    for seed in 0..30 {
        let mut network = Network::new(Start::Both);
        network.link = link;
        network.delays = Rng(seed);
        network.stray_every = Some(2_000);
        let at = network.agreed_by(60_000, &mut |_| false);
        assert!(at.is_some(), "graine {seed}");
        assert!(network.strays > 0);
    }
}

#[test]
fn stray_requests_every_2_s_do_not_block_a_fast_link() {
    assert_stray_requests_leave_a_common_session(FAST);
}

#[test]
fn stray_requests_every_2_s_do_not_block_a_slow_link() {
    assert_stray_requests_leave_a_common_session(SLOW);
}

/// Comment finit une graine de la série.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// Une session commune, qui a tenu.
    Common,
    /// Chacun sa session.
    Split,
    Other,
}

/// Deux nœuds qui commencent à 3 s d'écart au plus, la moitié des transmissions perdues et un
/// voisin muet : aucune trame de données hors la confirmation.
fn half_loss(link: Link, seed: u64) -> Outcome {
    let mut network = Network::new(Start::Both);
    network.link = link;
    network.delays = Rng(seed);
    let mut start = Rng(seed.wrapping_mul(977));
    let late = usize::try_from(start.below(1)).unwrap();
    network.awake[late] = false;
    network.wakes_at = Some((late, start.below(3_000)));
    let mut lost = losing(seed, 50);
    // Sans demande au premier pas, rien ne s'ouvrira : inutile de simuler une heure.
    network.tick(&mut lost);
    assert!(network.sent > 0, "graine {seed} : aucune demande émise");
    let agreed = network.agreed_by(LIMIT, &mut lost);
    if agreed.is_some() {
        let held = network.agreed();
        for _ in 0..30_000 / link.tick {
            network.tick(&mut lost);
        }
        if network.agreed() == held {
            return Outcome::Common;
        }
    }
    let [a, b] = &network.nodes;
    match (a.session(), b.session()) {
        (Some(one), Some(other)) if one != other => Outcome::Split,
        _ => Outcome::Other,
    }
}

fn assert_every_seed_ends_in_a_common_session(link: Link, seeds: impl Iterator<Item = u64>) {
    let failed: Vec<(u64, Outcome)> = seeds
        .map(|seed| (seed, half_loss(link, seed)))
        .filter(|&(_, outcome)| outcome != Outcome::Common)
        .collect();
    let split = failed.iter().filter(|(_, o)| *o == Outcome::Split).count();
    assert!(
        failed.is_empty(),
        "{} échecs, dont {split} où chacun a sa session : {failed:?}",
        failed.len()
    );
}

/// S'arrête à la première graine en échec : un lien qui ne s'ouvre pas coûte une heure simulée.
fn assert_each_seed_ends_in_a_common_session(link: Link, seeds: [u64; 6]) {
    for seed in seeds {
        assert_eq!(half_loss(link, seed), Outcome::Common, "graine {seed}");
    }
}

/// Sans la fermeture de la session que rien n'a prouvée, chacune de ces graines laisse les deux
/// nœuds sur des sessions différentes, muets.
#[test]
fn frozen_seeds_at_half_loss_on_a_fast_link_end_in_a_common_session() {
    assert_each_seed_ends_in_a_common_session(FAST, [87, 179, 202, 309, 566, 1_058]);
}

#[test]
fn frozen_seeds_at_half_loss_on_a_slow_link_end_in_a_common_session() {
    assert_each_seed_ends_in_a_common_session(SLOW, [272, 309, 945, 1_362, 1_452, 1_731]);
}

#[test]
#[ignore = "série longue, à lancer en release"]
fn two_thousand_seeds_at_half_loss_on_a_fast_link() {
    assert_every_seed_ends_in_a_common_session(FAST, 0..2_000);
}

#[test]
#[ignore = "série longue, à lancer en release"]
fn two_thousand_seeds_at_half_loss_on_a_slow_link() {
    assert_every_seed_ends_in_a_common_session(SLOW, 0..2_000);
}

/// Pertes de `percent` pour cent, les trois départs, trente graines.
fn assert_thirty_seeds_end_in_a_common_session(percent: u64) {
    for seed in 0..30 {
        for start in STARTS {
            let mut network = Network::new(start);
            // La perte dure : la session commune doit venir et rester malgré elle.
            network.settle(&mut losing(seed, percent));
        }
    }
}

#[test]
fn thirty_seeds_without_loss_end_in_a_common_session() {
    assert_thirty_seeds_end_in_a_common_session(0);
}

#[test]
fn thirty_seeds_at_ten_percent_loss_end_in_a_common_session() {
    assert_thirty_seeds_end_in_a_common_session(10);
}

#[test]
fn thirty_seeds_at_thirty_percent_loss_end_in_a_common_session() {
    assert_thirty_seeds_end_in_a_common_session(30);
}

#[test]
fn thirty_seeds_at_fifty_percent_loss_end_in_a_common_session() {
    assert_thirty_seeds_end_in_a_common_session(50);
}

/// La plus petite identité, d'indice 1, attend la confirmation, perdue, quand la plus grande
/// redémarre. Rend le réseau et l'instant du redémarrage.
fn larger_restarts_before_the_confirmation() -> (Network, u64) {
    let mut network = Network::new(Start::One(1));
    network.link = FAST;
    let mut lost = |rank| rank == 5;
    while network.sent < 6 && network.now < 5_000 {
        network.tick(&mut lost);
    }
    assert!(network.nodes[1].unconfirmed().is_some());
    network.restart(0, 0x80);
    let at = network.now;
    (network, at)
}

fn common(network: &Network) -> Option<SessionId> {
    let [a, b] = &network.nodes;
    a.session().filter(|id| b.session() == Some(*id))
}

#[test]
fn a_larger_node_restarting_before_the_confirmation_is_joined_at_once() {
    let (mut network, at) = larger_restarts_before_the_confirmation();
    while common(&network).is_none() {
        assert!(network.now < at + 500, "réouverture lente");
        network.tick(&mut |_| false);
    }
}

#[test]
fn with_traffic_the_session_of_a_restarted_neighbor_is_kept() {
    let (mut network, _) = larger_restarts_before_the_confirmation();
    network.traffic_every = Some(5_000);
    while common(&network).is_none() {
        assert!(network.now < LIMIT, "aucune session commune");
        network.tick(&mut |_| false);
    }
    let first = common(&network).unwrap();
    for _ in 0..SETTLING / FAST.tick {
        network.tick(&mut |_| false);
        assert_eq!(common(&network), Some(first));
    }
    assert_eq!(network.closed, 0);
}

/// Le prix de la règle : le voisin resté muet, une session bonne est fermée puis rouverte.
#[test]
fn a_mute_neighbor_costs_one_closing_then_a_new_session() {
    let (mut network, _) = larger_restarts_before_the_confirmation();
    network.settle(&mut |_| false);
    assert_eq!(network.closed, 1);
}

#[test]
fn a_third_party_without_a_key_does_not_cut_an_established_session() {
    let mut network = Network::new(Start::Both);
    let session = network.settle(&mut |_| false);
    network.stray_every = Some(1_000);
    let now = Millis(network.now);
    let (_, _, message2) = before_message(1);
    let (_, _, message3) = before_message(2);
    for _ in 0..SETTLING / TICK {
        for node in &mut network.nodes {
            for forged in [&message2, &message3] {
                assert!(node.receive(now, forged).is_err());
            }
        }
        network.tick(&mut |_| false);
        assert_eq!(network.agreed(), Some(session));
    }
    assert!(network.strays > 100);
    assert_eq!(network.closed, 0);
}

/// Un voisin absent une heure, puis présent : une demande toutes les 30 s après les huit envois,
/// et la session s'ouvre dès la suivante au plus.
fn assert_an_absent_neighbor_is_cheap_to_wait_for(absent: usize) {
    const HOUR: u64 = 3_600_000;
    let mut network = Network::new(Start::One(1 - absent));
    while network.now < HOUR {
        network.tick(&mut |_| true);
    }
    let abandoned = network.emitted.iter().filter(|&&at| at >= 91_500);
    let late: Vec<u64> = abandoned.copied().collect();
    assert_eq!(
        late.len(),
        1 + usize::try_from((HOUR - 1 - 91_500) / 30_000).unwrap()
    );
    assert!(late.windows(2).all(|pair| pair[1] - pair[0] == 30_000));

    network.restart(absent, 0x80);
    let at = network.agreed_by(HOUR + 30_500, &mut |_| false);
    assert!(at.is_some(), "absent : {absent}");
}

#[test]
fn an_absent_larger_node_is_asked_every_30_s_and_joined_within_30_s() {
    assert_an_absent_neighbor_is_cheap_to_wait_for(0);
}

#[test]
fn an_absent_smaller_node_is_asked_every_30_s_and_joined_within_30_s() {
    assert_an_absent_neighbor_is_cheap_to_wait_for(1);
}
