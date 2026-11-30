//! Identité et intégrité : signataire Ed25519 (port `Signer`), `OpId` = BLAKE3 séparé par
//! domaine, vérification stricte et groupée, arbre de Merkle RFC 9162 avec
//! preuves, formes de signature unitaire, lot entier et lot avec preuve.
//!
//! La vérification et le hachage sont des fonctions pures, appelées par le moteur ; ce ne sont
//! pas des ports. Aucune entrée-sortie.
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

mod signer;

pub use signer::Ed25519Signer;
mod unit;

pub use unit::{op_id, open, open_all, seal, OpenError, SealError};
