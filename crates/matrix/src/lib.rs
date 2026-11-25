//! Façade publique : assemble le cœur sans-IO et les adaptateurs choisis.
#![forbid(unsafe_code)]

#[cfg(test)]
mod tests {
    /// Garde-fou : le squelette du workspace compile et les tests s'exécutent.
    #[test]
    fn workspace_builds() {
        assert_eq!(env!("CARGO_PKG_NAME"), "matrix");
    }
}
