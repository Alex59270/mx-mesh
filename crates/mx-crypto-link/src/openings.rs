//! Anti-rejeu du mode XChaCha20-Poly1305, par préfixe d'ouverture.

use alloc::vec::Vec;

use crate::window::Window;

/// Tiré au hasard par l'émetteur à l'ouverture de son lien.
pub(crate) type Prefix = [u8; 16];

/// Ouvertures du voisin dont la fenêtre entière est gardée, par clé.
const FULL_OPENINGS: usize = 4;

/// Ouvertures sorties dont seul le plus haut compteur est gardé, par clé. Au-delà de
/// [`FULL_OPENINGS`] plus ce nombre, une ouverture est oubliée et ses trames redeviennent
/// acceptables.
const LEFT_OPENINGS: usize = 64;

#[derive(Debug)]
struct Full {
    prefix: Prefix,
    window: Window,
}

#[derive(Debug)]
struct Left {
    prefix: Prefix,
    highest: u64,
}

/// Mémoire anti-rejeu d'une clé, allouée au besoin.
#[derive(Debug, Default)]
pub(crate) struct Openings {
    /// La moins récemment authentifiée en tête.
    full: Vec<Full>,
    /// La sortie la plus ancienne en tête.
    left: Vec<Left>,
}

impl Openings {
    /// Ne modifie rien : un préfixe n'entre que par [`Openings::record`].
    pub(crate) fn admits(&self, prefix: Prefix, counter: u64) -> bool {
        if let Some(full) = self.full.iter().find(|full| full.prefix == prefix) {
            return full.window.admits(counter);
        }
        self.left
            .iter()
            .find(|left| left.prefix == prefix)
            .is_none_or(|left| counter > left.highest)
    }

    /// Retient une trame authentifiée que [`Openings::admits`] a admise. Vrai si elle avance le
    /// plus haut compteur de son préfixe.
    pub(crate) fn record(&mut self, prefix: Prefix, counter: u64) -> bool {
        let mut window = self.take(prefix);
        let advances = window.highest().is_none_or(|highest| counter > highest);
        window.record(counter);
        if self.full.len() >= FULL_OPENINGS {
            let oldest = self.full.remove(0);
            self.leave(&oldest);
        }
        self.full.push(Full { prefix, window });
        advances
    }

    /// Retire la fenêtre de `prefix`, refaite de son plus haut compteur s'il était sorti, ou
    /// vide s'il est inconnu.
    fn take(&mut self, prefix: Prefix) -> Window {
        if let Some(at) = self.full.iter().position(|full| full.prefix == prefix) {
            return self.full.remove(at).window;
        }
        match self.left.iter().position(|left| left.prefix == prefix) {
            Some(at) => Window::seen_up_to(self.left.remove(at).highest),
            None => Window::default(),
        }
    }

    /// Ne garde d'une fenêtre sortie que son plus haut compteur.
    fn leave(&mut self, oldest: &Full) {
        let Some(highest) = oldest.window.highest() else {
            return;
        };
        if self.left.len() >= LEFT_OPENINGS {
            self.left.remove(0);
        }
        self.left.push(Left {
            prefix: oldest.prefix,
            highest,
        });
    }
}

#[cfg(test)]
mod tests {
    use alloc::collections::BTreeSet;
    use core::mem::size_of;

    use proptest::prelude::*;

    use super::*;

    fn prefix(number: u16) -> Prefix {
        let [a, b] = number.to_be_bytes();
        [a, b, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    }

    /// Admet puis retient ; vrai si la trame est admise.
    fn read(openings: &mut Openings, number: u16, counter: u64) -> bool {
        let admitted = openings.admits(prefix(number), counter);
        if admitted {
            openings.record(prefix(number), counter);
        }
        admitted
    }

    fn after(openings: impl IntoIterator<Item = u16>) -> Openings {
        let mut memory = Openings::default();
        for number in openings {
            assert!(read(&mut memory, number, 500), "{number}");
        }
        memory
    }

    #[test]
    fn a_frame_advances_its_prefix_when_its_counter_is_the_highest_yet() {
        let mut memory = Openings::default();
        assert!(memory.record(prefix(1), 5));
        assert!(!memory.record(prefix(1), 3));
        assert!(!memory.record(prefix(1), 5));
        assert!(memory.record(prefix(1), 6));
        assert!(memory.record(prefix(2), 0));
    }

    #[test]
    fn four_openings_keep_their_window() {
        let mut memory = after(0..4);
        for number in 0..4 {
            assert!(!read(&mut memory, number, 500), "{number}");
            assert!(read(&mut memory, number, 499), "{number}");
        }
    }

    #[test]
    fn the_fifth_opening_leaves_of_the_first_only_its_highest_counter() {
        let memory = after(0..5);
        for counter in [0, 499, 500] {
            assert!(!memory.admits(prefix(0), counter), "{counter}");
        }
        assert!(memory.admits(prefix(0), 501));
        assert!(memory.admits(prefix(1), 499));
    }

    #[test]
    fn an_opening_taken_back_refuses_its_highest_counter_and_all_below() {
        let mut memory = after(0..5);
        assert!(read(&mut memory, 0, 502));
        for counter in [0, 373, 374, 499, 500, 502] {
            assert!(!memory.admits(prefix(0), counter), "{counter}");
        }
        assert!(memory.admits(prefix(0), 501));
    }

    #[test]
    fn the_window_that_leaves_is_the_least_recently_authenticated() {
        let mut memory = after(0..4);
        assert!(read(&mut memory, 0, 501));
        assert!(read(&mut memory, 4, 500));
        assert!(memory.admits(prefix(0), 499));
        assert!(!memory.admits(prefix(1), 499));
    }

    #[test]
    fn the_68th_opening_is_still_remembered_and_the_69th_forgets_the_oldest() {
        let memory = after(0..68);
        assert!(!memory.admits(prefix(0), 500));
        let memory = after(0..69);
        assert!(memory.admits(prefix(0), 500));
        assert!(!memory.admits(prefix(1), 500));
    }

    #[test]
    fn the_memory_stays_at_4_windows_and_64_counters() {
        let memory = after(0..1_000);
        assert_eq!((memory.full.len(), memory.left.len()), (4, 64));
        assert!(memory.full.capacity() <= 4 && memory.left.capacity() <= 64);
        // Octets sur le tas, au pire, pour une clé.
        assert!(4 * size_of::<Full>() + 64 * size_of::<Left>() <= 1_792);
    }

    proptest! {
        /// Sous 68 ouvertures, comparée à un modèle qui garde tout : jamais deux fois la même
        /// trame, et une trame plus avancée que toutes celles de son préfixe est lue.
        #[test]
        fn under_68_openings_no_frame_is_read_twice(
            frames in prop::collection::vec((0u16..68, 0u64..300), 0..400),
        ) {
            let mut memory = Openings::default();
            let mut seen = BTreeSet::new();
            for (number, counter) in frames {
                let highest = seen
                    .range((number, 0)..=(number, u64::MAX))
                    .next_back()
                    .map(|&(_, highest)| highest);
                let admitted = read(&mut memory, number, counter);
                if seen.contains(&(number, counter)) {
                    prop_assert!(!admitted, "{number} {counter}");
                }
                if highest.is_none_or(|highest| counter > highest) {
                    prop_assert!(admitted, "{number} {counter}");
                }
                if admitted {
                    seen.insert((number, counter));
                }
            }
        }
    }
}
