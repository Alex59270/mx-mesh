//! Essai à plusieurs nœuds en chaîne, `a` à `e`.

use std::io;
use std::path::PathBuf;

use mx_node::ChainLength;

use crate::common::{empty_dir, seed, ADMIN, NODE_A, NODE_B, PSK};

/// Graines des nœuds `a` à `e`.
pub(crate) const NODES: [u8; 5] = [NODE_A, NODE_B, 0x20, 0x40, 0x60];
pub(crate) const NAMES: [&str; 5] = ["a", "b", "c", "d", "e"];

pub(crate) fn length(nodes: usize) -> ChainLength {
    ChainLength::try_from(nodes).expect("longueur")
}

/// Aléa qui rend la graine d'administration, celle de chaque nœud, puis la clé partagée.
pub(crate) fn entropy(nodes: usize) -> impl FnMut() -> io::Result<[u8; 32]> {
    let mut seeds = std::iter::once(ADMIN)
        .chain(NODES.into_iter().take(nodes))
        .chain([PSK]);
    move || {
        seeds
            .next()
            .map(seed)
            .ok_or_else(|| io::Error::other("épuisé"))
    }
}

/// Essai à `nodes` nœuds, théâtre `t1` et cellule `c1`.
pub(crate) fn trial(nodes: usize) -> PathBuf {
    let dir = empty_dir().join("essai");
    mx_node::create_chain(&dir, "t1", "c1", length(nodes), entropy(nodes)).expect("création");
    dir
}
