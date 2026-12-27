//! Un tiers sans clé fait signaler à chaque nœud une trame illisible par seconde : ce que coûtent
//! les réouvertures, et les trames de données perdues. Simulation : ni radio ni trames chiffrées.

extern crate std;

use std::println;

use super::*;

const HOUR: u64 = 3_600_000;
const EVERY_SECOND: u64 = 1_000;
/// Aller-retour d'environ 800 ms.
const LORA: Link = Link {
    tick: TICK,
    min: 300,
    jitter: 200,
};
const LINKS: [(&str, Link); 3] = [
    (
        "rapide",
        Link {
            tick: TICK,
            min: 20,
            jitter: 20,
        },
    ),
    ("LoRa", LORA),
    ("lent", SLOW),
];
/// Intervalle entre deux trames de données de chaque nœud ; `None`, il se tait.
const TRAFFIC: [(&str, [Option<u64>; 2]); 4] = [
    ("silence", [None, None]),
    ("deux sens 5 s", [Some(5_000), Some(5_000)]),
    ("un sens 5 s", [Some(5_000), None]),
    ("deux sens 45 s", [Some(45_000), Some(45_000)]),
];

#[derive(Debug, Clone, Copy)]
struct Case {
    link: Link,
    percent: u64,
    traffic: [Option<u64>; 2],
    /// Nœud éteint.
    absent: Option<usize>,
    /// Durée de garde de la session de lien remplacée.
    kept: u64,
    hours: u64,
}

#[derive(Debug, Clone, Copy, Default)]
struct Tally {
    doubts: usize,
    sessions: usize,
    closed: usize,
    bytes: usize,
    air_us: u64,
    read: usize,
    unread: usize,
    /// Après le tiers, sur un réseau sain : le temps mis à retrouver une session commune.
    recovery: u64,
}

fn measure(case: Case, seed: u64) -> Tally {
    let mut network = Network::new(Start::Both);
    network.link = case.link;
    network.delays = Rng(seed);
    for (node, stream) in network.nodes.iter_mut().zip(1..) {
        node.timing.previous_kept = DelayMillis(case.kept);
        node.entropy.stream = stream;
    }
    network.instances = 2;
    // Mise en route avec du trafic : un silence préalable ferait rouvrir dès la première trame.
    network.traffic_every = Some(5_000);
    network.settle(&mut |_| false);
    network.traffic_every = None;
    let sessions = network.sessions.len();
    (network.closed, network.bytes, network.air_us) = (0, 0, 0);
    (network.read, network.unread, network.doubts) = (0, 0, 0);
    if let Some(node) = case.absent {
        network.awake[node] = false;
        network.in_flight.clear();
    }

    let mut draws = Rng(seed ^ 0xabcd);
    let phase = [draws.below(49) * TICK, draws.below(49) * TICK];
    let mut lost = losing(seed, case.percent);
    let from = network.now;
    let end = from + case.hours * HOUR;
    let off = case.absent.is_some();
    while network.now < end {
        let elapsed = network.now - from;
        for node in (0..2).filter(|&node| case.absent != Some(node)) {
            if case.traffic[node].is_some_and(|every| (elapsed + phase[node]).is_multiple_of(every))
            {
                if let Some(frame) = network.frame(node, FrameKind::Data) {
                    if !off && !lost(usize::MAX) {
                        network.fly(1 - node, frame);
                    }
                }
            }
            if elapsed.is_multiple_of(EVERY_SECOND) {
                let actions = network.nodes[node]
                    .unreadable_frame(Millis(network.now))
                    .unwrap();
                network.doubts += usize::from(!actions.is_empty());
                network.carry(node, actions, &mut |rank| off || lost(rank));
            }
        }
        network.tick(&mut |rank| off || lost(rank));
    }
    let mut tally = Tally {
        doubts: network.doubts,
        sessions: network.sessions.len() - sessions,
        closed: network.closed,
        bytes: network.bytes,
        air_us: network.air_us,
        read: network.read,
        unread: network.unread,
        recovery: 0,
    };
    if !off {
        network.traffic_every = Some(5_000);
        let at = network.now;
        while network.agreed().is_none() {
            assert!(network.now < at + 2 * HOUR, "graine {seed} : {case:?}");
            network.tick(&mut |_| false);
        }
        tally.recovery = network.now - at;
    }
    tally
}

/// Au plus une réouverture due au doute à 0, 1, 3, 7, 15 et 31 min, puis une par heure.
fn most_doubts(hours: u64) -> usize {
    usize::try_from(5 + hours).unwrap()
}

