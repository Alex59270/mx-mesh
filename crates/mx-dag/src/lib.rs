//! Journal d'opérations : insertion causale par entité, têtes, parents manquants.
//!
//! Cœur sans entrées-sorties : le stockage est reçu par le port `Store`.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::unreachable,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::as_conversions
    )
)]

use std::collections::VecDeque;
use std::num::NonZeroUsize;

use mx_core::{EntityName, OpId, ParentPrefix, VerifiedOp, MAX_PARENTS};
use mx_ports::{Inserted, Store, StoreError, SyncKey};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DagError {
    #[error("parents absents du journal : {0:?}")]
    MissingParents(Vec<OpId>),
    #[error("le parent {parent:?} n'appartient pas à l'entité {entity:?}")]
    ForeignParent { parent: OpId, entity: EntityName },
    #[error("stockage : {0}")]
    Store(#[from] StoreError),
}

/// Insère `op` dans `store` si tous ses parents y sont, de la même entité.
///
/// # Errors
///
/// [`DagError::ForeignParent`] si un parent présent appartient à une autre entité ;
/// [`DagError::MissingParents`] si des parents manquent, triés par identifiant ; rien n'est
/// alors inséré ; [`DagError::Store`] si le stockage échoue.
pub fn insert<S: Store>(store: &mut S, op: VerifiedOp) -> Result<Inserted, DagError> {
    check_parents(store, &op)?;
    Ok(store.insert(op)?)
}

/// Résultat de [`insert_detecting`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Insertion {
    pub inserted: Inserted,
    /// Vrai quand l'opération est nouvelle et que, une fois insérée, l'entité garde une autre
    /// tête du même auteur qu'elle ne cite pas.
    pub equivocation: bool,
}

/// Comme [`insert`], et signale l'équivoque : une opération nouvelle dont une tête
/// concurrente de l'entité, que `op` ne cite pas, a le même auteur.
///
/// # Errors
///
/// Celles de [`insert`].
pub fn insert_detecting<S: Store>(store: &mut S, op: VerifiedOp) -> Result<Insertion, DagError> {
    check_parents(store, &op)?;
    let author = op.op().author();
    let mut concurrent_own = false;
    for head in store.heads(op.op().id())? {
        if op.op().parents().contains(&head) {
            continue;
        }
        if store
            .get(&head)?
            .is_some_and(|held| held.op().author() == author)
        {
            concurrent_own = true;
            break;
        }
    }
    let inserted = store.insert(op)?;
    Ok(Insertion {
        inserted,
        equivocation: inserted == Inserted::New && concurrent_own,
    })
}

