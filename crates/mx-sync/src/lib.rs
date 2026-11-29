//! Implémentation du port `Reconciler` : réconciliation d'ensembles par plages (range-based
//! set reconciliation), messages bornés par le budget d'une trame (voir docs/PLAN.md §3).
//!
//! Statut : vide. Contenu prévu à la tranche 6.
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
