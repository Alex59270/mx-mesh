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

/// La fenêtre des compteurs d'une même clé.
#[derive(Debug, Default)]
pub(crate) struct Window {
    /// Plus grand compteur vu ; `None` avant le premier.
    highest: Option<u64>,
    /// Bit `n` : le compteur `plus grand - n` a été vu.
    seen: u128,
}

impl Window {
    /// Comme si tous les compteurs jusqu'à `highest` compris avaient été vus.
    pub(crate) fn seen_up_to(highest: u64) -> Self {
        Self {
            highest: Some(highest),
            seen: u128::MAX,
        }
    }

    /// Plus grand compteur vu ; `None` avant le premier.
    pub(crate) fn highest(&self) -> Option<u64> {
        self.highest
    }

    /// Faux pour un compteur déjà vu, ou trop loin derrière le plus grand pour qu'on le sache.
    pub(crate) fn admits(&self, counter: u64) -> bool {
        let behind = self
            .highest
            .and_then(|highest| highest.checked_sub(counter));
        behind.is_none_or(|behind| behind < u64::from(WINDOW) && self.seen & bit(behind) == 0)
    }

    /// Retient le compteur d'une trame authentifiée que [`Window::admits`] a admis.
    pub(crate) fn record(&mut self, counter: u64) {
        let highest = self.highest.unwrap_or(counter);
        match counter.checked_sub(highest) {
            Some(ahead) => {
                let kept = u32::try_from(ahead)
                    .ok()
                    .and_then(|ahead| self.seen.checked_shl(ahead));
                self.seen = kept.unwrap_or(0) | bit(0);
                self.highest = Some(counter);
            }
            None => self.seen |= bit(highest.saturating_sub(counter)),
        }
    }
}

/// La fenêtre du mode `aead_psk` : une époque postérieure repart d'une fenêtre vide.
#[derive(Debug, Default)]
pub(crate) struct Replay {
    /// Époque retenue ; `None` avant la première trame.
    epoch: Option<Epoch>,
    window: Window,
}

impl Replay {
    /// Ne modifie rien : une trame n'avance la fenêtre que par [`Replay::record`].
    pub(crate) fn check(&self, epoch: Epoch, counter: u32) -> Result<(), Stale> {
        match self.epoch.map(|retained| epoch.cmp(&retained)) {
            Some(Ordering::Less) => Err(Stale::OldEpoch),
            Some(Ordering::Equal) if !self.window.admits(counter.into()) => Err(Stale::Replayed),
            _ => Ok(()),
        }
    }

    /// Retient une trame authentifiée que [`Replay::check`] a admise.
    pub(crate) fn record(&mut self, epoch: Epoch, counter: u32) {
        if self.epoch != Some(epoch) {
            self.epoch = Some(epoch);
            self.window = Window::default();
        }
        self.window.record(counter.into());
    }
}

/// Le bit du compteur situé `behind` rangs derrière le plus grand ; aucun au-delà de la fenêtre.
fn bit(behind: u64) -> u128 {
    u32::try_from(behind)
        .ok()
        .and_then(|behind| 1u128.checked_shl(behind))
        .unwrap_or(0)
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

    #[test]
    fn a_jump_of_about_two_to_the_32_marks_no_counter_that_was_not_seen() {
        for jump in [(1_u64 << 32) - 1, 1 << 32, (1 << 32) + 1, u64::MAX - 500] {
            let mut window = Window::default();
            for counter in [497, 499, 500, 500 + jump] {
                window.record(counter);
            }
            assert!(!window.admits(500), "{jump}");
            assert!(!window.admits(500 + jump), "{jump}");
            for behind in [1, 2, 3, 127] {
                assert!(window.admits(500 + jump - behind), "{jump} {behind}");
            }
        }
    }

    #[test]
    fn the_u64_window_admits_a_gap_of_127_and_refuses_a_gap_of_128() {
        let highest = u64::MAX - 1;
        let mut window = Window::default();
        assert!(window.admits(highest));
        window.record(highest);
        assert!(window.admits(highest - 127));
        assert!(!window.admits(highest - 128));
        window.record(highest - 127);
        assert!(!window.admits(highest - 127));
        assert!(window.admits(highest - 126));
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

        /// De même sur 64 bits, avec des sauts qu'une conversion sur 32 bits confondrait.
        #[test]
        fn a_u64_counter_is_admitted_once_and_only_inside_the_window(
            counters in prop::collection::vec((0u64..4, 0u64..300), 0..200),
        ) {
            let mut window = Window::default();
            let mut model = BTreeSet::new();
            for (turns, low) in counters {
                let counter = (turns << 32) + low;
                let inside = model
                    .last()
                    .is_none_or(|&highest: &u64| highest.saturating_sub(counter) < 128);
                let expected = inside && !model.contains(&counter);
                prop_assert_eq!(window.admits(counter), expected);
                if expected {
                    window.record(counter);
                    model.insert(counter);
                }
            }
        }
    }
}
