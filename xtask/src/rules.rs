//! La règle de dépendance du cœur (D-035).

use crate::calls;
use crate::metadata::{Kind, Member, Workspace};

/// Crates du cœur (docs/ARCHITECTURE.md §4.1).
const CORE: [&str; 10] = [
    "mx-core",
    "mx-ports",
    "mx-crypto",
    "mx-registry",
    "mx-dag",
    "mx-crdt",
    "mx-sched",
    "mx-custody",
    "mx-sync",
    "mx-engine",
];

/// Liste blanche des dépendances directes normales, internes et externes : exactement le
/// tableau de D-035. Un crate du cœur absent d'ici n'a droit à aucune dépendance : il
/// ajoute sa ligne quand il déclare la première (un crate externe nouveau dans le cœur
/// demande une décision D-NNN).
const WHITELIST: [(&str, &[&str]); 4] = [
    ("mx-core", &["minicbor", "thiserror"]),
    ("mx-ports", &["mx-core", "thiserror"]),
    (
        "mx-crypto",
        &[
            "mx-core",
            "mx-ports",
            "blake3",
            "ed25519-dalek",
            "thiserror",
        ],
    ),
    ("mx-registry", &["mx-core", "mx-crypto", "thiserror"]),
];

fn whitelist(krate: &str) -> &'static [&'static str] {
    WHITELIST
        .iter()
        .find(|(name, _)| *name == krate)
        .map_or(&[], |(_, allowed)| allowed)
}

/// Liste blanche de test (D-035) : `proptest` partout, `criterion` dans `mx-crypto` seul.
fn allowed_in_tests(krate: &str, dependency: &str) -> bool {
    dependency == "proptest" || (krate == "mx-crypto" && dependency == "criterion")
}

/// Liste noire, contrôlée sur l'arbre de construction complet (D-035) : runtimes,
/// stockages, Zenoh, HYDRIS et l'aléa du système (D-002, D-044).
fn blacklisted(name: &str) -> bool {
    matches!(
        name,
        "tokio" | "async-std" | "redb" | "sled" | "rocksdb" | "getrandom"
    ) || name.starts_with("zenoh")
        || name.contains("hydris")
}

/// Rend un message par violation, nommant le crate et la règle.
pub fn check(workspace: &Workspace) -> Result<Vec<String>, String> {
    let mut violations = Vec::new();
    for member in &workspace.members {
        let krate = member.name.as_str();
        if CORE.contains(&krate) {
            check_core(workspace, member, &mut violations);
        }
        for call in calls::forbidden_calls(krate, &member.root)? {
            violations.push(format!(
                "crate `{krate}` : règle 4 (appelants de `VerifiedOp::assume_verified`) : \
                 appel hors de `mx-crypto` et du code de test dans {call}"
            ));
        }
    }
    Ok(violations)
}

/// Règles 1 à 3, propres aux crates du cœur.
fn check_core(workspace: &Workspace, member: &Member, violations: &mut Vec<String>) {
    let krate = member.name.as_str();
    for dependency in &member.dependencies {
        let name = dependency.name.as_str();
        let (allowed, rule) = match dependency.kind {
            Kind::Normal => (
                whitelist(krate).contains(&name),
                "règle 1 (liste blanche des dépendances directes)",
            ),
            Kind::Test => (
                allowed_in_tests(krate, name),
                "règle 2 (liste blanche des dépendances de test)",
            ),
        };
        if !allowed {
            violations.push(format!(
                "crate `{krate}` : {rule} : `{name}` n'y figure pas"
            ));
        }
    }
    for (name, path) in workspace.tree(member) {
        if blacklisted(name) {
            violations.push(format!(
                "crate `{krate}` : règle 3 (liste noire de l'arbre complet) : `{name}` \
                 (chemin : {})",
                path.join(" -> ")
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelist_is_exactly_d035() {
        let d035: [(&str, &str); 4] = [
            ("mx-core", "minicbor thiserror"),
            ("mx-ports", "mx-core thiserror"),
            (
                "mx-crypto",
                "mx-core mx-ports blake3 ed25519-dalek thiserror",
            ),
            ("mx-registry", "mx-core mx-crypto thiserror"),
        ];
        let actual: Vec<(&str, String)> = WHITELIST
            .iter()
            .map(|(krate, allowed)| (*krate, allowed.join(" ")))
            .collect();
        let expected: Vec<(&str, String)> = d035
            .iter()
            .map(|(krate, allowed)| (*krate, (*allowed).to_owned()))
            .collect();
        assert_eq!(actual, expected);
    }
}
