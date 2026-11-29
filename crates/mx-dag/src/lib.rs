//! Journal d'opérations : insertion causale par entité (D-006), têtes, parents manquants.
//!
//! Cœur sans entrées-sorties : le stockage est reçu par le port `Store`.
//!
//! Statut : vide. Contenu prévu à la tranche 3.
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
