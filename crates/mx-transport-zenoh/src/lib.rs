//! Implémentation du port `Transport` sur Zenoh. La clé Zenoh d'une entité est son nom sans
//! le `/` initial (D-015).
//!
//! Seul endroit, avec la façade, où un runtime asynchrone (`tokio`) est admis (D-002).
//!
//! Statut : vide. Contenu prévu à la tranche 8.
#![forbid(unsafe_code)]
