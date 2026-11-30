//! Implémentation simulée du port `Transport` : perte, latence, partitions, débit.
//!
//! Déterministe : ne tire pas son propre aléa ; le temps et le générateur viennent de
//! l'appelant.
#![forbid(unsafe_code)]
