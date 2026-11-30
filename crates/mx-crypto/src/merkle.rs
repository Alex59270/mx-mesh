use mx_core::OpId;

const LEAF_CONTEXT: &str = "mx/v1/merkle-leaf";
const NODE_CONTEXT: &str = "mx/v1/merkle-node";

/// Racine d'un arbre de Merkle (RFC 9162 §2.1) et, pour chaque feuille, son chemin
/// d'authentification, de la feuille vers la racine.
pub(crate) struct Tree {
    pub(crate) root: [u8; 32],
    pub(crate) paths: Vec<Vec<[u8; 32]>>,
}

/// Pour zéro feuille, la racine est le hachage de la chaîne vide (RFC 9162 §2.1.1), sans
/// chemin. Aucun lot n'en produit : `Batch` refuse zéro opération.
pub(crate) fn tree(ids: &[OpId]) -> Tree {
    let leaves: Vec<[u8; 32]> = ids
        .iter()
        .map(|id| blake3::derive_key(LEAF_CONTEXT, &id.0))
        .collect();
    let mut paths = vec![Vec::new(); leaves.len()];
    let root = subtree(&leaves, &mut paths);
    Tree { root, paths }
}

/// Hache le sous-arbre de `leaves` et ajoute à chaque chemin de `paths` le frère rencontré en
/// remontant. `paths` a la longueur de `leaves`.
fn subtree(leaves: &[[u8; 32]], paths: &mut [Vec<[u8; 32]>]) -> [u8; 32] {
    match leaves {
        [] => *blake3::hash(&[]).as_bytes(),
        [leaf] => *leaf,
        _ => {
            // Plus grande puissance de 2 strictement inférieure à n, donc 0 < split < n.
            let split = leaves.len().div_ceil(2).next_power_of_two();
            let (left, right) = leaves.split_at(split);
            let (left_paths, right_paths) = paths.split_at_mut(split);
            let left_hash = subtree(left, left_paths);
            let right_hash = subtree(right, right_paths);
            for path in left_paths {
                path.push(right_hash);
            }
            for path in right_paths {
                path.push(left_hash);
            }
            blake3::derive_key(NODE_CONTEXT, &[left_hash, right_hash].concat())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_empty_tree_has_the_hash_of_the_empty_string_as_root_and_no_path() {
        let tree = tree(&[]);
        assert_eq!(tree.root, *blake3::hash(b"").as_bytes());
        assert!(tree.paths.is_empty());
    }
}
