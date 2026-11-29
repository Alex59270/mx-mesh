//! Implémentation du port `CustodyPolicy` : garde des opérations `state` jusqu'à
//! acquittement, réémission à échéance.
//!
//! Statut : vide. Contenu prévu à la tranche 5.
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
