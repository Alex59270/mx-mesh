//! Des voisins qui inondent sans fin ne prennent pas le tour d'un voisin resté sous sa part.

use std::collections::VecDeque;

use matrix::mx_core::NodeId;
use matrix::ports::Frame;

use crate::attente::*;
use crate::common::*;

/// Graine du voisin discret.
const QUIET: u8 = 3;

struct Case {
    /// Voisins déclarés : tous inondent, sauf le discret.
    neighbors: u8,
    /// Trames par milliseconde, tous les inondeurs réunis.
    flood: usize,
    /// Éléments par trame d'un inondeur.
    composite: bool,
    /// Trames du discret par seconde.
    quiet: usize,
    /// Trames du discret émises ensemble, au même rythme moyen.
    bunch: usize,
    /// Pas fixe de l'hôte en millisecondes ; 0 : à chaque milliseconde puis tant que l'échéance
    /// est échue.
    step: usize,
    duration: usize,
}

/// Pire retard d'une trame discrète, en millisecondes. Panique si une seule n'est pas publiée.
fn worst_delay(case: &Case) -> usize {
    let (host, wire) = (Host::default(), Wire::alone(2));
    let flooders: Vec<u8> = [1]
        .into_iter()
        .chain(100..)
        .take(usize::from(case.neighbors) - 1)
        .collect();
    let declared: Vec<u8> = flooders.iter().copied().chain([QUIET]).collect();
    let (mut node, mut senders) = receiver(&host, &wire, &declared, &[1, QUIET]);
    // Une copie coûte une vérification comme une trame neuve : un lot resservi en boucle suffit.
    senders[0].burst(1_600, "flood");
    if case.composite {
        compose(&wire);
    }
    let pool: Vec<(NodeId, Frame)> = wire.inbox.borrow_mut().drain(..).collect();
    let total = case.duration * case.quiet / 1_000;
    senders[1].burst(total, "quiet");
    let mut quiet: VecDeque<_> = wire.inbox.borrow_mut().drain(..).collect();
    let mut born = Vec::new();
    let (mut next, mut seen, mut read, mut worst) = (0, 0, 0, 0);
    for ms in 0..case.duration + 500 {
        if ms < case.duration {
            let mut inbox = wire.inbox.borrow_mut();
            for _ in 0..case.flood {
                let peer = neighbor(flooders[next % flooders.len()]);
                inbox.push_back((peer, pool[next % pool.len()].1.clone()));
                next += 1;
            }
            let due = (ms * case.quiet / 1_000 / case.bunch + 1) * case.bunch;
            while born.len() < due.min(total) {
                inbox.push_back(quiet.pop_front().expect("discrète"));
                born.push(ms);
            }
        }
        let now = at(START_MS + u64::try_from(ms).expect("instant"));
        if case.step == 0 {
            for _ in 0..200 {
                node.step(now).expect("pas");
                if node.next_deadline().is_none_or(|d| d.0 > now.unix.0) {
                    break;
                }
            }
        } else if ms % case.step == case.step - 1 {
            node.step(now).expect("pas");
        } else {
            continue;
        }
        wire.outbox.borrow_mut().clear();
        let state = host.0.borrow();
        for update in &state.published[read..] {
            if let Some(n) = update.entity.as_str().strip_prefix("/t1/c42/obs/quiet/") {
                let n: usize = n.parse().expect("numéro");
                worst = worst.max(ms - born[n]);
                seen += 1;
            }
        }
        read = state.published.len();
    }
    assert_eq!(
        seen, total,
        "{} voisins, {}/ms : discret",
        case.neighbors, case.flood
    );
    worst
}

