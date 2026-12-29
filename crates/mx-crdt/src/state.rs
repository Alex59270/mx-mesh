use alloc::vec::Vec;
use core::cmp::max_by_key;

use mx_core::{DataClass, EntityName, Hlc, OpId, PublicKey};

use crate::mutation::Kind;
use crate::ormap::{OrMap, Values};
use crate::orset::OrSet;
use crate::register::Register;
use crate::size;
use crate::{Causality, Entry, StateError, UnsupportedClass};

/// Valeur d'une entité, avec le HLC pris en compte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub hlc: Hlc,
    pub value: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Latest {
    hlc: Hlc,
    author: PublicKey,
    id: OpId,
    value: Vec<u8>,
}

impl Latest {
    fn key(&self) -> (Hlc, PublicKey, OpId) {
        (self.hlc, self.author, self.id)
    }
}

fn newest(held: Option<Latest>, candidate: Latest) -> Latest {
    match held {
        Some(held) => max_by_key(held, candidate, Latest::key),
        None => candidate,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Inner {
    Obs(Option<Latest>),
    Register(Register),
    Set(OrSet),
    Map(OrMap),
}

/// État matérialisé d'une entité.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityState {
    inner: Inner,
}

impl EntityState {
    /// État vide d'une entité.
    ///
    /// # Errors
    ///
    /// [`UnsupportedClass`] pour la classe `order`.
    pub fn new(entity: &EntityName) -> Result<Self, UnsupportedClass> {
        match entity.class() {
            DataClass::Obs => Ok(Self {
                inner: Inner::Obs(None),
            }),
            DataClass::State => Ok(Self {
                inner: match Kind::of(entity) {
                    Kind::Register => Inner::Register(Register::default()),
                    Kind::Set => Inner::Set(OrSet::default()),
                    Kind::Map => Inner::Map(OrMap::new(Values::Register)),
                    Kind::MapSet => Inner::Map(OrMap::new(Values::Set)),
                },
            }),
            class => Err(UnsupportedClass(class)),
        }
    }

    /// Valeur courante, `None` tant qu'aucune opération n'en pose une.
    #[must_use]
    pub fn snapshot(&self) -> Option<Snapshot> {
        match &self.inner {
            Inner::Obs(latest) => latest.as_ref().map(|latest| Snapshot {
                hlc: latest.hlc,
                value: latest.value.clone(),
            }),
            Inner::Register(register) => register.winner().map(|(hlc, value)| Snapshot {
                hlc,
                value: value.to_vec(),
            }),
            Inner::Set(set) => set.snapshot().map(|(hlc, value)| Snapshot { hlc, value }),
            Inner::Map(map) => map.snapshot().map(|(hlc, value)| Snapshot { hlc, value }),
        }
    }

    #[must_use]
    pub fn retained_bytes(&self) -> usize {
        match &self.inner {
            Inner::Obs(latest) => latest.as_ref().map_or(0, |latest| {
                size::total([size::HLC, size::AUTHOR, size::ID, latest.value.len()])
            }),
            Inner::Register(register) => register.retained_bytes(),
            Inner::Set(set) => set.retained_bytes(),
            Inner::Map(map) => map.retained_bytes(),
        }
    }

    /// Intègre une opération.
    ///
    /// Pour une entité `state`, `dag` détient l'opération et ses ancêtres, et aucune opération
    /// déjà intégrée ne descend d'elle. `Ok` ne dit pas que cet ordre est tenu : hors de
    /// celui-ci, une écriture couverte peut rester dans l'état et la valeur publiée être fausse.
    ///
    /// # Errors
    ///
    /// [`StateError`] si la relation causale est illisible.
    pub fn apply<C: Causality>(
        &mut self,
        entry: &Entry<'_>,
        dag: &C,
    ) -> Result<(), StateError<C::Error>> {
        let latest = match &mut self.inner {
            Inner::Register(register) => return register.apply(entry, dag),
            Inner::Set(set) => return set.apply(entry, dag),
            Inner::Map(map) => return map.apply(entry, dag),
            Inner::Obs(latest) => latest,
        };
        let candidate = Latest {
            hlc: entry.hlc,
            author: entry.author,
            id: entry.id,
            value: entry.payload.to_vec(),
        };
        *latest = Some(newest(latest.take(), candidate));
        Ok(())
    }

    /// Fusionne l'état d'un autre réplica de la même entité. `dag` détient toutes les
    /// opérations des deux états ; comme pour [`Self::rebuild`], `Ok` ne dit pas qu'il est
    /// lisible.
    ///
    /// # Errors
    ///
    /// [`StateError::KindMismatch`] si les deux états ne sont pas du même type ;
    /// [`StateError::Causality`] si la relation causale est illisible.
    pub fn merge<C: Causality>(
        &mut self,
        other: &Self,
        dag: &C,
    ) -> Result<(), StateError<C::Error>> {
        match (&mut self.inner, &other.inner) {
            (Inner::Obs(latest), Inner::Obs(theirs)) => {
                if let Some(theirs) = theirs {
                    *latest = Some(newest(latest.take(), theirs.clone()));
                }
                Ok(())
            }
            (Inner::Register(register), Inner::Register(theirs)) => register.merge(theirs, dag),
            (Inner::Set(set), Inner::Set(theirs)) => set.merge(theirs, dag),
            (Inner::Map(map), Inner::Map(theirs)) => map.merge(theirs, dag),
            _ => Err(StateError::KindMismatch),
        }
    }

    /// État de `entity` construit depuis toutes ses opérations, dans n'importe quel ordre.
    /// `dag` détient toutes ces opérations. Un retrait seul sur un ensemble ou une map peut ne
    /// pas le faire lire : `Ok` ne dit pas que la relation causale est lisible.
    ///
    /// # Errors
    ///
    /// [`StateError::Class`] pour la classe `order` ; [`StateError::Mutation`] pour une
    /// mutation illisible ; [`StateError::Causality`] si la relation causale est illisible.
    pub fn rebuild<'a, C: Causality>(
        entity: &EntityName,
        entries: impl IntoIterator<Item = Entry<'a>>,
        dag: &C,
    ) -> Result<Self, StateError<C::Error>> {
        let mut state = Self::new(entity)?;
        match &mut state.inner {
            Inner::Register(register) => {
                *register = Register::from_entries(entries, dag)?;
                return Ok(state);
            }
            Inner::Set(set) => {
                *set = OrSet::from_entries(entries, dag)?;
                return Ok(state);
            }
            Inner::Map(map) => {
                *map = OrMap::from_entries(map.values(), entries, dag)?;
                return Ok(state);
            }
            Inner::Obs(_) => {}
        }
        for entry in entries {
            state.apply(&entry, dag)?;
        }
        Ok(state)
    }
}
