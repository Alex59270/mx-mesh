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
    /// Graine du tirage de l'inondeur de chaque trame ; 0 : à tour de rôle.
    draw: u64,
}

/// Pires retards d'une trame discrète, en millisecondes, selon qu'elle naît dans la première ou la
/// seconde moitié de l'essai. Panique si une seule n'est pas publiée.
fn delays(case: &Case) -> (usize, usize) {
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
    let (mut next, mut seen, mut read) = (0, 0, 0);
    let (mut early, mut late) = (0, 0);
    let mut draw = case.draw;
    for ms in 0..case.duration + 500 {
        if ms < case.duration {
            let mut inbox = wire.inbox.borrow_mut();
            for _ in 0..case.flood {
                let from = if case.draw == 0 {
                    next % flooders.len()
                } else {
                    // xorshift.
                    draw ^= draw << 13;
                    draw ^= draw >> 7;
                    draw ^= draw << 17;
                    let bound = u64::try_from(flooders.len()).expect("inondeurs");
                    usize::try_from(draw % bound).expect("rang")
                };
                let peer = neighbor(flooders[from]);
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
                let half = if born[n] < case.duration / 2 {
                    &mut early
                } else {
                    &mut late
                };
                *half = (*half).max(ms - born[n]);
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
    (early, late)
}

/// Pire retard d'une trame discrète sur tout l'essai.
fn worst_delay(case: &Case) -> usize {
    let (early, late) = delays(case);
    early.max(late)
}

/// Débits d'inondation sous et au-dessus des 10 000 vérifications par seconde.
fn sweep(step: usize, bound: usize, neighbors: u8, floods: [usize; 2]) {
    for flood in floods {
        let delay = worst_delay(&Case {
            neighbors,
            flood,
            composite: false,
            quiet: 100,
            bunch: 1,
            step,
            duration: 2_000,
            draw: 0,
        });
        println!("MESURE pas {step} ms, {neighbors} voisins, {flood}/ms : {delay} ms");
        assert!(
            delay <= bound,
            "{neighbors} voisins, {flood}/ms : {delay} ms"
        );
    }
}

/// Un test par hôte, nombre de voisins (un ou neuf inondeurs) et paire de débits.
macro_rules! sweeps {
    ($($name:ident: $step:literal, $bound:literal, $neighbors:literal, $floods:expr;)*) => {$(
        #[test]
        fn $name() {
            sweep($step, $bound, $neighbors, $floods);
        }
    )*};
}

sweeps! {
    no_starving_deadline_by_one_at_5_7: 0, 2, 2, [5, 7];
    no_starving_deadline_by_one_at_8_9: 0, 2, 2, [8, 9];
    no_starving_deadline_by_one_at_12_20: 0, 2, 2, [12, 20];
    no_starving_deadline_by_nine_at_5_7: 0, 2, 10, [5, 7];
    no_starving_deadline_by_nine_at_8_9: 0, 2, 10, [8, 9];
    no_starving_deadline_by_nine_at_12_20: 0, 2, 10, [12, 20];
    no_starving_step_1_by_one_at_5_7: 1, 2, 2, [5, 7];
    no_starving_step_1_by_one_at_8_9: 1, 2, 2, [8, 9];
    no_starving_step_1_by_one_at_12_20: 1, 2, 2, [12, 20];
    no_starving_step_1_by_nine_at_5_7: 1, 2, 10, [5, 7];
    no_starving_step_1_by_nine_at_8_9: 1, 2, 10, [8, 9];
    no_starving_step_1_by_nine_at_12_20: 1, 2, 10, [12, 20];
    no_starving_step_10_by_one_at_5_7: 10, 20, 2, [5, 7];
    no_starving_step_10_by_one_at_8_9: 10, 20, 2, [8, 9];
    no_starving_step_10_by_one_at_12_20: 10, 20, 2, [12, 20];
    no_starving_step_10_by_nine_at_5_7: 10, 20, 10, [5, 7];
    no_starving_step_10_by_nine_at_8_9: 10, 20, 10, [8, 9];
    no_starving_step_10_by_nine_at_12_20: 10, 20, 10, [12, 20];
    no_starving_step_50_by_one_at_5_7: 50, 100, 2, [5, 7];
    no_starving_step_50_by_one_at_8_9: 50, 100, 2, [8, 9];
    no_starving_step_50_by_one_at_12_20: 50, 100, 2, [12, 20];
    no_starving_step_50_by_nine_at_5_7: 50, 100, 10, [5, 7];
    no_starving_step_50_by_nine_at_8_9: 50, 100, 10, [8, 9];
    no_starving_step_50_by_nine_at_12_20: 50, 100, 10, [12, 20];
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
        draw: 0,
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
        draw: 0,
    });
    println!("MESURE 70 voisins, pas 10 ms : {delay} ms");
    assert!(delay <= 40, "{delay} ms");
}

/// 70 voisins, les 69 autres tirés au hasard, discret sous sa part (120 par seconde sur 142).
fn among_seventy_drawn(flood: usize, quiet: usize, bunch: usize, step: usize) -> (usize, usize) {
    let delays = delays(&Case {
        neighbors: 70,
        flood,
        composite: false,
        quiet,
        bunch,
        step,
        duration: 5_000,
        draw: 5,
    });
    println!("MESURE 70 voisins tirés, pas {step} ms, {flood}/ms, par {bunch} : {delays:?} ms");
    delays
}

/// Les retards les plus longs trouvés à la relecture. Par 8 avec une part d'avance de 3 trames,
/// le discret attend plusieurs reprises communes : long au départ, quand les parts se vident, puis
/// plus court. Les bornes laissent un peu de marge sur les 219 et 75 ms mesurés ; l'essai est
/// déterministe.
#[test]
fn a_bunched_quiet_neighbor_among_seventy_waits_without_growing_at_ten_milliseconds() {
    let (early, late) = among_seventy_drawn(9, 120, 8, 10);
    assert!(early <= 250 && late <= 100, "{early} puis {late} ms");
}

#[test]
fn a_bunched_quiet_neighbor_among_seventy_waits_without_growing_at_one_millisecond() {
    let (early, late) = among_seventy_drawn(20, 120, 8, 1);
    assert!(early <= 60 && late <= 60, "{early} puis {late} ms");
}

/// Au pas de 50 ms, le tour de rôle donne 36 trames par seconde à chacun des 70 voisins.
#[test]
fn a_quiet_neighbor_within_its_turn_among_seventy_at_fifty_milliseconds() {
    let (early, late) = among_seventy_drawn(9, 30, 1, 50);
    assert!(early <= 80 && late <= 80, "{early} puis {late} ms");
}
