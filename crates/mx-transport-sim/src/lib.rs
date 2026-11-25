//! Implémentation simulée du port `Transport` : perte, latence, partitions, débit.
//!
//! Déterministe : ne tire pas son propre aléa ; le temps et le générateur viennent de
//! l'appelant (D-016).
//!
//! Statut : vide. Contenu prévu à la tranche 6.
#![forbid(unsafe_code)]
