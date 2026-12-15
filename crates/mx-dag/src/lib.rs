//! Journal d'opérations : insertion causale par entité, têtes, parents manquants.
//!
//! Cœur sans entrées-sorties : le stockage est reçu par le port `Store`.
#![no_std]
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

extern crate alloc;

use alloc::boxed::Box;
use alloc::vec::Vec;

use mx_core::{DataClass, EntityName, OpId, VerifiedOp, MAX_PARENTS};
use mx_ports::{Inserted, Store, StoreError};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DagError {
    #[error("parents absents du journal : {missing:?}")]
    MissingParents {
        missing: Vec<OpId>,
        op: Box<VerifiedOp>,
    },
    #[error("le parent {parent:?} n'appartient pas à l'entité {entity:?}")]
    ForeignParent { parent: OpId, entity: EntityName },
    #[error("stockage : {0}")]
    Store(#[from] StoreError),
}

/// Résultat de [`insert`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Insertion {
    pub inserted: Inserted,
    /// Vrai quand l'opération est nouvelle et que, une fois insérée, l'entité garde une autre
    /// tête du même auteur qu'elle ne cite pas. Toujours faux pour une observation.
    pub equivocation: bool,
}

/// Insère `op` dans `store` : directement pour une observation, ou si tous ses parents y sont
/// et appartiennent à la même entité pour une opération du DAG, en signalant l'équivoque (une
/// opération nouvelle dont une tête concurrente de l'entité, non citée, a le même auteur).
///
/// # Errors
///
/// [`DagError::ForeignParent`] si un parent présent appartient à une autre entité ;
/// [`DagError::MissingParents`] si des parents manquent, triés par identifiant, en restituant
/// `op` sans rien insérer ; [`DagError::Store`] si le stockage échoue.
pub fn insert<S: Store>(store: &mut S, op: VerifiedOp) -> Result<Insertion, DagError> {
    if op.op().class() == DataClass::Obs {
        let inserted = store.insert(op)?;
        return Ok(Insertion {
            inserted,
            equivocation: false,
        });
    }
    if let Err(err) = check_parents(store, &op) {
        return Err(match err {
            ParentCheck::Missing(missing) => DagError::MissingParents {
                missing,
                op: Box::new(op),
            },
            ParentCheck::Foreign { parent, entity } => DagError::ForeignParent { parent, entity },
            ParentCheck::Store(err) => DagError::Store(err),
        });
    }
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

enum ParentCheck {
    Missing(Vec<OpId>),
    Foreign { parent: OpId, entity: EntityName },
    Store(StoreError),
}

fn check_parents<S: Store>(store: &S, op: &VerifiedOp) -> Result<(), ParentCheck> {
    let mut missing = Vec::new();
    for parent in op.op().parents() {
        match store.get(parent).map_err(ParentCheck::Store)? {
            None => missing.push(*parent),
            Some(found) if found.op().id() != op.op().id() => {
                return Err(ParentCheck::Foreign {
                    parent: *parent,
                    entity: op.op().id().clone(),
                });
            }
            Some(_) => {}
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(ParentCheck::Missing(missing))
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
