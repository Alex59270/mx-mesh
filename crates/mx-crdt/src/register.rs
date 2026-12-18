use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use mx_core::{Hlc, OpId, PublicKey};

use crate::causal::reached;
use crate::size;
use crate::{Causality, Entry, Mutation, StateError};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Write {
    hlc: Hlc,
    author: PublicKey,
    value: Vec<u8>,
}

/// Registre LWW : les écritures qu'aucune autre écriture ne descend. Une écriture descendante
/// écrase donc son ancêtre ; `(hlc, author, OpId)` ne départage que les écritures concurrentes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Register {
    heads: BTreeMap<OpId, Write>,
}

impl Register {
    pub(crate) fn winner(&self) -> Option<(Hlc, &[u8])> {
        self.heads
            .iter()
            .max_by_key(|(id, write)| (write.hlc, write.author, **id))
            .map(|(_, write)| (write.hlc, write.value.as_slice()))
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        size::total(
            self.heads
                .values()
                .map(|write| size::total([size::ID, size::HLC, size::AUTHOR, write.value.len()])),
        )
    }

    /// Intègre une opération nouvelle du journal : aucune opération déjà intégrée n'en descend,
    /// et chacune n'est intégrée qu'une fois.
    pub(crate) fn apply<C: Causality>(
        &mut self,
        entry: &Entry<'_>,
        dag: &C,
    ) -> Result<(), StateError<C::Error>> {
        let Mutation::Set(value) = Mutation::decode(entry.payload)? else {
            return Ok(());
        };
        if self.heads.contains_key(&entry.id) {
            return Ok(());
        }
        let known: BTreeSet<OpId> = self.heads.keys().copied().collect();
        for covered in reached(dag, entry.parents, &known).map_err(StateError::Causality)? {
            self.heads.remove(&covered);
        }
        self.heads.insert(
            entry.id,
            Write {
                hlc: entry.hlc,
                author: entry.author,
                value,
            },
        );
        Ok(())
    }

    pub(crate) fn merge<C: Causality>(
        &mut self,
        other: &Self,
        dag: &C,
    ) -> Result<(), StateError<C::Error>> {
        for (id, write) in &other.heads {
            self.heads.entry(*id).or_insert_with(|| write.clone());
        }
        self.prune(dag)
    }

    pub(crate) fn from_entries<'a, C: Causality>(
        entries: impl IntoIterator<Item = Entry<'a>>,
        dag: &C,
    ) -> Result<Self, StateError<C::Error>> {
        let mut register = Self::default();
        for entry in entries {
            if let Mutation::Set(value) = Mutation::decode(entry.payload)? {
                register.heads.insert(
                    entry.id,
                    Write {
                        hlc: entry.hlc,
                        author: entry.author,
                        value,
                    },
                );
            }
        }
        register.prune(dag)?;
        Ok(register)
    }

    fn prune<C: Causality>(&mut self, dag: &C) -> Result<(), StateError<C::Error>> {
        let all: BTreeSet<OpId> = self.heads.keys().copied().collect();
        let mut covered = BTreeSet::new();
        for id in &all {
            let parents = dag
                .parents(id)
                .map_err(StateError::Causality)?
                .unwrap_or_default();
            covered.extend(reached(dag, &parents, &all).map_err(StateError::Causality)?);
        }
        self.heads.retain(|id, _| !covered.contains(id));
        Ok(())
    }
}
