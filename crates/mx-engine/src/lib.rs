//! Moteur du nœud, sans entrées-sorties : une machine à états synchrone qui reçoit des
//! événements (écriture locale, trame reçue, tic d'horloge) et rend des actions (trames à
//! émettre, mises à jour à publier) (D-002).
//!
//! Il assemble le journal et la fusion CRDT, et reste générique sur les ports
//! `Scheduler`, `CustodyPolicy`, `Reconciler`, `Store` et `Signer` ; l'encodage est
//! appelé directement dans `mx-core` (D-017), le registre dans `mx-registry`. La
//! façade `matrix` et le simulateur `mx-sim` le pilotent tous deux : l'assemblage d'un nœud
//! n'existe qu'ici (voir docs/PLAN.md, proposition P-1).
//!
//! Statut : vide. Contenu prévu à partir de la tranche 3, enrichi à chaque tranche.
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
