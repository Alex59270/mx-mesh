//! `mx_core::sort` rend ce que rend le tri de `core`.

use mx_core::sort::{sort, sort_by};
use proptest::prelude::*;

/// Toutes les listes de 0 à 7 valeurs prises parmi 3 : vide, triées, inversées et doublons compris.
#[test]
fn every_short_list_with_duplicates_is_sorted_like_core() {
    for len in 0..=7_u32 {
        for code in 0..3_u32.pow(len) {
            let items: Vec<u32> = (0..len).map(|at| code / 3_u32.pow(at) % 3).collect();
            let mut expected = items.clone();
            expected.sort_unstable();
            let mut sorted = items.clone();
            sort(&mut sorted);
            assert_eq!(sorted, expected, "liste {items:?}");
        }
    }
}

proptest! {
    #[test]
    fn long_lists_are_sorted_like_core(mut items in prop::collection::vec(any::<u16>(), 0..600)) {
        let mut expected = items.clone();
        expected.sort_unstable();
        sort(&mut items);
        prop_assert_eq!(&items, &expected);
        // Entrée déjà triée, puis inversée.
        sort(&mut items);
        prop_assert_eq!(&items, &expected);
        items.reverse();
        sort(&mut items);
        prop_assert_eq!(&items, &expected);
    }

    #[test]
    fn a_reversed_comparison_sorts_in_reverse(mut items in prop::collection::vec(0_u8..16, 0..100)) {
        let mut expected = items.clone();
        expected.sort_unstable_by(|left, right| right.cmp(left));
        sort_by(&mut items, |left, right| right.cmp(left));
        prop_assert_eq!(items, expected);
    }
}

/// La longueur d'une liste peut être choisie par un pair : au plus `2 n log2 n` comparaisons.
#[test]
fn the_comparison_count_stays_n_log_n_on_adverse_lists() {
    const LOG: u32 = 12;
    let len = 1_u32 << LOG;
    let shapes: [(&str, Vec<u32>); 4] = [
        ("triée", (0..len).collect()),
        ("inversée", (0..len).rev().collect()),
        ("égaux", vec![7; 1 << LOG]),
        (
            "mêlée",
            (0..len).map(|at| at.wrapping_mul(2_654_435_761)).collect(),
        ),
    ];
    for (shape, mut items) in shapes {
        let mut comparisons = 0_u32;
        sort_by(&mut items, |left, right| {
            comparisons += 1;
            left.cmp(right)
        });
        assert!(
            comparisons <= 2 * len * LOG,
            "liste {shape} : {comparisons} comparaisons"
        );
    }
}
