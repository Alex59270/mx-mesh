//! Tri par tas, au code machine bien plus petit que les tris de `core`. En place, sans
//! allocation, `O(n log n)` au pire quelle que soit la liste. Plus lent que ceux de `core`, surtout
//! sur une liste déjà triée.
//!
//! Il n'est pas stable : des éléments que la comparaison tient pour égaux sortent dans un ordre
//! quelconque, le même d'une cible à l'autre pour une même entrée.

use core::cmp::Ordering;

/// Trie en ordre croissant, sans garantir l'ordre des éléments égaux.
pub fn sort<T: Ord>(items: &mut [T]) {
    sort_by(items, T::cmp);
}

/// Trie selon `compare`, sans garantir l'ordre des éléments égaux.
pub fn sort_by<T>(items: &mut [T], mut compare: impl FnMut(&T, &T) -> Ordering) {
    for start in (0..items.len()).rev() {
        sift_down(items, start, &mut compare);
    }
    for end in (1..items.len()).rev() {
        items.swap(0, end);
        if let Some(heap) = items.get_mut(..end) {
            sift_down(heap, 0, &mut compare);
        }
    }
}

/// Descend l'élément de `node` jusqu'à ce qu'aucun de ses fils ne soit plus grand que lui.
fn sift_down<T>(heap: &mut [T], mut node: usize, compare: &mut impl FnMut(&T, &T) -> Ordering) {
    loop {
        let left = node.saturating_mul(2).saturating_add(1);
        let right = left.saturating_add(1);
        let Some(mut greatest) = heap.get(left) else {
            return;
        };
        let mut child = left;
        if let Some(other) = heap.get(right) {
            if compare(greatest, other).is_lt() {
                greatest = other;
                child = right;
            }
        }
        if !heap
            .get(node)
            .is_some_and(|parent| compare(parent, greatest).is_lt())
        {
            return;
        }
        heap.swap(node, child);
        node = child;
    }
}
