//! Données par lien dans un seul tableau trié.

use crate::engine::LinkId;
use alloc::vec::Vec;

/// Table par lien, parcourue dans l'ordre croissant des [`LinkId`], comme une `BTreeMap`.
/// Un retrait ne réalloue pas.
#[derive(Debug)]
pub(crate) struct LinkTable<V>(Vec<(LinkId, V)>);

impl<V> Default for LinkTable<V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<V> LinkTable<V> {
    fn find(&self, link: LinkId) -> Result<usize, usize> {
        self.0.binary_search_by_key(&link, |&(at, _)| at)
    }

    pub(crate) fn get(&self, link: &LinkId) -> Option<&V> {
        let at = self.find(*link).ok()?;
        self.0.get(at).map(|(_, value)| value)
    }

    pub(crate) fn get_mut(&mut self, link: &LinkId) -> Option<&mut V> {
        let at = self.find(*link).ok()?;
        self.0.get_mut(at).map(|(_, value)| value)
    }

    pub(crate) fn contains_key(&self, link: &LinkId) -> bool {
        self.find(*link).is_ok()
    }

    pub(crate) fn insert(&mut self, link: LinkId, value: V) -> Option<V> {
        match self.find(link) {
            Ok(at) => self
                .0
                .get_mut(at)
                .map(|(_, old)| core::mem::replace(old, value)),
            Err(at) => {
                self.0.insert(at, (link, value));
                None
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&LinkId, &V)> {
        self.0.iter().map(|(link, value)| (link, value))
    }

    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = (&LinkId, &mut V)> {
        self.0.iter_mut().map(|(link, value)| (&*link, value))
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &LinkId> {
        self.0.iter().map(|(link, _)| link)
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &V> {
        self.0.iter().map(|(_, value)| value)
    }

    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.0.iter_mut().map(|(_, value)| value)
    }

    /// Applique `change` à la valeur de `link`, créée par `initial` si elle manque. Prend la place
    /// d'`entry`, dont la référence rendue demanderait ici un accès indexé.
    pub(crate) fn update_or_insert_with<R>(
        &mut self,
        link: LinkId,
        initial: impl FnOnce() -> V,
        change: impl FnOnce(&mut V) -> R,
    ) -> R {
        match self.get_mut(&link) {
            Some(value) => change(value),
            None => {
                let mut value = initial();
                let result = change(&mut value);
                self.insert(link, value);
                result
            }
        }
    }

    pub(crate) fn remove(&mut self, link: &LinkId) -> Option<V> {
        let at = self.find(*link).ok()?;
        Some(self.0.remove(at).1)
    }
}

impl<V> IntoIterator for LinkTable<V> {
    type Item = (LinkId, V);
    type IntoIter = alloc::vec::IntoIter<(LinkId, V)>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::LinkTable;
    use crate::engine::LinkId;
    use alloc::collections::BTreeMap;
    use alloc::vec::Vec;
    use proptest::prelude::*;

    #[derive(Debug, Clone)]
    enum Step {
        Insert(u32, u16),
        Remove(u32),
        Change(u32, u16),
        Accumulate(u32, u16, u16),
        BumpEach(u16),
        BumpValues(u16),
        Clear,
    }

    /// Peu d'identifiants, pour que les pas se rencontrent, et les deux bornes.
    fn link() -> impl Strategy<Value = u32> {
        prop_oneof![0..6_u32, Just(u32::MAX - 1), Just(u32::MAX)]
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            (link(), any::<u16>()).prop_map(|(l, v)| Step::Insert(l, v)),
            link().prop_map(Step::Remove),
            (link(), any::<u16>()).prop_map(|(l, v)| Step::Change(l, v)),
            (link(), any::<u16>(), any::<u16>()).prop_map(|(l, i, v)| Step::Accumulate(l, i, v)),
            any::<u16>().prop_map(Step::BumpEach),
            any::<u16>().prop_map(Step::BumpValues),
            Just(Step::Clear),
        ]
    }

    proptest! {
        #[test]
        fn behaves_like_a_btree_map(steps in proptest::collection::vec(step(), 0..64)) {
            let mut table = LinkTable::<u16>::default();
            let mut model = BTreeMap::<LinkId, u16>::new();
            for step in steps {
                let at = match step {
                    Step::Insert(l, v) => {
                        let at = LinkId(l);
                        prop_assert_eq!(table.insert(at, v), model.insert(at, v));
                        at
                    }
                    Step::Remove(l) => {
                        let at = LinkId(l);
                        prop_assert_eq!(table.remove(&at), model.remove(&at));
                        at
                    }
                    Step::Change(l, v) => {
                        let at = LinkId(l);
                        let found = table.get_mut(&at).map(|x| core::mem::replace(x, v));
                        let expected = model.get_mut(&at).map(|x| core::mem::replace(x, v));
                        prop_assert_eq!(found, expected);
                        at
                    }
                    Step::Accumulate(l, initial, v) => {
                        let at = LinkId(l);
                        let add = |x: &mut u16| {
                            *x = x.wrapping_add(v);
                            *x
                        };
                        let result = table.update_or_insert_with(at, || initial, add);
                        prop_assert_eq!(result, add(model.entry(at).or_insert(initial)));
                        at
                    }
                    Step::BumpEach(v) => {
                        let seen: Vec<LinkId> = table
                            .iter_mut()
                            .map(|(l, x)| {
                                *x = x.wrapping_add(v);
                                *l
                            })
                            .collect();
                        prop_assert!(seen.iter().eq(model.keys()));
                        model.values_mut().for_each(|x| *x = x.wrapping_add(v));
                        LinkId(0)
                    }
                    Step::BumpValues(v) => {
                        table.values_mut().for_each(|x| *x = x.wrapping_mul(v));
                        model.values_mut().for_each(|x| *x = x.wrapping_mul(v));
                        LinkId(0)
                    }
                    Step::Clear => {
                        table.clear();
                        model.clear();
                        LinkId(0)
                    }
                };
                prop_assert!(table.iter().eq(model.iter()));
                prop_assert!(table.keys().eq(model.keys()));
                prop_assert!(table.values().eq(model.values()));
                prop_assert_eq!(table.is_empty(), model.is_empty());
                prop_assert_eq!(table.get(&at), model.get(&at));
                prop_assert_eq!(table.contains_key(&at), model.contains_key(&at));
                for l in [0, 3, 7, u32::MAX] {
                    let other = LinkId(l);
                    prop_assert_eq!(table.get(&other), model.get(&other));
                    prop_assert_eq!(table.contains_key(&other), model.contains_key(&other));
                }
            }
            prop_assert!(table.into_iter().eq(model.into_iter()));
        }
    }

    #[test]
    fn removing_and_clearing_keep_the_block() {
        let mut table = LinkTable::default();
        for l in 0..24 {
            table.insert(LinkId(l), l);
        }
        let block = (table.0.as_ptr(), table.0.capacity());
        for l in 0..23 {
            assert_eq!(table.remove(&LinkId(l)), Some(l));
        }
        assert_eq!((table.0.as_ptr(), table.0.capacity()), block);
        table.clear();
        assert_eq!((table.0.as_ptr(), table.0.capacity()), block);
    }
}
