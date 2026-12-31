//! Ensembles, tables et listes triées, par les tris de `core` sur un système et par un chemin au
//! code machine bien plus petit sur une cible sans système (`target_os = "none"`). Le chemin
//! compact est nettement plus lent sur de grandes listes, et ses arbres peuvent occuper plus de
//! mémoire que ceux de `collect`.
//!
//! Les deux chemins ne rendent la même chose que si des éléments ou des clés égaux sont
//! identiques : ne rien passer ici dont `Eq` ignore une partie du contenu.

#[cfg(target_os = "none")]
pub use compact::{map, set, sort, sort_unstable_by_key};
#[cfg(not(target_os = "none"))]
pub use standard::{map, set, sort, sort_unstable_by_key};

/// Le chemin compact, compilé sur toutes les cibles pour être comparé à l'autre.
pub mod compact {
    use alloc::collections::{BTreeMap, BTreeSet};

    /// L'ensemble que rend `collect`.
    pub fn set<T: Ord>(items: impl IntoIterator<Item = T>) -> BTreeSet<T> {
        let mut set = BTreeSet::new();
        set.extend(items);
        set
    }

    /// La table que rend `collect` : d'une clé répétée, la dernière valeur reste.
    pub fn map<K: Ord, V>(pairs: impl IntoIterator<Item = (K, V)>) -> BTreeMap<K, V> {
        let mut map = BTreeMap::new();
        map.extend(pairs);
        map
    }

    /// Trie en ordre croissant.
    pub fn sort<T: Ord>(items: &mut [T]) {
        crate::sort::sort(items);
    }

    /// Trie selon la clé, sans garantir l'ordre des éléments de même clé.
    pub fn sort_unstable_by_key<T, K: Ord>(items: &mut [T], mut key: impl FnMut(&T) -> K) {
        crate::sort::sort_by(items, |left, right| key(left).cmp(&key(right)));
    }
}

#[cfg(not(target_os = "none"))]
mod standard {
    use alloc::collections::{BTreeMap, BTreeSet};

    pub fn set<T: Ord>(items: impl IntoIterator<Item = T>) -> BTreeSet<T> {
        items.into_iter().collect()
    }

    pub fn map<K: Ord, V>(pairs: impl IntoIterator<Item = (K, V)>) -> BTreeMap<K, V> {
        pairs.into_iter().collect()
    }

    pub fn sort<T: Ord>(items: &mut [T]) {
        items.sort();
    }

    pub fn sort_unstable_by_key<T, K: Ord>(items: &mut [T], key: impl FnMut(&T) -> K) {
        items.sort_unstable_by_key(key);
    }
}
