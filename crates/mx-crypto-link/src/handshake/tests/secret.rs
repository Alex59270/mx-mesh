//! « Un secret, une session » : quel que soit l'ordre des messages, des trames, des redémarrages
//! et des pannes d'aléa, aucune session de lien n'est établie sous un secret qui en a déjà ouvert
//! une, ni établie deux fois.

use alloc::collections::BTreeSet;

use proptest::prelude::*;

use super::*;

#[derive(Debug, Clone, Copy)]
enum Op {
    Poll(usize, u64),
    /// Remet l'un des messages ou des confirmations en route, sans le retirer une fois sur quatre.
    Deliver(usize, bool),
    Drop(usize),
    Unreadable(usize),
    Entropy(usize, bool),
    Restart(usize),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (0..2_usize, prop_oneof![Just(500_u64), Just(31_000), Just(100_000)])
            .prop_map(|(node, after)| Op::Poll(node, after)),
        6 => (any::<usize>(), prop::bool::weighted(0.25)).prop_map(|(at, keep)| Op::Deliver(at, keep)),
        1 => any::<usize>().prop_map(Op::Drop),
        1 => (0..2_usize).prop_map(Op::Unreadable),
        1 => (0..2_usize, any::<bool>()).prop_map(|(node, failing)| Op::Entropy(node, failing)),
        1 => (0..2_usize).prop_map(Op::Restart),
    ]
}

#[derive(Clone)]
enum Carried {
    Message(Vec<u8>),
    Confirmation(SessionId),
}

struct World {
    nodes: [Handshake<Draws>; 2],
    in_flight: Vec<(usize, Carried)>,
    now: u64,
    instances: u64,
    /// Nœud et secret sous lesquels une session de lien a été établie.
    used: BTreeSet<(usize, [u8; 32])>,
    opened: [BTreeSet<[u8; 32]>; 2],
}

impl World {
    fn new() -> Self {
        let (a, b) = pair();
        Self {
            nodes: [a, b],
            in_flight: Vec::new(),
            now: 0,
            instances: 0,
            used: BTreeSet::new(),
            opened: [BTreeSet::new(), BTreeSet::new()],
        }
    }

    fn secret(&self, node: usize) -> Option<[u8; 32]> {
        self.nodes[node]
            .reply_secret
            .as_ref()
            .map(|secret| ***secret)
    }

    /// Exécute `entry` sur `node` et contrôle ce qu'elle établit.
    fn run(
        &mut self,
        node: usize,
        entry: impl FnOnce(&mut Handshake<Draws>, Millis) -> Vec<Action>,
    ) {
        let before = self.secret(node);
        let held = self.nodes[node].session();
        let actions = entry(&mut self.nodes[node], Millis(self.now));
        let established: Vec<_> = actions
            .iter()
            .filter_map(|action| match action {
                Action::Established(id) => Some(*id),
                _ => None,
            })
            .collect();
        let now_held = self.nodes[node].session();
        if now_held != held && now_held.is_some() {
            assert_eq!(established, [now_held.unwrap()], "établie sans le dire");
        }
        for id in established {
            assert!(!self.nodes[node].entropy.failing, "établie sans aléa");
            assert!(self.opened[node].insert(id.0), "session rouverte");
            assert_ne!(self.secret(node), before, "secret gardé");
            if let Some(before) = before {
                assert!(self.used.insert((node, before)), "secret servi deux fois");
            }
        }
        for action in actions {
            match action {
                Action::Send(message) => self.in_flight.push((1 - node, Carried::Message(message))),
                Action::Confirm => {
                    let id = self.nodes[node].session().unwrap();
                    self.in_flight.push((1 - node, Carried::Confirmation(id)));
                }
                Action::Established(_) | Action::Closed(_) => {}
            }
        }
    }

    fn apply(&mut self, op: Op) {
        match op {
            Op::Poll(node, after) => {
                self.now += after;
                self.run(node, |side, now| side.poll(now).unwrap_or_default());
            }
            Op::Deliver(at, keep) => {
                if self.in_flight.is_empty() {
                    return;
                }
                let at = at % self.in_flight.len();
                let (to, carried) = if keep {
                    self.in_flight[at].clone()
                } else {
                    self.in_flight.swap_remove(at)
                };
                self.run(to, |side, now| match carried {
                    Carried::Message(message) => side.receive(now, &message).unwrap_or_default(),
                    Carried::Confirmation(id) if side.unconfirmed() == Some(id) => side
                        .peer_confirmed(now, FrameKind::Confirmation)
                        .map_or_else(|_| Vec::new(), |action| action.into_iter().collect()),
                    Carried::Confirmation(id) if side.session() == Some(id) => {
                        side.session_proven(now, FrameKind::Confirmation);
                        Vec::new()
                    }
                    Carried::Confirmation(_) => side.unreadable_frame(now).unwrap_or_default(),
                });
            }
            Op::Drop(at) => {
                if !self.in_flight.is_empty() {
                    let at = at % self.in_flight.len();
                    self.in_flight.swap_remove(at);
                }
            }
            Op::Unreadable(node) => {
                self.run(node, |side, now| {
                    side.unreadable_frame(now).unwrap_or_default()
                });
            }
            Op::Entropy(node, failing) => self.nodes[node].entropy.failing = failing,
            Op::Restart(node) => {
                let (seed, neighbor) = [(SEED_A, SEED_B), (SEED_B, SEED_A)][node];
                self.instances += 1;
                self.nodes[node] = side(seed, neighbor);
                self.nodes[node].entropy.stream = self.instances;
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn a_secret_opens_at_most_one_session(ops in prop::collection::vec(op(), 0..300)) {
        let mut world = World::new();
        for op in ops {
            world.apply(op);
        }
    }
}