/// Débits d'inondation sous et au-dessus des 10 000 vérifications par seconde, avec un puis neuf
/// inondeurs.
fn sweep(step: usize, bound: usize) {
    let mut worst = 0;
    for neighbors in [2, 10] {
        for flood in [5, 7, 8, 9, 12, 20] {
            let delay = worst_delay(&Case {
                neighbors,
                flood,
                composite: false,
                quiet: 100,
                bunch: 1,
                step,
                duration: 2_000,
            });
            assert!(
                delay <= bound,
                "{neighbors} voisins, {flood}/ms : {delay} ms"
            );
            worst = worst.max(delay);
        }
    }
    println!("MESURE pas {step} ms : pire retard du discret {worst} ms");
}

#[test]
fn flooding_neighbors_do_not_starve_a_quiet_one_on_a_deadline_host() {
    sweep(0, 2);
}

#[test]
fn flooding_neighbors_do_not_starve_a_quiet_one_at_a_step_of_one_millisecond() {
    sweep(1, 2);
}

#[test]
fn flooding_neighbors_do_not_starve_a_quiet_one_at_a_step_of_ten_milliseconds() {
    sweep(10, 20);
}

#[test]
fn flooding_neighbors_do_not_starve_a_quiet_one_at_a_step_of_fifty_milliseconds() {
    sweep(50, 100);
}

/// Le discret émet juste sous sa part, `10 000 / neighbors` par seconde.
fn under_its_share(neighbors: u8, composite: bool, bunch: usize) {
    let delay = worst_delay(&Case {
        neighbors,
        flood: 2 * usize::from(neighbors),
        composite,
        quiet: 8_400 / usize::from(neighbors),
        bunch,
        step: 0,
        duration: 4_000,
    });
    println!("MESURE {neighbors} voisins, composites {composite}, par {bunch} : {delay} ms");
    assert!(delay <= 100, "{delay} ms");
}

#[test]
fn under_share_ten_singles_by_1() {
    under_its_share(10, false, 1);
}

#[test]
fn under_share_ten_singles_by_8() {
    under_its_share(10, false, 8);
}

#[test]
fn under_share_ten_composites_by_1() {
    under_its_share(10, true, 1);
}

#[test]
fn under_share_ten_composites_by_8() {
    under_its_share(10, true, 8);
}

#[test]
fn under_share_twenty_five_singles_by_1() {
    under_its_share(25, false, 1);
}

#[test]
fn under_share_twenty_five_singles_by_8() {
    under_its_share(25, false, 8);
}

#[test]
fn under_share_twenty_five_composites_by_1() {
    under_its_share(25, true, 1);
}

#[test]
fn under_share_twenty_five_composites_by_8() {
    under_its_share(25, true, 8);
}

#[test]
fn under_share_forty_singles_by_1() {
    under_its_share(40, false, 1);
}

#[test]
fn under_share_forty_singles_by_8() {
    under_its_share(40, false, 8);
}

#[test]
fn under_share_forty_composites_by_1() {
    under_its_share(40, true, 1);
}

#[test]
fn under_share_forty_composites_by_8() {
    under_its_share(40, true, 8);
}

#[test]
fn under_share_seventy_singles_by_1() {
    under_its_share(70, false, 1);
}

#[test]
fn under_share_seventy_singles_by_8() {
    under_its_share(70, false, 8);
}

#[test]
fn under_share_seventy_composites_by_1() {
    under_its_share(70, true, 1);
}

#[test]
fn under_share_seventy_composites_by_8() {
    under_its_share(70, true, 8);
}

/// Au pas de 10 ms, le tour de rôle dépasse le seau : 70 voisins, dont le discret reste sous sa
/// part de 142 trames par seconde.
#[test]
fn a_step_of_ten_milliseconds_serves_a_quiet_neighbor_among_seventy() {
    let delay = worst_delay(&Case {
        neighbors: 70,
        flood: 100,
        composite: false,
        quiet: 120,
        bunch: 1,
        step: 10,
        duration: 4_000,
    });
    println!("MESURE 70 voisins, pas 10 ms : {delay} ms");
    assert!(delay <= 40, "{delay} ms");
}
