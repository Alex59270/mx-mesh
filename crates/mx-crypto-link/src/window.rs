//! Fenêtre anti-rejeu : époque retenue et compteurs déjà vus.

use core::cmp::Ordering;

use crate::epoch::Epoch;

/// Compteurs admis en arrière du plus grand déjà vu, lui compris.
pub(crate) const WINDOW: u32 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stale {
    OldEpoch,
    /// Compteur déjà vu, ou trop loin derrière le plus grand pour qu'on le sache.
    Replayed,
}

#[derive(Debug, Default)]
pub(crate) struct Replay {
    /// Époque retenue et plus grand compteur vu ; `None` avant la première trame.
    latest: Option<(Epoch, u32)>,
    /// Bit `n` : le compteur `plus grand - n` a été vu.
    seen: u128,
}

impl Replay {
    /// Ne modifie rien : une trame n'avance la fenêtre que par [`Replay::record`].
    pub(crate) fn check(&self, epoch: Epoch, counter: u32) -> Result<(), Stale> {
        let Some((retained, highest)) = self.latest else {
            return Ok(());
        };
        match epoch.cmp(&retained) {
            Ordering::Less => return Err(Stale::OldEpoch),
            Ordering::Greater => return Ok(()),
            Ordering::Equal => {}
        }
        match highest.checked_sub(counter) {
            Some(behind) if behind >= WINDOW || self.seen & bit(behind) != 0 => {
                Err(Stale::Replayed)
            }
            _ => Ok(()),
        }
    }

    /// Retient une trame authentifiée que [`Replay::check`] a admise.
    pub(crate) fn record(&mut self, epoch: Epoch, counter: u32) {
        match self.latest {
            Some((retained, highest)) if retained == epoch => match counter.checked_sub(highest) {
                Some(ahead) => {
                    self.seen = self.seen.checked_shl(ahead).unwrap_or(0) | bit(0);
                    self.latest = Some((epoch, counter));
                }
                None => self.seen |= bit(highest.saturating_sub(counter)),
            },
            _ => {
                self.seen = bit(0);
                self.latest = Some((epoch, counter));
            }
        }
    }
}

/// Le bit du compteur situé `behind` rangs derrière le plus grand ; aucun au-delà de la fenêtre.
fn bit(behind: u32) -> u128 {
    1u128.checked_shl(behind).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use alloc::collections::BTreeSet;

    use proptest::prelude::*;

    use super::*;

    fn seen(frames: &[(u32, u32)]) -> Replay {
        let mut replay = Replay::default();
        for &(epoch, counter) in frames {
            replay.record(Epoch(epoch), counter);
        }
        replay
    }

    #[test]
    fn a_first_frame_is_admitted_whatever_its_position() {
        for (epoch, counter) in [(0, 0), (7, 1_000), (u32::MAX, u32::MAX)] {
            assert_eq!(Replay::default().check(Epoch(epoch), counter), Ok(()));
        }
    }

    #[test]
    fn a_frame_seen_twice_is_a_replay() {
        let replay = seen(&[(1, 0), (1, 5), (1, 3)]);
        for counter in [0, 5, 3] {
            assert_eq!(replay.check(Epoch(1), counter), Err(Stale::Replayed));
        }
        for counter in [1, 2, 4, 6] {
            assert_eq!(replay.check(Epoch(1), counter), Ok(()));
        }
    }

    #[test]
    fn recording_a_frame_again_changes_nothing() {
        let replay = seen(&[(1, 9), (1, 9), (1, 4), (1, 4)]);
        for counter in [9, 4] {
            assert_eq!(replay.check(Epoch(1), counter), Err(Stale::Replayed));
        }
    }

    #[test]
    fn a_gap_of_127_is_admitted_and_a_gap_of_128_refused() {
        let replay = seen(&[(1, 1_000)]);
        assert_eq!(replay.check(Epoch(1), 1_000 - 127), Ok(()));
        assert_eq!(replay.check(Epoch(1), 1_000 - 128), Err(Stale::Replayed));
    }

    #[test]
    fn after_a_jump_forward_the_earlier_counter_stays_refused() {
        for jump in [127, 128, 129, 1_000] {
            let replay = seen(&[(1, 500), (1, 500 + jump)]);
            assert_eq!(replay.check(Epoch(1), 500 + jump), Err(Stale::Replayed));
            assert_eq!(replay.check(Epoch(1), 500 + jump - 1), Ok(()));
            assert_eq!(replay.check(Epoch(1), 500), Err(Stale::Replayed));
        }
    }

    #[test]
    fn a_later_epoch_starts_a_new_window_and_closes_the_earlier_ones() {
        let replay = seen(&[(3, 900), (4, 2)]);
        assert_eq!(replay.check(Epoch(3), 901), Err(Stale::OldEpoch));
        assert_eq!(replay.check(Epoch(4), 2), Err(Stale::Replayed));
        assert_eq!(replay.check(Epoch(4), 0), Ok(()));
        assert_eq!(replay.check(Epoch(5), 2), Ok(()));
    }

    proptest! {
        /// Comparée à un modèle qui garde tous les compteurs vus.
        #[test]
        fn a_counter_is_admitted_once_and_only_inside_the_window(
            counters in prop::collection::vec(0u32..600, 0..200),
        ) {
            let mut replay = Replay::default();
            let mut model = BTreeSet::new();
            for counter in counters {
                let inside = model
                    .last()
                    .is_none_or(|&highest: &u32| highest.saturating_sub(counter) < WINDOW);
                let expected = inside && !model.contains(&counter);
                prop_assert_eq!(replay.check(Epoch(1), counter).is_ok(), expected);
                if expected {
                    replay.record(Epoch(1), counter);
                    model.insert(counter);
                }
            }
        }
    }
}
