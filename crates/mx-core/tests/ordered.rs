//! Les deux chemins de `mx_core::ordered`, celui de la cible et le compact, rendent ce que
//! rendent `collect` et les tris de `core`.

use std::collections::{BTreeMap, BTreeSet};

use mx_core::ordered::{self, compact};
use proptest::prelude::*;

/// De 0 à quelques milliers d'éléments, avec beaucoup d'égalités ou presque aucune.
fn lists() -> impl Strategy<Value = Vec<u16>> {
    prop_oneof![Just(8_u16), Just(512), Just(u16::MAX)]
        .prop_flat_map(|keys| prop::collection::vec(0..keys, 0..3000))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn a_set_holds_what_collecting_it_holds(items in lists()) {
        let expected: BTreeSet<u16> = items.iter().copied().collect();
        prop_assert_eq!(&ordered::set(items.clone()), &expected);
        prop_assert_eq!(compact::set(items), expected);
    }

    /// Chaque valeur est le rang de la paire : une clé répétée doit garder la dernière.
    #[test]
    fn a_map_keeps_the_last_value_of_a_repeated_key(keys in lists()) {
        let pairs: Vec<(u16, usize)> = keys.into_iter().zip(0..).collect();
        let expected: BTreeMap<u16, usize> = pairs.iter().copied().collect();
        prop_assert_eq!(&ordered::map(pairs.clone()), &expected);
        prop_assert_eq!(compact::map(pairs), expected);
    }

    #[test]
    fn a_list_comes_out_as_the_stable_sort_gives_it(mut items in lists()) {
        let mut expected = items.clone();
        expected.sort();
        let mut chosen = items.clone();
        ordered::sort(&mut chosen);
        prop_assert_eq!(&chosen, &expected);
        compact::sort(&mut items);
        prop_assert_eq!(items, expected);
    }

    /// Ni ce tri ni celui de `core` ne fixe l'ordre des clés égales : mêmes clés dans le même
    /// ordre, et aucun élément perdu ni doublé.
    #[test]
    fn a_list_sorted_by_key_has_the_same_keys_and_the_same_elements(keys in lists()) {
        let items: Vec<(u16, usize)> = keys.into_iter().zip(0..).collect();
        let mut expected = items.clone();
        expected.sort_unstable_by_key(|(key, _)| *key);
        let mut chosen = items.clone();
        ordered::sort_unstable_by_key(&mut chosen, |(key, _)| *key);
        prop_assert!(chosen.iter().map(|(key, _)| key).eq(expected.iter().map(|(key, _)| key)));
        let mut got = items;
        compact::sort_unstable_by_key(&mut got, |(key, _)| *key);
        prop_assert!(got.iter().map(|(key, _)| key).eq(expected.iter().map(|(key, _)| key)));
        got.sort_unstable();
        expected.sort_unstable();
        prop_assert_eq!(got, expected);
    }
}
