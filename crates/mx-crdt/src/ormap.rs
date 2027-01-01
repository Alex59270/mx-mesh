use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::ops::Bound;

use mx_core::{Hlc, OpId, PublicKey, Value};

use crate::causal::{ancestors_of, prune_traces, reached};
use crate::size;
use crate::{Causality, Entry, Mutation, StateError};

/// Type des valeurs d'une OR-map, fixé par le nom de l'entité.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Values {
    Register,
    Set,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Write {
    hlc: Hlc,
    author: PublicKey,
    value: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Cell {
    adds: BTreeMap<OpId, Write>,
    removes: BTreeMap<OpId, Hlc>,
}

/// `(clé, None)` : la valeur registre de la clé, ou ses retraits ; `(clé, Some(élément))` : un
/// élément de la valeur OR-set de la clé.
type Slot = (Vec<u8>, Option<Vec<u8>>);

enum Act {
    Add(Vec<u8>),
    Remove,
}

/// OR-map à ajout gagnant. Chaque case garde les ajouts qu'aucun ajout ni aucun retrait ne
/// descend, et les retraits qu'aucun retrait ne descend. Un retrait de clé efface aussi les
/// éléments de la clé qu'il descend. Une case sans ajout ni retrait sort de l'état.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OrMap {
    values: Values,
    cells: BTreeMap<Slot, Cell>,
}

impl OrMap {
    pub(crate) fn new(values: Values) -> Self {
        Self {
            values,
            cells: BTreeMap::new(),
        }
    }

    pub(crate) fn values(&self) -> Values {
        self.values
    }

    pub(crate) fn snapshot(&self) -> Option<(Hlc, Vec<u8>)> {
        let newest = self
            .cells
            .values()
            .flat_map(|cell| {
                cell.adds
                    .values()
                    .map(|write| &write.hlc)
                    .chain(cell.removes.values())
            })
            .max()?;
        let mut live: BTreeMap<&[u8], Vec<Value>> = BTreeMap::new();
        for ((key, element), cell) in &self.cells {
            let Some(winner) = cell.winner() else {
                continue;
            };
            let item = Value::Bytes(element.clone().unwrap_or_else(|| winner.to_vec()));
            live.entry(key.as_slice()).or_default().push(item);
        }
        let entries = live
            .into_iter()
            .map(|(key, mut items)| {
                let held = match self.values {
                    Values::Register => items.pop(),
                    Values::Set => Some(Value::Array(items)),
                };
                Value::Array(
                    [Some(Value::Bytes(key.to_vec())), held]
                        .into_iter()
                        .flatten()
                        .collect(),
                )
            })
            .collect();
        Some((*newest, Value::Array(entries).encode().ok()?))
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        size::total(self.cells.iter().map(|((key, element), cell)| {
            let adds = cell
                .adds
                .values()
                .map(|write| size::total([size::ID, size::HLC, size::AUTHOR, write.value.len()]));
            let removes = cell
                .removes
                .len()
                .saturating_mul(size::ID.saturating_add(size::HLC));
            size::total([
                key.len(),
                element.as_ref().map_or(0, Vec::len),
                size::total(adds),
                removes,
            ])
        }))
    }

    fn action(&self, mutation: Mutation) -> Option<(Slot, Act)> {
        match (self.values, mutation) {
            (Values::Register, Mutation::Put { key, value }) => {
                Some(((key, None), Act::Add(value)))
            }
            (Values::Set, Mutation::AddTo { key, element }) => {
                Some(((key, Some(element)), Act::Add(Vec::new())))
            }
            (Values::Set, Mutation::DropFrom { key, element }) => {
                Some(((key, Some(element)), Act::Remove))
            }
            (_, Mutation::RemoveKey { key }) => Some(((key, None), Act::Remove)),
            _ => None,
        }
    }

    /// Intègre une opération nouvelle du journal : aucune opération déjà intégrée n'en descend,
    /// et chacune n'est intégrée qu'une fois.
    pub(crate) fn apply<C: Causality>(
        &mut self,
        entry: &Entry<'_>,
        dag: &C,
    ) -> Result<(), StateError<C::Error>> {
        let Some(((key, element), act)) = self.action(Mutation::decode(entry.payload)?) else {
            return Ok(());
        };
        let removing_key = element.is_none() && matches!(act, Act::Remove);
        let cell = self.cells.entry((key.clone(), element)).or_default();
        cell.cover_adds(entry.parents, dag)?;
        match act {
            Act::Add(value) => {
                cell.adds.insert(
                    entry.id,
                    Write {
                        hlc: entry.hlc,
                        author: entry.author,
                        value,
                    },
                );
            }
            Act::Remove => {
                let covered = reached(dag, entry.parents, &keys(&cell.removes))
                    .map_err(StateError::Causality)?;
                cell.removes.retain(|id, _| !covered.contains(id));
                cell.removes.insert(entry.id, entry.hlc);
            }
        }
        if removing_key && self.values == Values::Set {
            let from = (Bound::Excluded((key.clone(), None)), Bound::Unbounded);
            let mut emptied = Vec::new();
            for (slot, cell) in self.cells.range_mut(from) {
                if slot.0 != key {
                    break;
                }
                cell.cover_adds(entry.parents, dag)?;
                if cell.is_empty() {
                    emptied.push(slot.clone());
                }
            }
            for slot in emptied {
                self.cells.remove(&slot);
            }
        }
        Ok(())
    }

