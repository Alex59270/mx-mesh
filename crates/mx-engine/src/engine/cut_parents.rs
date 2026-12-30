//! Écritures `state` posées sur des écritures qu'un horizon de révocation retire : ce que le nœud
//! cite comme parents, et ce qu'il bloque.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use mx_core::{EntityName, OpId, Operation};
use mx_ports::{AccessPolicy, CustodyPolicy, Reconciler, Scheduler, Signer, Store, StoreError};
use mx_registry::Registry;

use super::Engine;

/// Nombre d'écritures retirées au-delà duquel une écriture est bloquée.
const MAX_CUT_PARENTS: usize = 12;

struct Node {
    parents: Vec<OpId>,
    cut: bool,
}

/// Les écritures d'une entité au journal, triées par identifiant.
struct Lineage(Vec<(OpId, Node)>);

impl Lineage {
    fn read<S: Store>(
        store: &S,
        registry: &Registry,
        entity: &EntityName,
    ) -> Result<Self, StoreError> {
        let mut nodes = Vec::new();
        // `entity_ops` rend les identifiants triés : la recherche par dichotomie en dépend.
        for id in store.entity_ops(entity)? {
            if let Some(held) = store.get(&id)? {
                let node = Node {
                    parents: held.op().parents().to_vec(),
                    cut: is_cut(registry, held.op()),
                };
                nodes.push((id, node));
            }
        }
        Ok(Self(nodes))
    }

    fn get(&self, id: &OpId) -> Option<&Node> {
        let at = self.0.binary_search_by(|(held, _)| held.cmp(id)).ok()?;
        self.0.get(at).map(|(_, node)| node)
    }

    fn is_cut(&self, id: &OpId) -> bool {
        self.get(id).is_some_and(|node| node.cut)
    }

    fn parents(&self, id: &OpId) -> &[OpId] {
        self.get(id).map_or(&[], |node| &node.parents)
    }

    /// Vrai si plus de [`MAX_CUT_PARENTS`] écritures retirées distinctes séparent `node` des
    /// écritures non retirées les plus proches.
    fn too_far(&self, node: &Node) -> bool {
        let mut seen = BTreeSet::new();
        let mut stack = node.parents.clone();
        while let Some(id) = stack.pop() {
            if self.is_cut(&id) && seen.insert(id) {
                if seen.len() > MAX_CUT_PARENTS {
                    return true;
                }
                stack.extend_from_slice(self.parents(&id));
            }
        }
        false
    }

    /// Les écritures trop loin des écritures non retirées, et toutes leurs descendantes.
    fn blocked(&self) -> BTreeSet<OpId> {
        let mut blocked = BTreeSet::new();
        if self.0.iter().filter(|(_, node)| node.cut).count() <= MAX_CUT_PARENTS {
            return blocked;
        }
        // Chaque écriture est jugée après ses parents. Elle ne remet des parents sur la pile
        // qu'une fois : le parcours reste proportionnel à la taille de l'historique.
        let mut judged = BTreeSet::new();
        let mut stack: Vec<OpId> = self.0.iter().map(|(id, _)| *id).collect();
        while let Some(&id) = stack.last() {
            let Some(node) = self.get(&id).filter(|_| !judged.contains(&id)) else {
                stack.pop();
                continue;
            };
            let height = stack.len();
            let unjudged = |parent: &&OpId| !judged.contains(*parent) && self.get(parent).is_some();
            stack.extend(node.parents.iter().filter(unjudged));
            if stack.len() > height {
                continue;
            }
            if node.parents.iter().any(|parent| blocked.contains(parent))
                || (!node.cut && self.too_far(node))
            {
                blocked.insert(id);
            }
            judged.insert(id);
            stack.pop();
        }
        blocked
    }

    /// Les écritures ni retirées ni bloquées dont aucune autre du même genre ne descend.
    fn citable(&self, blocked: &BTreeSet<OpId>) -> Vec<OpId> {
        let usable = |id: &OpId, node: &Node| !node.cut && !blocked.contains(id);
        let mut covered = BTreeSet::new();
        let mut stack: Vec<OpId> = self
            .0
            .iter()
            .filter(|(id, node)| usable(id, node))
            .flat_map(|(_, node)| node.parents.iter().copied())
            .collect();
        while let Some(id) = stack.pop() {
            if covered.insert(id) {
                stack.extend_from_slice(self.parents(&id));
            }
        }
        self.0
            .iter()
            .filter(|(id, node)| usable(id, node) && !covered.contains(id))
            .map(|(id, _)| *id)
            .collect()
    }
}

/// Vrai si une révocation retire `op`, un `state` hors de `_mx`. Une règle d'accès ou une
/// expiration seule ne retire pas.
fn is_cut(registry: &Registry, op: &Operation) -> bool {
    registry.is_cut_by_revocation(&op.author(), op.hlc())
}

impl<
        S: Store,
        G: Signer,
        A: AccessPolicy,
        Q: Scheduler + Clone,
        C: CustodyPolicy,
        R: Reconciler,
    > Engine<S, G, A, Q, C, R>
{
    fn knows_revocations(&self) -> bool {
        self.registry.revocations().next().is_some()
    }

    /// Parents d'une écriture locale sur `entity`, un `state` hors de `_mx` : les têtes du
    /// journal, ou, si l'une est retirée ou bloquée, les écritures qui ne le sont pas et dont
    /// aucune autre du même genre ne descend. La liste peut alors être vide.
    pub(super) fn parents_to_cite(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        let heads = self.store.heads(entity)?;
        if !self.knows_revocations() {
            return Ok(heads);
        }
        let lineage = Lineage::read(&self.store, &self.registry, entity)?;
        let blocked = lineage.blocked();
        if heads
            .iter()
            .any(|head| lineage.is_cut(head) || blocked.contains(head))
        {
            Ok(lineage.citable(&blocked))
        } else {
            Ok(heads)
        }
    }
}
