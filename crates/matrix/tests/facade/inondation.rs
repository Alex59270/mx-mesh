//! Voisin qui inonde sans fin et voisin discret, sur un transport à file finie commune.

use std::collections::VecDeque;

use matrix::mx_core::NodeId;
use matrix::ports::Frame;

use crate::attente::*;
use crate::common::*;

/// Trames par milliseconde du voisin qui inonde : le double de ce que le nœud vérifie.
const PER_MS: u64 = 20;
const DURATION: u64 = 500;
/// Une trame discrète par fenêtre.
const WINDOW: u64 = 10;
/// File de réception du transport ; ce qui arrive quand elle est pleine est perdu.
const CAPACITY: usize = 1_000;

/// Suite pseudo-aléatoire à graine fixe (xorshift).
struct Draws(u64);

impl Draws {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % bound
    }
}

#[derive(Clone, Copy)]
enum Hosting {
    /// Appelle `step` à chaque milliseconde d'arrivées, puis tant que l'échéance est échue.
    Deadline,
    /// Appelle `step` toutes les 10 ms, sans écouter `next_deadline`.
    Fixed,
}

/// Le pire retard d'une trame discrète, en millisecondes. Panique si une seule est perdue.
fn quiet_delay(seed: u64, hosting: Hosting) -> u64 {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let (mut node, mut senders) = receiver(&host, &wire, &[1, 3], &[1, 3]);
    let mut take = |sender: usize, frames: u64, track: &str| -> VecDeque<(NodeId, Frame)> {
        senders[sender].burst(usize::try_from(frames).expect("taille"), track);
        wire.inbox.borrow_mut().drain(..).collect()
    };
    let quiets = DURATION / WINDOW;
    let mut flood = take(0, PER_MS * DURATION, "flood");
    let mut quiet = take(1, quiets, "quiet");
    let mut draws = Draws(seed);
    let mut arrivals = Vec::new();
    let mut delays = Vec::new();
    let mut seen = 0;
    let mut due = 0;
    for ms in 0..DURATION + 200 {
        if ms % WINDOW == 0 {
            due = ms + draws.below(WINDOW);
        }
        if ms < DURATION {
            let mut inbox = wire.inbox.borrow_mut();
            let slot = draws.below(PER_MS + 1);
            for place in 0..=PER_MS {
                if ms == due && place == slot {
                    let frame = quiet.pop_front().expect("discrète");
                    assert!(
                        inbox.len() < CAPACITY,
                        "graine {seed} : trame discrète perdue à l'arrivée, à {ms} ms"
                    );
                    inbox.push_back(frame);
                    arrivals.push(ms);
                }
                if place < PER_MS {
                    let frame = flood.pop_front().expect("inondation");
                    if inbox.len() < CAPACITY {
                        inbox.push_back(frame);
                    }
                }
            }
        }
        let now = at(START_MS + ms);
        match hosting {
            Hosting::Deadline => {
                for _ in 0..200 {
                    node.step(now).expect("pas");
                    if node.next_deadline().is_none_or(|d| d.0 > now.unix.0) {
                        break;
                    }
                }
            }
            Hosting::Fixed if ms % WINDOW == WINDOW - 1 => {
                node.step(now).expect("pas");
            }
            Hosting::Fixed => {}
        }
        wire.outbox.borrow_mut().clear();
        let state = host.0.borrow();
        for update in &state.published[seen..] {
            if let Some(n) = update.entity.as_str().strip_prefix("/t1/c42/obs/quiet/") {
                let n: usize = n.parse().expect("numéro");
                delays.push(ms - arrivals[n]);
            }
        }
        seen = state.published.len();
    }
    assert_eq!(delays.len(), arrivals.len(), "graine {seed} : perdues");
    assert_eq!(u64::try_from(delays.len()), Ok(quiets), "graine {seed}");
    delays.into_iter().max().unwrap_or(0)
}

fn check(seed: u64) {
    let delay = quiet_delay(seed, Hosting::Deadline);
    assert!(delay <= 1, "échéance : {delay} ms");
    let delay = quiet_delay(seed, Hosting::Fixed);
    assert!(delay <= 2 * WINDOW, "pas fixe : {delay} ms");
}

#[test]
fn a_quiet_neighbor_loses_nothing_under_an_endless_flood_first_draw() {
    check(1);
}

#[test]
fn a_quiet_neighbor_loses_nothing_under_an_endless_flood_second_draw() {
    check(0x9e37_79b9);
}

#[test]
fn a_quiet_neighbor_loses_nothing_under_an_endless_flood_third_draw() {
    check(424_242);
}
