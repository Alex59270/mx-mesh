//! Noms d'entité (D-015), vus par l'API publique de `mx-core`.

use mx_core::EntityName;

#[test]
fn accepts_the_names_of_the_glossary_and_of_d033() {
    let registry = format!("/t1/_mx/state/key/{}", "0a".repeat(32));
    for name in [
        "/t1/c42/obs/track/7f3a",
        "/t1/c42/state/track/7f3a",
        registry.as_str(),
    ] {
        let parsed: EntityName = name.parse().expect(name);
        assert_eq!(parsed.as_str(), name);
    }
}
