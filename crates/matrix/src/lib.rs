//! Façade publique : assemble le moteur sans entrées-sorties (`mx-engine`) et les
//! adaptateurs choisis, et pilote la boucle (trames, écritures de l'hôte, échéances).
//!
//! API prévue (docs/INTEGRATION.md) : `NodeConfig` lu depuis un fichier TOML, `NodeBuilder`
//! pour assembler un nœud, `Node` pour le piloter. Adaptateurs lourds prévus derrière des
//! fonctionnalités Cargo : `redb`, `zenoh`, `fec`.
//!
//! Statut : vide. Contenu prévu à la tranche 9.
#![forbid(unsafe_code)]

#[cfg(test)]
mod tests {
    /// Garde-fou : le squelette du workspace compile et les tests s'exécutent.
    #[test]
    fn workspace_builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "matrix");
    }
}
