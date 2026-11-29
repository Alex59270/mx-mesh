//! Fusion convergente : dernière valeur par entité pour `obs` (ordre `(hlc, author)`,
//! D-007) et CRDT par deltas pour `state` (registre LWW, OR-Set, compteurs, maps).
//!
//! Cœur sans entrées-sorties. Aucune logique pour la classe `order` (D-011).
//!
//! Statut : vide. Contenu prévu à la tranche 4.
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
