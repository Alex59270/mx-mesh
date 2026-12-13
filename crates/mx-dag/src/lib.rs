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

use mx_core::{EntityName, OpId, ParentPrefix, VerifiedOp, MAX_PARENTS};
use mx_ports::{Inserted, Store, StoreError};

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
    if !missing.is_empty() {
        return Err(DagError::MissingParents(missing));
    }
    Ok(store.insert(op)?)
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

/// Identifiants des opérations de `store` qui commencent par `prefix`, triés ; parcourt tout
/// le journal par les clés de réconciliation, le port n'offrant pas d'index par préfixe.
///
/// # Errors
///
/// [`DagError::Store`] si le stockage échoue.
pub fn parents_by_prefix<S: Store>(store: &S, prefix: ParentPrefix) -> Result<Vec<OpId>, DagError> {
    let mut found = Vec::new();
    let mut after = None;
    loop {
        let page = store.sync_keys(after.as_ref(), SCAN_PAGE)?;
        let Some(last) = page.last().copied() else {
            break;
        };
        found.extend(
            page.iter()
                .map(|key| key.id)
                .filter(|id| id.prefix() == prefix),
        );
        after = Some(last);
    }
    found.sort();
    Ok(found)
}