/// Huit envois au plus de la demande, de la réponse, du troisième message et de la confirmation.
const MOST_BYTES_A_REOPENING: usize = 8 * (33 + 193 + 193 + EMPTY_FRAME_LEN);

#[test]
fn a_third_party_without_a_key_costs_a_bounded_number_of_reopenings() {
    for (_, link) in LINKS {
        for percent in [0, 30] {
            for (name, traffic) in TRAFFIC {
                let case = Case {
                    link,
                    percent,
                    traffic,
                    absent: None,
                    kept: 120_000,
                    hours: 1,
                };
                let tally = measure(case, 1);
                let context = alloc::format!("{name}, {case:?} : {tally:?}");
                assert!(tally.doubts <= 2 * most_doubts(1), "{context}");
                assert!(
                    tally.bytes <= 2 * most_doubts(1) * MOST_BYTES_A_REOPENING,
                    "{context}"
                );
                if percent == 0 {
                    assert_eq!((tally.closed, tally.unread), (0, 0), "{context}");
                }
            }
        }
    }
}

/// Voisin éteint : au plus huit demandes de 33 o par réouverture.
#[test]
fn a_third_party_beside_a_switched_off_neighbor_costs_a_bounded_number_of_requests() {
    for absent in [0, 1] {
        let case = Case {
            link: LORA,
            percent: 0,
            traffic: TRAFFIC[0].1,
            absent: Some(absent),
            kept: 120_000,
            hours: 4,
        };
        let tally = measure(case, 1);
        assert!((1..=most_doubts(4)).contains(&tally.doubts), "{tally:?}");
        assert!(tally.bytes <= most_doubts(4) * 8 * 33, "{tally:?}");
        assert_eq!(tally.closed, 0, "{tally:?}");
    }
}

const SEEDS: u64 = 20;
const HOURS: u64 = 4;

fn summed(case: Case) -> (Tally, u64) {
    let mut sum = Tally::default();
    for seed in 0..SEEDS {
        let tally = measure(case, seed);
        sum.doubts += tally.doubts;
        sum.sessions += tally.sessions;
        sum.closed += tally.closed;
        sum.bytes += tally.bytes;
        sum.air_us += tally.air_us;
        sum.read += tally.read;
        sum.unread += tally.unread;
        sum.recovery = sum.recovery.max(tally.recovery);
    }
    (sum, SEEDS * case.hours)
}

fn print(label: &str, case: Case) {
    let (sum, hours) = summed(case);
    let nodes = if case.absent.is_some() { 1 } else { 2 };
    println!(
        "{label} | réouvertures/h {:.2} | sessions/h {:.2} | par nœud et par heure : {:.0} o, {:.2} s | fermetures {} en {hours} h | lues {} | illisibles {} | reprise au pire {} s",
        sum.doubts as f64 / hours as f64,
        sum.sessions as f64 / hours as f64,
        sum.bytes as f64 / (hours * nodes) as f64,
        sum.air_us as f64 / 1e6 / (hours * nodes) as f64,
        sum.closed,
        sum.read,
        sum.unread,
        sum.recovery / 1_000,
    );
}

#[test]
#[ignore = "série longue, à lancer en release avec --nocapture"]
fn long_series_of_a_third_party_without_a_key() {
    for (link_name, link) in LINKS {
        for percent in [0, 30] {
            for (traffic_name, traffic) in TRAFFIC {
                let case = Case {
                    link,
                    percent,
                    traffic,
                    absent: None,
                    kept: 120_000,
                    hours: HOURS,
                };
                print(
                    &alloc::format!("{link_name} {percent} % {traffic_name}"),
                    case,
                );
            }
        }
        for absent in [0, 1] {
            let case = Case {
                link,
                percent: 0,
                traffic: TRAFFIC[0].1,
                absent: Some(absent),
                kept: 120_000,
                hours: 10,
            };
            print(&alloc::format!("{link_name} voisin {absent} éteint"), case);
        }
    }
}

/// Ce que perd la lecture selon la durée de garde de la session de lien remplacée.
#[test]
#[ignore = "série longue, à lancer en release avec --nocapture"]
fn long_series_of_the_time_a_replaced_session_is_kept() {
    for (link_name, link) in LINKS {
        for percent in [0, 30] {
            for (traffic_name, traffic) in &TRAFFIC[1..] {
                for kept in [0, 10_000, 30_000, 60_000, 120_000, 240_000, 600_000] {
                    let case = Case {
                        link,
                        percent,
                        traffic: *traffic,
                        absent: None,
                        kept,
                        hours: HOURS,
                    };
                    let label =
                        alloc::format!("GARDE {link_name} {percent} % {traffic_name} {kept}");
                    print(&label, case);
                }
            }
        }
    }
}
