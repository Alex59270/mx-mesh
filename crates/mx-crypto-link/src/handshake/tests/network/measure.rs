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
/// Intervalle entre deux trames de données de chaque nœud ; `None`, il se tait. L'indice 0 est la
/// plus grande identité.
const TRAFFIC: [(&str, [Option<u64>; 2]); 5] = [
    ("silence", [None, None]),
    ("deux sens 5 s", [Some(5_000), Some(5_000)]),
    ("un sens 5 s, le grand", [Some(5_000), None]),
    ("un sens 5 s, le petit", [None, Some(5_000)]),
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

/// La durée de garde des réglages par défaut.
fn default_kept() -> u64 {
    HandshakeTiming::default().previous_kept.0
}

#[derive(Debug, Clone, Copy, Default)]
struct Tally {
    doubts: usize,
    sessions: usize,
    closed: usize,
    closed_held: usize,
    /// Par nœud.
    bytes: [usize; 2],
    air_us: [u64; 2],
    read: usize,
    unread: usize,
    /// Trames de données non émises, faute de session de lien.
    unsent: usize,
    /// Temps passé avec au moins un nœud sans session de lien : cumul et plus long épisode. Non
    /// compté quand un nœud est éteint.
    apart: u64,
    longest_apart: u64,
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
    (network.closed, network.closed_held) = (0, 0);
    (network.bytes, network.air_us) = ([0, 0], [0, 0]);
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
    let mut tally = Tally::default();
    let mut apart_since = None;
    while network.now < end {
        let elapsed = network.now - from;
        for node in (0..2).filter(|&node| case.absent != Some(node)) {
            if case.traffic[node].is_some_and(|every| (elapsed + phase[node]).is_multiple_of(every))
            {
                if let Some(frame) = network.frame(node, FrameKind::Data) {
                    if !off && !lost(usize::MAX) {
                        network.fly(1 - node, frame);
                    }
                } else {
                    tally.unsent += 1;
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
        if !off && network.nodes.iter().any(|node| node.session().is_none()) {
            let since = *apart_since.get_or_insert(network.now - network.link.tick);
            tally.apart += network.link.tick;
            tally.longest_apart = tally.longest_apart.max(network.now - since);
        } else {
            apart_since = None;
        }
    }
    tally = Tally {
        doubts: network.doubts,
        sessions: network.sessions.len() - sessions,
        closed: network.closed,
        closed_held: network.closed_held,
        bytes: network.bytes,
        air_us: network.air_us,
        read: network.read,
        unread: network.unread,
        ..tally
    };
    if !off {
        // Après le tiers, sur un réseau sain, les deux nœuds retrouvent une session commune.
        network.traffic_every = Some(5_000);
        let at = network.now;
        while network.agreed().is_none() {
            assert!(network.now < at + 2 * HOUR, "graine {seed} : {case:?}");
            network.tick(&mut |_| false);
        }
    }
    tally
}

/// Les graines `0..seeds`, réparties sur plusieurs fils, dans l'ordre des graines.
fn over_seeds<T: Send>(seeds: u64, run: impl Fn(u64) -> T + Sync) -> Vec<T> {
    const THREADS: usize = 4;
    let run = &run;
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS)
            .map(|first| {
                scope.spawn(move || {
                    (0..seeds)
                        .skip(first)
                        .step_by(THREADS)
                        .map(|seed| (seed, run(seed)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let mut all: Vec<_> = threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect();
        all.sort_by_key(|&(seed, _)| seed);
        all.into_iter().map(|(_, result)| result).collect()
    })
}

fn tallies(case: Case, seeds: u64) -> Vec<Tally> {
    over_seeds(seeds, |seed| measure(case, seed))
}

/// Au plus une réouverture due au doute à 0, 1, 3, 7, 15 et 31 min, puis une par heure.
fn most_doubts(hours: u64) -> usize {
    usize::try_from(5 + hours).unwrap()
}

/// Ce que coûte au plus la première heure sur un lien, sur les graines courtes : les valeurs
/// mesurées, avec environ un dixième de marge sur les octets.
struct Bounds {
    /// Octets du nœud qui en émet le plus, dans un essai.
    node_bytes: usize,
    /// Octets des deux nœuds, sur tous les essais.
    all_bytes: usize,
    /// À 30 % de pertes, sur tous les essais. Sans perte, ces graines et ce tiers, qui signale
    /// aux deux nœuds au même instant, n'en donnent aucune ; ce n'est pas vrai de tout tiers.
    closed: usize,
    unread: usize,
}

/// Dans l'ordre de [`LINKS`].
const FIRST_HOUR: [Bounds; 3] = [
    Bounds {
        node_bytes: 8_500,
        all_bytes: 343_000,
        closed: 5,
        unread: 0,
    },
    Bounds {
        node_bytes: 8_300,
        all_bytes: 566_000,
        closed: 3,
        unread: 0,
    },
    Bounds {
        node_bytes: 17_500,
        all_bytes: 1_314_000,
        closed: 0,
        unread: 0,
    },
];

#[test]
fn a_third_party_without_a_key_costs_a_bounded_number_of_reopenings() {
    for ((name, link), bounds) in LINKS.into_iter().zip(FIRST_HOUR) {
        let mut all = Vec::new();
        for percent in [0, 30] {
            for (traffic_name, traffic) in TRAFFIC {
                let case = Case {
                    link,
                    percent,
                    traffic,
                    absent: None,
                    kept: default_kept(),
                    hours: 1,
                };
                for tally in tallies(case, 8) {
                    let context = alloc::format!("{name} {percent} % {traffic_name} : {tally:?}");
                    assert!(tally.doubts <= 2 * most_doubts(1), "{context}");
                    if percent == 0 {
                        assert_eq!((tally.closed, tally.unread), (0, 0), "{context}");
                    }
                    all.push(tally);
                }
            }
        }
        let node_bytes = per_node(&all, |t, node| t.bytes[node] as u64).1;
        let all_bytes: usize = total(&all, |t| t.bytes[0] + t.bytes[1]);
        let closed: usize = total(&all, |t| t.closed);
        let unread: usize = total(&all, |t| t.unread);
        let measured = alloc::format!("{name} : {node_bytes} {all_bytes} {closed} {unread}");
        assert!(node_bytes <= bounds.node_bytes as u64, "{measured}");
        assert!(all_bytes <= bounds.all_bytes, "{measured}");
        assert!(closed <= bounds.closed, "{measured}");
        assert!(unread <= bounds.unread, "{measured}");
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
            kept: default_kept(),
            hours: 4,
        };
        let tally = measure(case, 1);
        assert!((1..=most_doubts(4)).contains(&tally.doubts), "{tally:?}");
        let bytes: usize = tally.bytes.iter().sum();
        assert!(bytes <= most_doubts(4) * 8 * 33, "{tally:?}");
        assert_eq!(tally.closed, 0, "{tally:?}");
    }
}

/// Première heure de deux nœuds sous un tiers sans clé, sur la graine 0. Sans trame de données,
/// ils doutent au même instant : leurs demandes se croisent, et douze doutes ne font que six
/// sessions de lien. Sur le lien rapide, chacune coûte 477 o aux deux nœuds ensemble
/// (33 × 2 + 193 × 2 + 25). Sur le lien `LoRa`, l'aller-retour, 600 à 1 000 ms, dépasse le premier
/// renvoi, 500 ms : des messages de poignée de main partent deux fois.
#[test]
fn silent_nodes_doubt_together_and_a_slow_round_trip_adds_resends() {
    for ((_, link), bytes) in LINKS.into_iter().zip([[1_506, 1_356], [2_987, 4_835]]) {
        let case = Case {
            link,
            percent: 0,
            traffic: TRAFFIC[0].1,
            absent: None,
            kept: default_kept(),
            hours: 1,
        };
        let tally = measure(case, 0);
        assert_eq!((tally.doubts, tally.sessions), (12, 6), "{tally:?}");
        assert_eq!(tally.bytes, bytes, "{tally:?}");
    }
}

/// Valeurs d'un nœud ou d'un essai, triées : la médiane (rang du milieu, le plus haut) et le
/// maximum.
fn median_and_most(mut values: Vec<u64>) -> (u64, u64) {
    values.sort_unstable();
    (values[values.len() / 2], values[values.len() - 1])
}

fn per_node(tallies: &[Tally], value: impl Fn(&Tally, usize) -> u64) -> (u64, u64) {
    let both = tallies
        .iter()
        .flat_map(|tally| [value(tally, 0), value(tally, 1)]);
    median_and_most(both.collect())
}

fn total<T: core::iter::Sum>(tallies: &[Tally], value: impl Fn(&Tally) -> T) -> T {
    tallies.iter().map(value).sum()
}

/// Ce que les trames et les sessions perdent, sur tous les essais.
fn losses(tallies: &[Tally]) -> alloc::string::String {
    alloc::format!(
        "fermetures {} dont tenues par le voisin {} | lues {} | illisibles {} | non émises {} | sans session : cumul {:.1} s, pire {:.1} s",
        total::<usize>(tallies, |t| t.closed),
        total::<usize>(tallies, |t| t.closed_held),
        total::<usize>(tallies, |t| t.read),
        total::<usize>(tallies, |t| t.unread),
        total::<usize>(tallies, |t| t.unsent),
        total::<u64>(tallies, |t| t.apart) as f64 / 1e3,
        tallies.iter().map(|t| t.longest_apart).max().unwrap_or(0) as f64 / 1e3,
    )
}

/// Le cas de chaque lien, taux de pertes et trafic.
fn each_case(hours: u64, mut report: impl FnMut(&str, Case)) {
    for (link_name, link) in LINKS {
        for percent in [0, 30] {
            for (traffic_name, traffic) in TRAFFIC {
                let case = Case {
                    link,
                    percent,
                    traffic,
                    absent: None,
                    kept: default_kept(),
                    hours,
                };
                report(
                    &alloc::format!("{link_name} {percent} % {traffic_name}"),
                    case,
                );
            }
        }
    }
}

/// La première heure du tiers, la plus chère : médiane et maximum.
#[test]
#[ignore = "série longue, à lancer en release avec --nocapture"]
fn long_series_of_the_first_hour_of_a_third_party_without_a_key() {
    each_case(1, |label, case| {
        let all = tallies(case, 100);
        let doubts = median_and_most(all.iter().map(|t| t.doubts as u64).collect());
        let bytes = per_node(&all, |t, node| t.bytes[node] as u64);
        let air = per_node(&all, |t, node| t.air_us[node]);
        println!(
            "H1 {label} | réouvertures (deux nœuds) {} / {} | par nœud : {} / {} o, {:.1} / {:.1} s | {}",
            doubts.0,
            doubts.1,
            bytes.0,
            bytes.1,
            air.0 as f64 / 1e6,
            air.1 as f64 / 1e6,
            losses(&all),
        );
    });
}

/// La moyenne sur 4 h, qui ne borne ni la première heure ni une durée plus longue.
#[test]
#[ignore = "série longue, à lancer en release avec --nocapture"]
fn long_series_of_a_third_party_without_a_key() {
    const SEEDS: u64 = 20;
    let print = |label: &str, case: Case| {
        let all = tallies(case, SEEDS);
        let hours = (SEEDS * case.hours) as f64;
        let nodes = if case.absent.is_some() { 1.0 } else { 2.0 };
        println!(
            "H4 {label} | réouvertures/h {:.2} | sessions/h {:.2} | par nœud et par heure : {:.0} o, {:.2} s | {}",
            total::<usize>(&all, |t| t.doubts) as f64 / hours,
            total::<usize>(&all, |t| t.sessions) as f64 / hours,
            total::<usize>(&all, |t| t.bytes[0] + t.bytes[1]) as f64 / hours / nodes,
            total::<u64>(&all, |t| t.air_us[0] + t.air_us[1]) as f64 / 1e6 / hours / nodes,
            losses(&all),
        );
    };
    each_case(4, print);
    for (link_name, link) in LINKS {
        for absent in [0, 1] {
            let case = Case {
                link,
                percent: 0,
                traffic: TRAFFIC[0].1,
                absent: Some(absent),
                kept: default_kept(),
                hours: 10,
            };
            print(&alloc::format!("{link_name} voisin {absent} éteint"), case);
        }
    }
}

/// Ce que perd la lecture selon la durée de garde de la session de lien remplacée. À 50 % de
/// pertes, des demandes sont abandonnées et les suivantes durent 240 s.
#[test]
#[ignore = "série longue, à lancer en release avec --nocapture"]
fn long_series_of_the_time_a_replaced_session_is_kept() {
    for percents in [&[0, 30][..], &[50]] {
        for kept in [
            0, 10_000, 30_000, 60_000, 120_000, 240_000, 300_000, 600_000,
        ] {
            let mut all = Vec::new();
            for (_, link) in LINKS {
                for &percent in percents {
                    for &(_, traffic) in &TRAFFIC[1..] {
                        let case = Case {
                            link,
                            percent,
                            traffic,
                            absent: None,
                            kept,
                            hours: 4,
                        };
                        all.extend(tallies(case, 20));
                    }
                }
            }
            println!(
                "GARDE {percents:?} % | {kept} ms | {} h | {}",
                4 * all.len(),
                losses(&all),
            );
        }
    }
}

/// Une demande faite après un abandon, puis des pertes vers le demandeur, à côté d'un voisin qui
/// ne peut plus douter.
#[derive(Debug, Clone, Copy)]
struct GivenUp {
    link: Link,
    /// Les deux nœuds émettent des données ; sinon le demandeur seul.
    both_talk: bool,
    /// Durée de garde de la session de lien remplacée.
    kept: u64,
    /// Durée pendant laquelle rien n'arrive au demandeur, dès que le voisin a la nouvelle session.
    lost_for: u64,
}

#[derive(Debug, Clone, Copy)]
struct Recovery {
    /// Le demandeur avait abandonné sa demande, sa session en place, quand il a émis la suivante.
    had_given_up: bool,
    /// Écart que le voisin doit encore respecter avant un doute, quand les pertes commencent.
    neighbor_wait: u64,
    /// Les deux nœuds tiennent des sessions différentes quand les pertes commencent.
    split: bool,
    /// Demandes émises par le voisin depuis le début des pertes.
    neighbor_requests: usize,
    /// Temps écoulé du début des pertes à la session commune ; `None`, elle n'est pas venue.
    common_after: Option<u64>,
    /// Trames de données illisibles depuis le début des pertes, les deux nœuds confondus.
    unread: usize,
}

/// Temps simulé au-delà duquel une étape de la mise en situation échoue.
const STAGE_LIMIT: u64 = 10 * HOUR;
/// Temps suivi après le début des pertes.
const RECOVERY_LIMIT: u64 = 90 * 60_000;
/// Les trames encore en vol à la session commune comptent aussi.
const AFTER_COMMON: u64 = 10_000;

/// `node` signale une trame illisible. Rend `true` s'il émet alors une demande.
fn report_unreadable(
    network: &mut Network,
    node: usize,
    lost: &mut impl FnMut(usize) -> bool,
) -> bool {
    let actions = network.nodes[node]
        .unreadable_frame(Millis(network.now))
        .unwrap();
    let asks = !actions.is_empty();
    network.carry(node, actions, lost);
    asks
}

/// Avance jusqu'à ce que `done` soit vrai, au plus [`STAGE_LIMIT`].
fn advance_until(
    network: &mut Network,
    lose_all: bool,
    mut done: impl FnMut(&mut Network) -> bool,
) {
    let limit = network.now + STAGE_LIMIT;
    while !done(network) {
        assert!(network.now < limit, "étape jamais atteinte");
        network.tick(&mut |_| lose_all);
    }
}

fn advance(network: &mut Network, time: u64) {
    for _ in 0..time / network.link.tick {
        network.tick(&mut |_| false);
    }
}

/// Le demandeur alterne avec la graine.
fn recover_after_a_given_up_request(case: GivenUp, seed: u64) -> Recovery {
    let requester = usize::from(!seed.is_multiple_of(2));
    let neighbor = 1 - requester;
    let mut network = Network::new(Start::Both);
    network.link = case.link;
    network.delays = Rng(seed);
    for (node, stream) in network.nodes.iter_mut().zip(1..) {
        node.timing.previous_kept = DelayMillis(case.kept);
        node.entropy.stream = stream;
    }
    network.instances = 2;
    network.traffic_every = Some(5_000);
    network.settle(&mut |_| false);
    network.traffic_every = None;
    advance(&mut network, 40_000);

    // Des doutes répétés du voisin portent son écart au maximum.
    let longest = HandshakeTiming::default().max_doubt_wait;
    let limit = network.now + STAGE_LIMIT;
    loop {
        assert!(network.now < limit, "écart du voisin jamais au maximum");
        report_unreadable(&mut network, neighbor, &mut |_| false);
        advance(&mut network, 1_000);
        let node = &network.nodes[neighbor];
        if node.doubt.is_some_and(|doubt| doubt.wait == longest)
            && node.pending.is_none()
            && network.agreed().is_some()
        {
            break;
        }
    }
    advance(&mut network, 300_000);

    // La première demande est perdue jusqu'à l'abandon.
    advance_until(&mut network, false, |network| {
        report_unreadable(network, requester, &mut |_| true)
    });
    advance_until(&mut network, true, |network| {
        network.nodes[requester].pending.is_none()
    });
    let kept_session = network.nodes[requester].session().is_some();
    let gave_up = network.nodes[requester].gave_up;
    advance_until(&mut network, false, |network| {
        report_unreadable(network, requester, &mut |_| false)
    });

    let old = network.nodes[neighbor].session();
    advance_until(&mut network, false, |network| {
        network.nodes[neighbor].session() != old
    });
    let made = network.now;
    let split = network.nodes[requester].session() != network.nodes[neighbor].session();
    let neighbor_wait = network.nodes[neighbor]
        .doubt
        .filter(|doubt| made < doubt.at.0 + doubt.wait.0)
        .map_or(0, |doubt| doubt.wait.0);
    network.traffic_every = Some(5_000);
    network.talks = [0, 1].map(|node| case.both_talk || node == requester);
    network.unread = 0;

    let mut neighbor_requests = 0;
    let mut common_after = None;
    while network.now < made + RECOVERY_LIMIT
        && common_after.is_none_or(|after| network.now <= made + after + AFTER_COMMON)
    {
        if network.now < made + case.lost_for {
            network.in_flight.retain(|&(_, to, _)| to != requester);
        }
        let asked = network.nodes[neighbor].pending.is_some();
        network.tick(&mut |_| false);
        neighbor_requests += usize::from(!asked && network.nodes[neighbor].pending.is_some());
        if common_after.is_none() && network.agreed().is_some() {
            common_after = Some(network.now - made);
        }
    }
    Recovery {
        had_given_up: kept_session && gave_up,
        neighbor_wait,
        split,
        neighbor_requests,
        common_after,
        unread: network.unread,
    }
}

/// Le scénario des séries qui suivent : abandon, voisin sans doute possible, pertes plus longues
/// que la garde, puis retour à une session commune par le doute du demandeur.
#[test]
fn a_request_made_after_a_given_up_one_is_recovered_when_the_neighbor_cannot_doubt() {
    let case = GivenUp {
        link: LORA,
        both_talk: true,
        kept: 120_000,
        lost_for: 300_000,
    };
    for seed in [0, 1] {
        let recovery = recover_after_a_given_up_request(case, seed);
        assert!(recovery.had_given_up && recovery.split, "{recovery:?}");
        assert_eq!(recovery.neighbor_wait, 3_600_000, "{recovery:?}");
        assert_eq!(recovery.neighbor_requests, 0, "{recovery:?}");
        let after = recovery.common_after.unwrap();
        // Demi-heure : le voisin ne doute pas avant une heure, le retour vient donc du demandeur.
        assert!((case.lost_for..HOUR / 2).contains(&after), "{recovery:?}");
        assert!(recovery.unread > 0, "{recovery:?}");
    }
}

/// Maximums observés sur les trois durées de pertes, 60 graines chacune.
fn report_recoveries(link_name: &str, link: Link) {
    for both_talk in [false, true] {
        for kept in [120_000, 300_000] {
            let all: Vec<Recovery> = [230_000, 260_000, 300_000]
                .into_iter()
                .flat_map(|lost_for| {
                    let case = GivenUp {
                        link,
                        both_talk,
                        kept,
                        lost_for,
                    };
                    over_seeds(60, |seed| recover_after_a_given_up_request(case, seed))
                })
                .collect();
            println!(
                "ABANDON {link_name} | {} émetteur(s) | garde {} s | retour au plus {:.1} s | illisibles au plus {} par essai | jamais revenus {}/{}",
                1 + usize::from(both_talk),
                kept / 1_000,
                all.iter().filter_map(|r| r.common_after).max().unwrap_or(0) as f64 / 1e3,
                all.iter().map(|r| r.unread).max().unwrap_or(0),
                all.iter().filter(|r| r.common_after.is_none()).count(),
                all.len(),
            );
        }
    }
}

#[test]
#[ignore = "série longue, à lancer en release avec --nocapture"]
fn long_series_after_a_given_up_request_on_a_fast_link() {
    let (name, link) = LINKS[0];
    report_recoveries(name, link);
}

#[test]
#[ignore = "série longue, à lancer en release avec --nocapture"]
fn long_series_after_a_given_up_request_on_a_lora_link() {
    let (name, link) = LINKS[1];
    report_recoveries(name, link);
}

#[test]
#[ignore = "série longue, à lancer en release avec --nocapture"]
fn long_series_after_a_given_up_request_on_a_slow_link() {
    let (name, link) = LINKS[2];
    report_recoveries(name, link);
}
