//! Le chemin compact de `mx_core::ordered` rend ce que rendent `collect` et les tris de `core`.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use mx_core::ordered::compact;
use proptest::prelude::*;

/// Comparé sur `key` seule : deux éléments égaux restent distinguables par `mark`.
#[derive(Clone, Copy, Debug)]
struct Marked {
    key: u16,
    mark: u16,
}

impl PartialEq for Marked {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
impl Eq for Marked {}
impl PartialOrd for Marked {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Marked {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key.cmp(&other.key)
    }
}

fn marks<'a>(items: impl IntoIterator<Item = &'a Marked>) -> Vec<(u16, u16)> {
    items
        .into_iter()
        .map(|item| (item.key, item.mark))
        .collect()
}

/// De 0 à quelques milliers d'éléments, avec beaucoup d'égalités ou presque aucune.
fn lists() -> impl Strategy<Value = Vec<Marked>> {
    prop_oneof![Just(8_u16), Just(512), Just(u16::MAX)].prop_flat_map(|keys| {
        prop::collection::vec((0..keys, any::<u16>()), 0..3000).prop_map(|pairs| {
            pairs
                .into_iter()
                .map(|(key, mark)| Marked { key, mark })
                .collect()
        })
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn a_set_keeps_the_same_duplicate(items in lists()) {
        let expected: BTreeSet<Marked> = items.iter().copied().collect();
        let got = compact::set(items);
        prop_assert_eq!(marks(&got), marks(&expected));
    }

    #[test]
    fn a_map_keeps_the_same_key_and_value(items in lists()) {
        let pairs: Vec<(Marked, usize)> = items.into_iter().zip(0..).collect();
        let expected: BTreeMap<Marked, usize> = pairs.iter().copied().collect();
        let got = compact::map(pairs);
        prop_assert_eq!(marks(got.keys()), marks(expected.keys()));
        prop_assert!(got.values().eq(expected.values()));
    }

    #[test]
    fn a_list_of_identical_equals_comes_out_as_the_stable_sort_gives_it(items in lists()) {
        let mut expected: Vec<u16> = items.iter().map(|item| item.key).collect();
        let mut got = expected.clone();
        expected.sort();
        compact::sort(&mut got);
        prop_assert_eq!(got, expected);
    }

    /// Ni ce tri ni celui de `core` ne fixe l'ordre des clés égales : mêmes clés dans le même
    /// ordre, et aucun élément perdu ni doublé.
    #[test]
    fn a_list_sorted_by_key_has_the_same_keys_and_the_same_elements(items in lists()) {
        let mut expected = items.clone();
        expected.sort_unstable_by_key(|item| item.key);
        let mut got = items;
        compact::sort_unstable_by_key(&mut got, |item| item.key);
        let (mut got, mut expected) = (marks(&got), marks(&expected));
        prop_assert!(got.iter().map(|pair| pair.0).eq(expected.iter().map(|pair| pair.0)));
        got.sort_unstable();
        expected.sort_unstable();
        prop_assert_eq!(got, expected);
    }
}