    pub(crate) fn merge<C: Causality>(
        &mut self,
        other: &Self,
        dag: &C,
    ) -> Result<(), StateError<C::Error>> {
        if self.values != other.values {
            return Err(StateError::KindMismatch);
        }
        for (slot, theirs) in &other.cells {
            let cell = self.cells.entry(slot.clone()).or_default();
            for (id, write) in &theirs.adds {
                cell.adds.entry(*id).or_insert_with(|| write.clone());
            }
            cell.removes.extend(&theirs.removes);
        }
        self.prune(dag)
    }

    pub(crate) fn from_entries<'a, C: Causality>(
        values: Values,
        entries: impl IntoIterator<Item = Entry<'a>>,
        dag: &C,
    ) -> Result<Self, StateError<C::Error>> {
        let mut map = Self::new(values);
        for entry in entries {
            let Some((slot, act)) = map.action(Mutation::decode(entry.payload)?) else {
                continue;
            };
            let cell = map.cells.entry(slot).or_default();
            match act {
                Act::Add(value) => {
                    cell.adds.insert(
                        entry.id,
                        Write {
                            hlc: entry.hlc,
                            author: entry.author,
                            value,
                        },
                    );
                }
                Act::Remove => {
                    cell.removes.insert(entry.id, entry.hlc);
                }
            }
        }
        map.prune(dag)?;
        Ok(map)
    }

    fn prune<C: Causality>(&mut self, dag: &C) -> Result<(), StateError<C::Error>> {
        // Les cases d'une clé se suivent, son retrait de clé en tête : les ancêtres d'une seule
        // clé sont tenus à la fois.
        let mut removal: Option<KeyRemoval<'_>> = None;
        for ((key, element), cell) in &mut self.cells {
            let covered = prune_traces(dag, &mut cell.adds, &mut cell.removes)
                .map_err(StateError::Causality)?;
            if element.is_none() {
                removal = Some(KeyRemoval {
                    key,
                    removes: cell.removes.keys().copied().collect(),
                    covered,
                });
            } else if !cell.adds.is_empty() {
                if let Some(removal) = removal.as_mut().filter(|removal| removal.key == key) {
                    let covered = removal.covered(dag).map_err(StateError::Causality)?;
                    cell.adds.retain(|id, _| !covered.contains(id));
                }
            }
        }
        self.cells.retain(|_, cell| !cell.is_empty());
        Ok(())
    }
}

/// Retrait de la clé en cours de purge : les ancêtres ne sont parcourus que si un élément de la
/// clé a un ajout à effacer.
struct KeyRemoval<'a> {
    key: &'a [u8],
    removes: Vec<OpId>,
    covered: Option<BTreeSet<OpId>>,
}

impl KeyRemoval<'_> {
    fn covered<C: Causality>(&mut self, dag: &C) -> Result<&BTreeSet<OpId>, C::Error> {
        let covered = match self.covered.take() {
            Some(covered) => covered,
            None => ancestors_of(dag, &self.removes)?,
        };
        Ok(self.covered.insert(covered))
    }
}

impl Cell {
    fn is_empty(&self) -> bool {
        self.adds.is_empty() && self.removes.is_empty()
    }

    fn winner(&self) -> Option<&[u8]> {
        self.adds
            .iter()
            .max_by_key(|(id, write)| (write.hlc, write.author, **id))
            .map(|(_, write)| write.value.as_slice())
    }

    fn cover_adds<C: Causality>(
        &mut self,
        parents: &[OpId],
        dag: &C,
    ) -> Result<(), StateError<C::Error>> {
        let covered = reached(dag, parents, &keys(&self.adds)).map_err(StateError::Causality)?;
        self.adds.retain(|id, _| !covered.contains(id));
        Ok(())
    }
}

fn keys<V>(held: &BTreeMap<OpId, V>) -> BTreeSet<OpId> {
    mx_core::ordered::set(held.keys().copied())
}
