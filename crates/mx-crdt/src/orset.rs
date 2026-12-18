use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use mx_core::{Hlc, OpId, Value};

use crate::causal::reached;
use crate::size;
use crate::{Causality, Entry, Mutation, StateError};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Slot {
    adds: BTreeMap<OpId, Hlc>,
    removes: BTreeMap<OpId, Hlc>,
}

/// OR-set à ajout gagnant : par élément, les ajouts qu'aucun ajout ni aucune suppression ne
/// descend, et les suppressions qu'aucune suppression ne descend. Une suppression garde sa
/// trace pour effacer l'ajout d'un réplica en retard.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct OrSet {
    slots: BTreeMap<Vec<u8>, Slot>,
}

impl OrSet {
    pub(crate) fn snapshot(&self) -> Option<(Hlc, Vec<u8>)> {
        let newest = self
            .slots
            .values()
            .flat_map(|slot| slot.adds.values().chain(slot.removes.values()))
            .max()?;
        let live = self
            .slots
            .iter()
            .filter(|(_, slot)| !slot.adds.is_empty())
            .map(|(element, _)| Value::Bytes(element.clone()))
            .collect();
        Some((*newest, Value::Array(live).encode().ok()?))
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        size::total(self.slots.iter().map(|(element, slot)| {
            let traces = slot.adds.len().saturating_add(slot.removes.len());
            size::total([
                element.len(),
                traces.saturating_mul(size::ID.saturating_add(size::HLC)),
            ])
        }))
    }

    /// Intègre une opération nouvelle du journal : aucune opération déjà intégrée n'en descend,
    /// et chacune n'est intégrée qu'une fois.
    pub(crate) fn apply<C: Causality>(
        &mut self,
        entry: &Entry<'_>,
        dag: &C,
    ) -> Result<(), StateError<C::Error>> {
        let (element, removing) = match Mutation::decode(entry.payload)? {
            Mutation::Add(element) => (element, false),
            Mutation::Remove(element) => (element, true),
            _ => return Ok(()),
        };
        let slot = self.slots.entry(element).or_default();
        for covered in
            reached(dag, entry.parents, &keys(&slot.adds)).map_err(StateError::Causality)?
        {
            slot.adds.remove(&covered);
        }
        if removing {
            for covered in
                reached(dag, entry.parents, &keys(&slot.removes)).map_err(StateError::Causality)?
            {
                slot.removes.remove(&covered);
            }
            slot.removes.insert(entry.id, entry.hlc);
        } else {
            slot.adds.insert(entry.id, entry.hlc);
        }
        Ok(())
    }

    pub(crate) fn merge<C: Causality>(
        &mut self,
        other: &Self,
        dag: &C,
    ) -> Result<(), StateError<C::Error>> {
        for (element, theirs) in &other.slots {
            let slot = self.slots.entry(element.clone()).or_default();
            slot.adds.extend(&theirs.adds);
            slot.removes.extend(&theirs.removes);
        }
        self.prune(dag)
    }

    pub(crate) fn from_entries<'a, C: Causality>(
        entries: impl IntoIterator<Item = Entry<'a>>,
        dag: &C,
    ) -> Result<Self, StateError<C::Error>> {
        let mut set = Self::default();
        for entry in entries {
            match Mutation::decode(entry.payload)? {
                Mutation::Add(element) => {
                    set.slots
                        .entry(element)
                        .or_default()
                        .adds
                        .insert(entry.id, entry.hlc);
                }
                Mutation::Remove(element) => {
                    set.slots
                        .entry(element)
                        .or_default()
                        .removes
                        .insert(entry.id, entry.hlc);
                }
                _ => {}
            }
        }
        set.prune(dag)?;
        Ok(set)
    }

    fn prune<C: Causality>(&mut self, dag: &C) -> Result<(), StateError<C::Error>> {
        for slot in self.slots.values_mut() {
            let (adds, removes) = (keys(&slot.adds), keys(&slot.removes));
            let mut covered_adds = BTreeSet::new();
            let mut covered_removes = BTreeSet::new();
            for id in adds.iter().chain(&removes) {
                let parents = dag
                    .parents(id)
                    .map_err(StateError::Causality)?
                    .unwrap_or_default();
                covered_adds.extend(reached(dag, &parents, &adds).map_err(StateError::Causality)?);
                if removes.contains(id) {
                    covered_removes
                        .extend(reached(dag, &parents, &removes).map_err(StateError::Causality)?);
                }
            }
            slot.adds.retain(|id, _| !covered_adds.contains(id));
            slot.removes.retain(|id, _| !covered_removes.contains(id));
        }
        Ok(())
    }
}

fn keys(held: &BTreeMap<OpId, Hlc>) -> BTreeSet<OpId> {
    held.keys().copied().collect()
}
