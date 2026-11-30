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
    let (root, paths) = subtree(&leaves);
    Tree { root, paths }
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
        return (*blake3::hash(&[]).as_bytes(), Vec::new());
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
    (
        blake3::derive_key(NODE_CONTEXT, &[left_hash, right_hash].concat()),
        paths,
    )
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
