//! Registre de clés d'un théâtre (D-026 à D-029) : enrôlements et révocations signés par
//! une clé d'administration de l'ancre de confiance, horizon de révocation, et une seule
//! requête : « la clé K est-elle autorisée pour une opération d'HLC h ? ».
//!
//! Bibliothèque pure du cœur, sans entrées-sorties ; dépendra de `mx-core` et de
//! `mx-crypto`. Le registre ne fait que croître et sa fusion est une union. Aucune logique
//! de commandement : la classe `order` reste vide (D-011).
//!
//! Statut : vide. Contenu prévu à la tranche 1 ; branchement dans le moteur aux tranches 3
//! à 5.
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
