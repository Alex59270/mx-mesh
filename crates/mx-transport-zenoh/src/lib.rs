//! Implémentation du port `Transport` sur Zenoh. La clé Zenoh d'une entité est son nom sans
//! le `/` initial.
//!
//! Seul endroit, avec la façade, où un runtime asynchrone (`tokio`) est admis.
#![forbid(unsafe_code)]