fn check_parents<S: Store>(store: &S, op: &VerifiedOp) -> Result<(), DagError> {
    let mut missing = Vec::new();
    for parent in op.op().parents() {
        match store.get(parent)? {
            None => missing.push(*parent),
            Some(found) if found.op().id() != op.op().id() => {
                return Err(DagError::ForeignParent {
                    parent: *parent,
                    entity: op.op().id().clone(),
                })
            }
            Some(_) => {}
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(DagError::MissingParents(missing))
    }
}

/// Réduit `heads` à au plus [`MAX_PARENTS`] parents en appelant `merge` sur des groupes de
/// [`MAX_PARENTS`] identifiants ; chaque fusion rend l'identifiant de l'opération de fusion,
/// qui prend la place du groupe dans la liste.
///
/// # Errors
///
/// L'erreur de `merge`, au premier échec.
pub fn fold_heads<E>(
    mut heads: Vec<OpId>,
    mut merge: impl FnMut(&[OpId]) -> Result<OpId, E>,
) -> Result<Vec<OpId>, E> {
    while heads.len() > MAX_PARENTS {
        let group: Vec<OpId> = heads.drain(..MAX_PARENTS).collect();
        heads.insert(0, merge(&group)?);
    }
    Ok(heads)
}

const SCAN_PAGE: usize = 256;

fn scan_keys<S: Store>(
    store: &S,
    mut visit: impl FnMut(&SyncKey) -> Result<(), DagError>,
) -> Result<(), DagError> {
    let mut after = None;
    loop {
        let page = store.sync_keys(after.as_ref(), SCAN_PAGE)?;
        let Some(last) = page.last().copied() else {
            return Ok(());
        };
        page.iter().try_for_each(&mut visit)?;
        after = Some(last);
    }
}

/// Identifiants des opérations de `store` qui commencent par `prefix`, triés ; parcourt tout
/// le journal par les clés de réconciliation, le port n'offrant pas d'index par préfixe.
///
/// # Errors
///
/// [`DagError::Store`] si le stockage échoue.
pub fn parents_by_prefix<S: Store>(store: &S, prefix: ParentPrefix) -> Result<Vec<OpId>, DagError> {
    let mut found = Vec::new();
    scan_keys(store, |key| {
        if key.id.prefix() == prefix {
            found.push(key.id);
        }
        Ok(())
    })?;
    found.sort();
    Ok(found)
}

/// Identifiants des opérations de `store` qui portent le nom `entity`, triés ; parcourt tout
/// le journal, le port n'offrant pas d'index par entité.
///
/// # Errors
///
/// [`DagError::Store`] si le stockage échoue.
pub fn entity_ops<S: Store>(store: &S, entity: &EntityName) -> Result<Vec<OpId>, DagError> {
    let mut found = Vec::new();
    scan_keys(store, |key| {
        if store
            .get(&key.id)?
            .is_some_and(|held| held.op().id() == entity)
        {
            found.push(key.id);
        }
        Ok(())
    })?;
    found.sort();
    Ok(found)
}

/// Sort d'une entrée présentée à un [`WaitingBuffer`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Admission<K, V> {
    Added,
    /// La clé était déjà là : le tampon n'a pas changé, la valeur proposée est abandonnée.
    Duplicate,
    /// Le tampon était plein : la plus ancienne entrée est partie pour faire place.
    Evicted(K, V),
}

/// Tampon d'attente borné : au plus `capacity` entrées, par ordre d'arrivée ; plein, il évince
/// la plus ancienne.
#[derive(Debug, Clone)]
pub struct WaitingBuffer<K, V> {
    capacity: NonZeroUsize,
    entries: VecDeque<(K, V)>,
}

impl<K: PartialEq, V> WaitingBuffer<K, V> {
    #[must_use]
    pub fn new(capacity: NonZeroUsize) -> Self {
        Self {
            capacity,
            entries: VecDeque::new(),
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn contains(&self, key: &K) -> bool {
        self.get(key).is_some()
    }

    #[must_use]
    pub fn get(&self, key: &K) -> Option<&V> {
        self.entries
            .iter()
            .find_map(|(held, value)| (held == key).then_some(value))
    }

    pub fn insert(&mut self, key: K, value: V) -> Admission<K, V> {
        if self.contains(&key) {
            return Admission::Duplicate;
        }
        let evicted = if self.entries.len() >= self.capacity.get() {
            self.entries.pop_front()
        } else {
            None
        };
        self.entries.push_back((key, value));
        evicted.map_or(Admission::Added, |(key, value)| {
            Admission::Evicted(key, value)
        })
    }

    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.entries
            .iter_mut()
            .find_map(|(held, value)| (held == key).then_some(value))
    }

    pub fn remove(&mut self, key: &K) -> Option<V> {
        let at = self.entries.iter().position(|(held, _)| held == key)?;
        self.entries.remove(at).map(|(_, value)| value)
    }

    /// Les entrées, de la plus ancienne à la plus récente.
    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries.iter().map(|(key, value)| (key, value))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&K, &mut V)> {
        self.entries.iter_mut().map(|(key, value)| (&*key, value))
    }
}
