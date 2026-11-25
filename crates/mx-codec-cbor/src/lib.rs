//! Implémentation du port `Codec` : CBOR déterministe (RFC 8949 §4.2).
//!
//! L'opération est un tableau CBOR positionnel encodé à la main avec `minicbor` ; au
//! décodage, l'entrée doit se ré-encoder à l'identique, sinon elle est rejetée (D-004).
//!
//! Statut : vide. Contenu prévu à la tranche 1.
#![forbid(unsafe_code)]
