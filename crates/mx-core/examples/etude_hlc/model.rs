//! Horloges à dérive linéaire et échanges d'HLC par l'API `Hlc` de `mx-core`.

use crate::rng::Rng;
use mx_core::{Hlc, HlcError, UnixMillis};

/// Instant de départ commun, en ms Unix : les horloges sont alors synchronisées.
const START_MS: i64 = 1_700_000_000_000;
const DAY_MS: i64 = 86_400_000;
/// Les dérives se tirent en millièmes de ppm (milli-ppm), au pas de 1/1000 de la dérive maximale.
const DRAW_STEPS: u64 = 2_001;
const DRAW_ZERO: i64 = 1_000;
const MILLI_PPM: i64 = 1_000_000_000;

/// Horloge locale après `days` jours réels, pour une dérive de `milli_ppm`.
pub(crate) fn clock_after(days: u32, milli_ppm: i64) -> UnixMillis {
    let elapsed = i64::from(days) * DAY_MS;
    let offset = elapsed * milli_ppm / MILLI_PPM;
    UnixMillis(u64::try_from(START_MS + elapsed + offset).expect("temps positif"))
}

/// Horloges de `nodes` nœuds ; la dérive de chacun est tirée dans `[-drift_ppm, +drift_ppm]`.
///
/// Le tirage ne dépend pas de `drift_ppm` ni de `days` : à graine égale, les nœuds gardent
/// la même fraction de dérive maximale.
pub(crate) fn draw_clocks(
    rng: &mut Rng,
    nodes: usize,
    drift_ppm: u32,
    days: u32,
) -> Vec<UnixMillis> {
    (0..nodes)
        .map(|_| {
            let step = i64::try_from(rng.below(DRAW_STEPS)).expect("tirage borné") - DRAW_ZERO;
            clock_after(days, step * i64::from(drift_ppm))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Exchange {
    pub(crate) rejected_pairs: usize,
    pub(crate) senders_rejected: usize,
}

/// Une ronde : chaque nœud écrit, puis chaque autre nœud reçoit son HLC.
///
/// Les réceptions partent de l'état de chaque récepteur après sa propre écriture ; un HLC
/// accepté fait avancer l'état. Seul le rejet de dérive est attendu.
pub(crate) fn exchange(states: &mut [Hlc], nows: &[UnixMillis], cap_ms: u64) -> Exchange {
    for (state, now) in states.iter_mut().zip(nows) {
        *state = state.local_write(*now).expect("écriture locale");
    }
    let sent = states.to_vec();
    let mut sender_hit = vec![false; sent.len()];
    let mut rejected_pairs = 0;
    for (i, (state, now)) in states.iter_mut().zip(nows).enumerate() {
        let before = *state;
        for (j, remote) in sent.iter().enumerate().filter(|(j, _)| *j != i) {
            match before.receive(*remote, *now, cap_ms) {
                Ok(next) => *state = (*state).max(next),
                Err(HlcError::DriftExceeded { .. }) => {
                    rejected_pairs += 1;
                    if let Some(hit) = sender_hit.get_mut(j) {
                        *hit = true;
                    }
                }
                Err(other) => panic!("erreur HLC inattendue : {other}"),
            }
        }
    }
    Exchange {
        rejected_pairs,
        senders_rejected: sender_hit.iter().filter(|hit| **hit).count(),
    }
}

/// Premier échange après `days` jours sans synchronisation, états vierges.
pub(crate) fn partition(
    nodes: usize,
    drift_ppm: u32,
    days: u32,
    cap_ms: u64,
    seed: u64,
) -> Exchange {
    let nows = draw_clocks(&mut Rng::new(seed), nodes, drift_ppm, days);
    exchange(&mut vec![Hlc::default(); nodes], &nows, cap_ms)
}

fn lead_ms(state: Hlc, now: UnixMillis) -> u64 {
    (state.to_raw() >> 16).saturating_sub(now.0)
}

#[derive(Debug, Clone)]
pub(crate) struct Run {
    pub(crate) rejected_pairs: usize,
    pub(crate) pairs: usize,
    pub(crate) max_lead_ms: u64,
    states: Vec<Hlc>,
}

fn run(nows: &[UnixMillis], cap_ms: u64, rounds: usize, push_to: Option<usize>) -> Run {
    let mut states = vec![Hlc::default(); nows.len()];
    if let Some(target) = push_to {
        if let (Some(state), Some(now)) = (states.get_mut(target), nows.get(target)) {
            let forged = Hlc::from_raw((now.0 + cap_ms) << 16);
            *state = state
                .receive(forged, *now, cap_ms)
                .expect("avance au plafond");
        }
    }
    let mut rejected_pairs = 0;
    for _ in 0..rounds {
        rejected_pairs += exchange(&mut states, nows, cap_ms).rejected_pairs;
    }
    let max_lead_ms = states
        .iter()
        .zip(nows)
        .map(|(state, now)| lead_ms(*state, *now))
        .max()
        .unwrap_or(0);
    Run {
        rejected_pairs,
        pairs: rounds * nows.len() * nows.len().saturating_sub(1),
        max_lead_ms,
        states,
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Contagion {
    pub(crate) control: Run,
    pub(crate) pushed: Run,
    /// Nœuds honnêtes, hors la cible, dont l'HLC dépasse celui du témoin.
    pub(crate) touched: usize,
}

/// Même horloges, avec et sans un pair hostile qui envoie à un nœud honnête l'HLC le plus
/// avancé que le plafond accepte, avant `rounds` rondes d'échanges honnêtes.
pub(crate) fn contagion(
    nodes: usize,
    drift_ppm: u32,
    days: u32,
    cap_ms: u64,
    rounds: usize,
    seed: u64,
) -> Contagion {
    let mut rng = Rng::new(seed);
    let nows = draw_clocks(&mut rng, nodes, drift_ppm, days);
    let target = usize::try_from(
        rng.below(u64::try_from(nodes).expect("le nombre de nœuds tient sur 64 bits")),
    )
    .expect("un rang inférieur au nombre de nœuds tient dans usize");
    let control = run(&nows, cap_ms, rounds, None);
    let pushed = run(&nows, cap_ms, rounds, Some(target));
    let touched = pushed
        .states
        .iter()
        .zip(&control.states)
        .enumerate()
        .filter(|(i, (hostile, honest))| {
            *i != target && hostile.to_raw() >> 16 > honest.to_raw() >> 16
        })
        .count();
    Contagion {
        control,
        pushed,
        touched,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mx_core::DEFAULT_MAX_DRIFT_MS;

    const START: u64 = 1_700_000_000_000;

    fn two_nodes(gap_ms: u64) -> Exchange {
        let nows = [UnixMillis(START), UnixMillis(START + gap_ms)];
        exchange(&mut [Hlc::default(); 2], &nows, DEFAULT_MAX_DRIFT_MS)
    }

    #[test]
    fn a_gap_equal_to_the_cap_is_accepted_one_more_millisecond_is_rejected() {
        assert_eq!(
            two_nodes(5_000),
            Exchange {
                rejected_pairs: 0,
                senders_rejected: 0
            }
        );
        assert_eq!(
            two_nodes(5_001),
            Exchange {
                rejected_pairs: 1,
                senders_rejected: 1
            }
        );
    }

    #[test]
    fn clock_offset_follows_the_drift_linearly() {
        assert_eq!(clock_after(1, 20_000).0, START + 86_400_000 + 1_728);
        assert_eq!(clock_after(10, -20_000).0, START + 864_000_000 - 17_280);
        assert_eq!(clock_after(7, 0).0, START + 7 * 86_400_000);
    }

    #[test]
    fn drawn_drift_stays_within_the_maximum() {
        let mut rng = Rng::new(3);
        for now in draw_clocks(&mut rng, 500, 20, 10) {
            let offset = i64::try_from(now.0).unwrap() - START_MS - 10 * DAY_MS;
            assert!(offset.abs() <= 17_280, "{offset}");
        }
    }

    #[test]
    fn same_seed_gives_the_same_clocks_whatever_the_scale() {
        let a = draw_clocks(&mut Rng::new(9), 8, 20, 4);
        let b = draw_clocks(&mut Rng::new(9), 8, 20, 4);
        let wider = draw_clocks(&mut Rng::new(9), 8, 40, 4);
        assert_eq!(a, b);
        assert_ne!(a, wider);
    }

    #[test]
    fn one_day_at_20_ppm_never_rejects_an_honest_write() {
        // Écart maximal : 2 × 20 ppm × 1 jour = 3 456 ms < 5 000 ms.
        for seed in 0..300 {
            assert_eq!(
                partition(16, 20, 1, DEFAULT_MAX_DRIFT_MS, seed).rejected_pairs,
                0
            );
        }
    }

    #[test]
    fn ten_days_at_20_ppm_reject_some_honest_writes() {
        let rejected: usize = (0..300)
            .map(|seed| partition(16, 20, 10, DEFAULT_MAX_DRIFT_MS, seed).rejected_pairs)
            .sum();
        assert!(rejected > 0);
    }

    #[test]
    fn partition_is_deterministic() {
        let a = partition(16, 20, 6, DEFAULT_MAX_DRIFT_MS, 42);
        assert_eq!(a, partition(16, 20, 6, DEFAULT_MAX_DRIFT_MS, 42));
    }

    #[test]
    fn without_drift_a_hostile_push_reaches_every_honest_node_at_the_cap() {
        let c = contagion(16, 0, 0, DEFAULT_MAX_DRIFT_MS, 3, 5);
        assert_eq!(c.touched, 15);
        assert_eq!(c.pushed.max_lead_ms, DEFAULT_MAX_DRIFT_MS);
        assert_eq!(c.control.max_lead_ms, 0);
        assert_eq!(c.pushed.rejected_pairs, 0);
        assert_eq!(c.pushed.pairs, 3 * 16 * 15);
    }

    #[test]
    fn with_drift_a_hostile_push_causes_extra_rejections() {
        let (control, pushed) = (0..200).fold((0, 0), |(c, p), seed| {
            let run = contagion(16, 20, 5, DEFAULT_MAX_DRIFT_MS, 3, seed);
            (
                c + run.control.rejected_pairs,
                p + run.pushed.rejected_pairs,
            )
        });
        assert!(pushed > control, "{pushed} {control}");
    }
}
