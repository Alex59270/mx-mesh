//! Étude Flash de classe 0 : effet sur PC des tables du cœur avec 10 000 opérations, profil par
//! défaut. Trois durées par charge et par graine : admission, révocation de l'auteur avec son
//! recalcul, réconciliation d'un pair à qui manque une opération sur dix.
//!
//! `cargo run --release -p mx-sim --example temps_10k [--features mx-core/flat-tables,...]`

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use mx_core::{Millis, NodeId, UnixMillis};
use mx_engine::{Action, Event, HostTime, LinkId, ReleasedBytes};
use mx_ports::{Frame, Store};

#[path = "mesures_classe0/scenario.rs"]
mod scenario;

use scenario::{
    admit_timed, baseline_config, node, now, receive, Generator, Node, Order, Workload,
};

const LINK: LinkId = LinkId(9);

fn host(ms: u64) -> HostTime {
    HostTime::new(UnixMillis(now().0 + ms), Millis(now().0 + ms))
}

/// Remet `event` au moteur `side` et range les trames qu'il émet dans la file de l'autre.
fn step(nodes: &mut [Node; 2], queues: &mut [VecDeque<Frame>; 2], side: usize, event: Event) {
    let mut events = vec![event];
    while let Some(event) = events.pop() {
        let output = nodes[side].handle(event).expect("moteur");
        for action in output.actions {
            if let Action::Send { frame, .. } = action {
                events.push(Event::LinkReady {
                    link: LINK,
                    bytes: ReleasedBytes(frame.bytes.len()),
                    now: host(0),
                });
                queues[1 - side].push_back(frame);
            }
        }
    }
}

/// Échange direct, sans transport, jusqu'à ce que les deux journaux aient `total` opérations.
fn reconcile(nodes: &mut [Node; 2], missing: usize) -> (f64, usize) {
    let mut queues = [VecDeque::new(), VecDeque::new()];
    let mut spent = Duration::ZERO;
    let mut started = Instant::now();
    let mut frames = 0;
    let mut published = 0;
    for side in 0..2 {
        step(
            nodes,
            &mut queues,
            side,
            Event::LinkUp {
                link: LINK,
                now: host(0),
            },
        );
    }
    for round in 0..200_000_u64 {
        for side in 0..2 {
            while let Some(frame) = queues[side].pop_front() {
                frames += 1;
                if side == 1 && frame.bytes.first() != Some(&6) {
                    published += 1;
                }
                let event = Event::FrameReceived {
                    from: LINK,
                    peer: NodeId([u8::try_from(2 - side).expect("0 ou 1"); 32]),
                    frame,
                    now: host(round),
                };
                step(nodes, &mut queues, side, event);
            }
            step(nodes, &mut queues, side, Event::Tick { now: host(round) });
        }
        spent += started.elapsed();
        let held = |node: &Node| {
            node.store()
                .sync_keys(None, usize::MAX)
                .expect("journal")
                .len()
        };
        if held(&nodes[1]) >= held(&nodes[0]) {
            return (spent.as_secs_f64() * 1e3, frames);
        }
        started = Instant::now();
    }
    panic!("{missing} opérations manquantes, {published} trames d'opération, pas de convergence");
}

fn main() {
    println!("charge graine admission_ms revocation_ms reconciliation_ms trames");
    for (entities, ops) in [(1_000, 10), (10_000, 1), (100, 100), (10, 1_000)] {
        for seed in 1..=5 {
            let work = Workload {
                entities,
                ops,
                order: Order::RoundRobin,
                seed,
            };
            let mut generator = Generator::new(work);
            let mut frames = Vec::new();
            while let Some(sealed) = generator.next_op() {
                frames.push(sealed.frame);
            }
            let mut full = node(baseline_config(), &generator);
            let mut partial = node(baseline_config(), &generator);
            let missing = frames.len() / 10;
            for (index, frame) in frames.iter().enumerate() {
                if index < frames.len() - missing {
                    receive(&mut partial, frame.clone());
                }
            }
            let admitted = admit_timed(&mut full, frames, None);
            let mut nodes = [full, partial];
            let (reconciled, exchanged) = reconcile(&mut nodes, missing);
            let started = Instant::now();
            receive(&mut nodes[0], generator.revocation());
            let revoked = started.elapsed().as_secs_f64() * 1e3;
            println!(
                "{entities}x{ops} {seed} {:.1} {revoked:.2} {reconciled:.1} {exchanged}",
                admitted.total.as_secs_f64() * 1e3
            );
        }
    }
}
