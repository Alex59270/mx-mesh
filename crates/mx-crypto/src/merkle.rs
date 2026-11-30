use mx_core::{OpId, MAX_BATCH_OPS};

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
    let leaves: Vec<[u8; 32]> = ids.iter().map(leaf).collect();
    let (root, paths) = subtree(&leaves);
    Tree { root, paths }
}

fn leaf(id: &OpId) -> [u8; 32] {
    blake3::derive_key(LEAF_CONTEXT, &id.0)
}

fn node(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    blake3::derive_key(NODE_CONTEXT, &[*left, *right].concat())
}

/// Racine recalculée depuis la feuille de `id` et son chemin (RFC 9162 §2.1.3.2) ; `None` si
/// `batch_size` est hors de 1 à [`MAX_BATCH_OPS`], si `position` n'est pas dans le lot ou si
/// le nombre de frères n'est pas celui du chemin de (position, N).
pub(crate) fn root_from_proof(
    id: &OpId,
    position: u32,
    batch_size: u32,
    siblings: &[[u8; 32]],
) -> Option<[u8; 32]> {
    if position >= batch_size || usize::try_from(batch_size).ok()? > MAX_BATCH_OPS {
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
    (node(&left_hash, &right_hash), paths)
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
