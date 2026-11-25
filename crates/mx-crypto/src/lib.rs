//! Identité et intégrité : signataire Ed25519 (port `Signer`), vérification stricte et par
//! lot, `OpId` = BLAKE3 séparé par domaine (D-005), racine de Merkle d'un lot (D-009).
//!
//! La vérification et le hachage sont des fonctions pures, appelées par le moteur ; ce ne sont
//! pas des ports. Aucune entrée-sortie.
//!
//! Statut : vide. Contenu prévu à la tranche 2.
#![forbid(unsafe_code)]
