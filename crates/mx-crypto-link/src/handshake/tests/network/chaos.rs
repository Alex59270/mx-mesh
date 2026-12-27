//! Retard, pertes, rejeu et redémarrages des deux nœuds, puis un réseau sain : les deux nœuds
//! finissent sur la même session de lien et n'en changent plus.

use super::*;

const HOSTILE: u64 = 600_000;

/// Une graine : dix minutes hostiles puis le réseau redevient rapide et sans perte. Le trafic va
/// dans les deux sens ou dans un seul, choisi par la graine. Vrai si les deux nœuds se retrouvent.
fn recovers(seed: u64) -> bool {
    let mut network = Network::new(Start::Both);
    let mut draws = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D));
    network.link = Link {
        tick: TICK,
        min: 100,
        jitter: [1_000, 20_000, 60_000, 150_000][usize::try_from(draws.below(3)).unwrap()],
    };
    network.delays = Rng(seed);
    network.traffic_every = Some(5_000);
    network.talks =
        [[true, true], [true, false], [false, true]][usize::try_from(draws.below(2)).unwrap()];
    network.heard = Some(Vec::new());
    let mut lost = losing(seed, 30);
    while network.now < HOSTILE {
        network.tick(&mut lost);
        // Sans demande dès le premier pas, rien ne s'ouvrira : échouer tout de suite.
        assert!(network.sent > 0, "graine {seed} : aucune demande émise");
        let heard = network.heard.as_ref().map_or(0, Vec::len);
        if heard > 0 && draws.below(19) == 0 {
            let at = usize::try_from(draws.below(u64::try_from(heard - 1).unwrap())).unwrap();
            let (to, wire) = network.heard.as_ref().unwrap()[at].clone();
            network.fly(to, wire);
        }
        if draws.below(899) == 0 {
            network.restart(usize::try_from(draws.below(1)).unwrap(), 0x80);
        }
    }
    network.heard = None;
    network.link = FAST;
    network.link.tick = TICK;
    let deadline = network.now + LIMIT;
    let mut lost = |_| false;
    while network.agreed().is_none() {
        if network.now > deadline {
            return false;
        }
        network.tick(&mut lost);
    }
    // Les trames encore en route depuis la phase hostile arrivent avant le contrôle.
    for _ in 0..SETTLING / TICK {
        network.tick(&mut lost);
    }
    let held = network.agreed();
    for _ in 0..SETTLING / TICK {
        network.tick(&mut lost);
    }
    held.is_some() && network.agreed() == held
}

fn assert_all_recover(seeds: impl Iterator<Item = u64>) {
    let failed: Vec<u64> = seeds.filter(|&seed| !recovers(seed)).collect();
    assert!(failed.is_empty(), "{} graines : {failed:?}", failed.len());
}

#[test]
fn delays_losses_replays_and_restarts_end_in_a_common_session() {
    assert_all_recover(0..48);
}

/// Sans la règle du doute, chacune de ces graines laisse les deux nœuds séparés.
#[test]
fn frozen_seeds_split_by_delays_or_restarts_end_in_a_common_session() {
    assert_all_recover([650, 756, 857, 941, 1_363, 1_386].into_iter());
}

#[test]
#[ignore = "série longue, à lancer en release"]
fn four_thousand_seeds_of_delays_losses_replays_and_restarts() {
    assert_all_recover(0..4_000);
}
