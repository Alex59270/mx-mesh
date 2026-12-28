use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use mx_core::{Hlc, OpId};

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

/// Ancêtres stricts des opérations de `roots` (atteignables par au moins une arête parent dans
/// `dag`). Un identifiant absent du journal n'a pas d'ancêtres.
pub(crate) fn ancestors_of<'a, C: Causality>(
    dag: &C,
    roots: impl IntoIterator<Item = &'a OpId>,
) -> Result<BTreeSet<OpId>, C::Error> {
    let mut expanded = BTreeSet::new();
    let mut pending = Vec::new();
    for id in roots {
        if expanded.insert(*id) {
            if let Some(parents) = dag.parents(id)? {
                pending.extend(parents);
            }
        }
    }
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        if expanded.insert(id) {
            if let Some(parents) = dag.parents(&id)? {
                pending.extend(parents);
            }
        }
    }
    Ok(seen)
}

/// Retire les ajouts qu'un ajout ou un retrait descend, et les retraits qu'un retrait descend.
/// Rend les ancêtres des retraits, ou `None` s'ils n'ont pas été parcourus : sans ajout, un
/// retrait seul ne peut rien effacer parmi ces traces.
pub(crate) fn prune_traces<C: Causality, A>(
    dag: &C,
    adds: &mut BTreeMap<OpId, A>,
    removes: &mut BTreeMap<OpId, Hlc>,
) -> Result<Option<BTreeSet<OpId>>, C::Error> {
    if adds.len() > 1 {
        let covered = ancestors_of(dag, adds.keys())?;
        adds.retain(|id, _| !covered.contains(id));
    }
    if adds.is_empty() && removes.len() <= 1 {
        return Ok(None);
    }
    let covered = ancestors_of(dag, removes.keys())?;
    adds.retain(|id, _| !covered.contains(id));
    removes.retain(|id, _| !covered.contains(id));
    Ok(Some(covered))
}

/// Éléments de `targets` qui sont dans `from` ou ancêtres de l'un d'eux. `from` liste les
/// parents directs d'une opération ; un identifiant absent du journal n'a pas d'ancêtres.
///
/// L'appelant garantit qu'aucun élément de `targets` n'est ancêtre d'un autre : le parcours ne
/// descend pas sous une cible. Sinon, la cible du dessous peut manquer au résultat.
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
            continue;
        }
        if let Some(parents) = dag.parents(&id)? {
            pending.extend(parents);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use alloc::collections::BTreeMap;
    use alloc::vec;
    use core::cell::Cell;
    use core::convert::Infallible;

    use super::*;

    struct Dag {
        edges: BTreeMap<OpId, Vec<OpId>>,
        calls: Cell<usize>,
    }

    impl Causality for Dag {
        type Error = Infallible;

        fn parents(&self, id: &OpId) -> Result<Option<Vec<OpId>>, Infallible> {
            self.calls.set(self.calls.get() + 1);
            Ok(self.edges.get(id).cloned())
        }
    }

    fn op(byte: u8) -> OpId {
        OpId([byte; 32])
    }

    #[test]
    fn ancestors_of_expands_each_node_once_even_with_duplicate_roots_and_diamond() {
        // 1 <- {2, 3} <- 4, avec 4 passé deux fois et 2 absent de roots.
        let mut edges = BTreeMap::new();
        edges.insert(op(1), vec![]);
        edges.insert(op(2), vec![op(1)]);
        edges.insert(op(3), vec![op(1)]);
        edges.insert(op(4), vec![op(2), op(3)]);
        let dag = Dag {
            edges,
            calls: Cell::new(0),
        };
        let roots = [op(4), op(4), op(3)];
        let got = ancestors_of(&dag, &roots).expect("infallible");
        assert_eq!(got, BTreeSet::from([op(1), op(2), op(3)]));
        assert_eq!(dag.calls.get(), 4);
    }
}
