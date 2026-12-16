use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use mx_core::OpId;

/// Relation causale du journal : les parents de chaque opération qu'il détient.
pub trait Causality {
    type Error;

    /// Parents de `id`, ou `None` si le journal ne détient pas `id`.
    ///
    /// # Errors
    ///
    /// L'erreur du journal sous-jacent.
    fn parents(&self, id: &OpId) -> Result<Option<Vec<OpId>>, Self::Error>;
}

/// Éléments de `targets` qui sont dans `from` ou ancêtres de l'un d'eux. `from` liste les
/// parents directs d'une opération ; un identifiant absent du journal n'a pas d'ancêtres.
pub(crate) fn reached<C: Causality>(
    dag: &C,
    from: &[OpId],
    targets: &BTreeSet<OpId>,
) -> Result<BTreeSet<OpId>, C::Error> {
    let mut found = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut pending: Vec<OpId> = from.to_vec();
    while let Some(id) = pending.pop() {
        if found.len() == targets.len() {
            break;
        }
        if !seen.insert(id) {
            continue;
        }
        if targets.contains(&id) {
            found.insert(id);
        }
        if let Some(parents) = dag.parents(&id)? {
            pending.extend(parents);
        }
    }
    Ok(found)
}
