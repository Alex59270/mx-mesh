use mx_core::OpId;

const LEAF_CONTEXT: &str = "mx/v1/merkle-leaf";
const NODE_CONTEXT: &str = "mx/v1/merkle-node";

/// Racine d'un arbre de Merkle (RFC 9162 §2.1) et, pour chaque feuille, son chemin
/// d'authentification, de la feuille vers la racine.
pub(crate) struct Tree {
    pub(crate) root: [u8; 32],
    pub(crate) paths: Vec<Vec<[u8; 32]>>,
}

/// `None` pour zéro feuille : un arbre vide n'a pas de racine à signer.
pub(crate) fn tree(ids: &[OpId]) -> Option<Tree> {
    let leaves: Vec<[u8; 32]> = ids
        .iter()
        .map(|id| blake3::derive_key(LEAF_CONTEXT, &id.0))
        .collect();
    let mut paths = vec![Vec::new(); leaves.len()];
    let root = subtree(&leaves, &mut paths)?;
    Some(Tree { root, paths })
}

/// Hache le sous-arbre de `leaves` et ajoute à chaque chemin de `paths` le frère rencontré en
/// remontant.
fn subtree(leaves: &[[u8; 32]], paths: &mut [Vec<[u8; 32]>]) -> Option<[u8; 32]> {
    if let [leaf] = leaves {
        return Some(*leaf);
    }
    let split = leaves
        .len()
        .div_ceil(2)
        .next_power_of_two()
        .min(leaves.len());
    let (left, right) = leaves.split_at(split);
    let (left_paths, right_paths) = paths.split_at_mut(split);
    let left_hash = subtree(left, left_paths)?;
    let right_hash = subtree(right, right_paths)?;
    for path in left_paths {
        path.push(right_hash);
    }
    for path in right_paths {
        path.push(left_hash);
    }
    Some(blake3::derive_key(
        NODE_CONTEXT,
        &[left_hash, right_hash].concat(),
    ))
}
