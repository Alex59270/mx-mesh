use alloc::vec;
use alloc::vec::Vec;

use mx_core::{proof_path_len, OpId};
use sha2::{Digest, Sha256};

pub(crate) const LEAF_CONTEXT: &str = "mx/v1/merkle-leaf";
pub(crate) const NODE_CONTEXT: &str = "mx/v1/merkle-node";

/// Racine d'un arbre de Merkle (RFC 9162 §2.1) et, pour chaque feuille, sa preuve
/// d'inclusion (hachages frères de la feuille vers la racine).
pub(crate) struct Tree {
    pub(crate) root: [u8; 32],
    pub(crate) paths: Vec<Vec<[u8; 32]>>,
}

/// Pour zéro feuille, la racine est le hachage de la chaîne vide (RFC 9162 §2.1.1), sans
/// chemin. Aucun lot n'en produit : `Batch` refuse zéro opération.
pub(crate) fn tree(ids: &[OpId]) -> Tree {
    let leaves: Vec<[u8; 32]> = ids.iter().map(leaf).collect();
    let (root, paths) = subtree(&leaves);
    Tree { root, paths }
}

fn leaf(id: &OpId) -> [u8; 32] {
    crate::hash::domain_hash(LEAF_CONTEXT, &[&id.0])
}

fn node(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    crate::hash::domain_hash(NODE_CONTEXT, &[left, right])
}

/// Racine recalculée depuis la feuille de `id` et son chemin (RFC 9162 §2.1.3.2) ; `None` si
/// (position, N) est refusé par [`proof_path_len`] ou si le nombre de frères n'est pas la
/// longueur de ce chemin.
pub(crate) fn root_from_proof(
    id: &OpId,
    position: u32,
    batch_size: u32,
    siblings: &[[u8; 32]],
) -> Option<[u8; 32]> {
    if proof_path_len(position, batch_size)? != siblings.len() {
        return None;
    }
    let (mut at, mut last) = (position, batch_size.checked_sub(1)?);
    let mut acc = leaf(id);
    for sibling in siblings {
        if last == 0 {
            return None;
        }
        if at & 1 == 1 || at == last {
            acc = node(sibling, &acc);
            while at & 1 == 0 && at != 0 {
                at >>= 1;
                last >>= 1;
            }
        } else {
            acc = node(&acc, sibling);
        }
        at >>= 1;
        last >>= 1;
    }
    (last == 0).then_some(acc)
}

/// Hache le sous-arbre de `leaves` ; rend aussi, par feuille, le chemin vers la racine du
/// sous-arbre, du frère le plus proche au plus éloigné.
fn subtree(leaves: &[[u8; 32]]) -> ([u8; 32], Vec<Vec<[u8; 32]>>) {
    if let [leaf] = leaves {
        return (*leaf, vec![Vec::new()]);
    }
    // Plus grande puissance de 2 strictement inférieure à n ; elle dépasse zéro feuille.
    let split = leaves.len().div_ceil(2).next_power_of_two();
    let Some((left, right)) = leaves.split_at_checked(split) else {
        return (Sha256::digest([]).into(), Vec::new());
    };
    let (left_hash, mut paths) = subtree(left);
    let (right_hash, right_paths) = subtree(right);
    for path in &mut paths {
        path.push(right_hash);
    }
    paths.extend(right_paths.into_iter().map(|mut path| {
        path.push(left_hash);
        path
    }));
    (node(&left_hash, &right_hash), paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_empty_tree_has_the_hash_of_the_empty_string_as_root_and_no_path() {
        let tree = tree(&[]);
        assert_eq!(tree.root, <[u8; 32]>::from(Sha256::digest(b"")));
        assert!(tree.paths.is_empty());
    }

    #[test]
    fn d020_an_odd_node_is_not_duplicated_so_abc_and_abcc_have_different_roots() {
        let [a, b, c] = [OpId([1; 32]), OpId([2; 32]), OpId([3; 32])];
        assert_ne!(tree(&[a, b, c]).root, tree(&[a, b, c, c]).root);
    }

    #[test]
    fn d020_a_leaf_and_a_node_over_the_same_bytes_hash_differently() {
        let bytes = [7u8; 32];
        assert_ne!(
            crate::hash::domain_hash(LEAF_CONTEXT, &[&bytes]),
            crate::hash::domain_hash(NODE_CONTEXT, &[&bytes])
        );
    }
}
