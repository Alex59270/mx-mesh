//! Deux nœuds sur un lien simulé à temps virtuel, avec pertes et redémarrages.
//!
//! La confirmation du répondeur, une trame de données vide sur un vrai lien, est ici un message
//! qui porte l'identifiant de session et se perd comme les autres. L'initiateur ne la prend en
//! compte que pour la session qu'il attend, comme le ferait l'authentification de la trame.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use super::*;

const TICK: u64 = 100;
/// Au-delà, le lien est tenu pour bloqué.
const LIMIT: u64 = 600_000;
/// Durée pendant laquelle une session établie doit ensuite rester la même.
const SETTLING: u64 = 200_000;

enum Wire {
    Message(Vec<u8>),
    Confirm(SessionId),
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
    in_flight: Vec<(usize, Wire)>,
    now: u64,
    sent: usize,
    delivered: usize,
    sessions: BTreeSet<[u8; 32]>,
    /// Chaque nœud reçoit aussi, à intervalle régulier, une poignée de main dont l'attestation
    /// est refusée au troisième message.
    refused_exchanges: bool,
    refusals: usize,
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
            in_flight: Vec::new(),
            now: 0,
            sent: 0,
            delivered: 0,
            sessions: BTreeSet::new(),
            refused_exchanges: false,
            refusals: 0,
        }
    }

    /// Met en vol les actions du nœud `from`, sauf les transmissions que `lost` désigne par
    /// leur rang.
    fn carry(&mut self, from: usize, actions: Vec<Action>, lost: &mut impl FnMut(usize) -> bool) {
        for action in actions {
            let wire = match action {
                Action::Send(message) => Wire::Message(message),
                Action::Confirm => Wire::Confirm(self.nodes[from].session().unwrap()),
                Action::Established(id) => {
                    self.sessions.insert(id.0);
                    continue;
                }
            };
            let rank = self.sent;
            self.sent += 1;
            if !lost(rank) {
                self.in_flight.push((1 - from, wire));
            }
        }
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

    fn tick(&mut self, lost: &mut impl FnMut(usize) -> bool) {
        if self.refused_exchanges && self.now % 5_000 == 0 {
            self.refused_exchange(0);
            self.refused_exchange(1);
        }
        for (to, wire) in core::mem::take(&mut self.in_flight) {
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
                Wire::Confirm(id) => {
                    if node.unconfirmed() == Some(id) {
                        let actions = node.peer_confirmed().into_iter().collect();
                        self.carry(to, actions, lost);
                    }
                }
            }
        }
        for node in 0..2 {
            if self.awake[node] {
                let actions = self.nodes[node].poll(Millis(self.now)).unwrap();
                self.carry(node, actions, lost);
            }
        }
        self.now += TICK;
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
        for _ in 0..SETTLING / TICK {
            self.tick(lost);
            assert_eq!(self.nodes[0].session(), Some(agreed));
            assert_eq!(self.nodes[1].session(), Some(agreed));
        }
        agreed
    }

    fn restart(&mut self, node: usize, entropy: u8) {
        let (seed, neighbor) = [(SEED_A, SEED_B), (SEED_B, SEED_A)][node];
        self.nodes[node] = side(seed, neighbor);
        self.nodes[node].entropy.next = entropy;
        self.awake[node] = true;
    }
}

const STARTS: [Start; 3] = [Start::One(0), Start::One(1), Start::Both];

#[test]
fn without_loss_four_transmissions_give_one_session() {
    for start in STARTS {
        let mut network = Network::new(start);
        network.settle(&mut |_| false);
        assert_eq!(network.sessions.len(), 1, "{start:?}");
        if start != Start::Both {
            assert_eq!(network.sent, 4, "{start:?}");
        }
    }
}

#[test]
fn any_one_lost_transmission_still_gives_one_session() {
    for start in STARTS {
        for lost_rank in 0..10 {
            let mut network = Network::new(start);
            network.settle(&mut |rank| rank == lost_rank);
            assert_eq!(network.sessions.len(), 1, "{start:?}, rang {lost_rank}");
        }
    }
}

#[test]
fn every_combination_of_losses_among_the_first_eight_gives_one_session() {
    for start in STARTS {
        for pattern in 0_u32..256 {
            let mut network = Network::new(start);
            network.settle(&mut |rank| rank < 8 && pattern & (1 << rank) != 0);
            assert_eq!(network.sessions.len(), 1, "{start:?}, pertes {pattern:08b}");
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
fn thirty_seeds_at_thirty_percent_loss_end_in_a_common_session() {
    for seed in 0..30 {
        for start in [Start::One(0), Start::Both] {
            let mut network = Network::new(start);
            let mut lost = thirty_percent(seed);
            // La perte dure : la session commune doit venir et rester malgré elle.
            network.settle(&mut lost);
        }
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
        // La confirmation, quatrième transmission, est perdue.
        let mut lost = |rank| rank == 3;
        while network.sent < 4 && network.now < 5_000 {
            network.tick(&mut lost);
        }
        assert_eq!(network.sent, 4);
        assert!(network.nodes[0].unconfirmed().is_some());
        network.restart(node, 0x80);
        network.settle(&mut lost);
    }
}
