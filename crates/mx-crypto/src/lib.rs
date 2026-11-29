//! Identité et intégrité : signataire Ed25519 (port `Signer`), `OpId` = BLAKE3 séparé par
//! domaine (D-005), vérification stricte et groupée (D-024), arbre de Merkle RFC 9162 avec
//! preuves (D-020), formes de signature unitaire, lot entier et lot avec preuve (D-018).
//!
//! La vérification et le hachage sont des fonctions pures, appelées par le moteur ; ce ne sont
//! pas des ports. Aucune entrée-sortie.
//!
//! Statut : vide. Contenu prévu à la tranche 1 (D-034).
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
