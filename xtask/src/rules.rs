//! La règle de dépendance du cœur, écrite dans `docs/DECISIONS.md` : listes blanches, liste
//! noire et appels à `assume_verified`.

use crate::calls::{self, Finding};
use crate::metadata::{Dependency, Kind, Member, Workspace};

/// Crates du cœur (docs/ARCHITECTURE.md §4.1).
pub(crate) const CORE: [&str; 12] = [
    "mx-core",
    "mx-ports",
    "mx-crypto",
    "mx-registry",
    "mx-dag",
    "mx-crdt",
    "mx-sched",
    "mx-custody",
    "mx-sync",
    "mx-metrics",
    "mx-engine",
    "mx-crypto-link",
];

/// Crates hors du cœur que la mutation couvre en plus de `CORE` (#260) : ils ne sont pas
/// `no_std` et restent classés dans `NON_CORE`, seules les listes de mutation les lisent.
pub(crate) const MUTATION_EXTRA: [&str; 3] = ["mx-store-mem", "mx-store-redb", "matrix"];

/// Crates mutés sur le diff d'une PR seulement : la campagne complète ne les mute pas.
pub(crate) const MUTATION_DIFF_ONLY: [&str; 1] = ["mx-node"];

/// Crates de la campagne complète de `cargo mutants` : `CORE` puis `MUTATION_EXTRA`, source
/// unique (D-111).
pub(crate) fn mutated() -> impl Iterator<Item = &'static str> {
    CORE.into_iter().chain(MUTATION_EXTRA)
}

/// Crates mutés sur le diff d'une PR : ceux de [`mutated`] puis `MUTATION_DIFF_ONLY`.
pub(crate) fn mutated_on_diff() -> impl Iterator<Item = &'static str> {
    mutated().chain(MUTATION_DIFF_ONLY)
}

/// Crates hors du cœur connus du workspace.
pub(crate) const NON_CORE: [&str; 12] = [
    "matrix",
    "mx-adapter-cot",
    "mx-adapter-hydris",
    "mx-fec",
    "mx-node",
    "mx-sim",
    "mx-store-mem",
    "mx-store-redb",
    "mx-transport-sim",
    "mx-transport-udp",
    "mx-transport-zenoh",
    "xtask",
];

/// Liste blanche des dépendances directes normales, internes et externes : exactement la
/// liste blanche de `docs/DECISIONS.md`. Un crate du cœur absent d'ici n'a droit à aucune
/// dépendance : il ajoute sa ligne quand il déclare la première.
const WHITELIST: [(&str, &[&str]); 12] = [
    ("mx-core", &["minicbor", "thiserror"]),
    ("mx-ports", &["mx-core", "thiserror"]),
    (
        "mx-crypto",
        &["mx-core", "mx-ports", "sha2", "ed25519-dalek", "thiserror"],
    ),
    (
        "mx-registry",
        &["mx-core", "mx-ports", "mx-crypto", "thiserror"],
    ),
    ("mx-dag", &["mx-core", "mx-ports", "thiserror"]),
    ("mx-crdt", &["mx-core", "thiserror"]),
    ("mx-sched", &["mx-core", "mx-ports", "thiserror"]),
    ("mx-custody", &["mx-core", "mx-ports", "thiserror"]),
    ("mx-sync", &["mx-core", "mx-ports", "sha2"]),
    ("mx-metrics", &[]),
    (
        "mx-engine",
        &[
            "mx-core",
            "mx-ports",
            "mx-crypto",
            "mx-registry",
            "mx-dag",
            "mx-crdt",
            "mx-sched",
            "mx-custody",
            "mx-sync",
            "mx-metrics",
            "thiserror",
        ],
    ),
    (
        "mx-crypto-link",
        &[
            "mx-core",
            "mx-ports",
            "mx-crypto",
            "thiserror",
            "aes-gcm",
            "chacha20poly1305",
            "hkdf",
            "sha2",
            "snow",
            "zeroize",
        ],
    ),
];

/// Dépendances dont la liste blanche fixe aussi les features : au plus celles-ci, et toujours
/// `default-features = false`, pour que chaque feature soit nommée.
const FEATURES: [(&str, &[&str]); 6] = [
    ("ed25519-dalek", &["fast", "zeroize"]),
    ("aes-gcm", &["aes", "zeroize"]),
    ("chacha20poly1305", &["zeroize"]),
    ("hkdf", &[]),
    ("snow", &["use-aes-gcm", "use-curve25519", "use-sha2"]),
    ("zeroize", &[]),
];

/// Features fixées pour un seul crate, avec la même règle : la dépendance reste libre dans les
/// autres crates.
const CRATE_FEATURES: [(&str, &str, &[&str]); 1] = [("mx-crypto-link", "sha2", &["zeroize"])];

fn allowed_features(krate: &str, dependency: &str) -> Option<&'static [&'static str]> {
    CRATE_FEATURES
        .iter()
        .find(|(member, name, _)| *member == krate && *name == dependency)
        .map(|(_, _, allowed)| *allowed)
        .or_else(|| {
            FEATURES
                .iter()
                .find(|(name, _)| *name == dependency)
                .map(|(_, allowed)| *allowed)
        })
}

fn whitelist(krate: &str) -> &'static [&'static str] {
    WHITELIST
        .iter()
        .find(|(name, _)| *name == krate)
        .map_or(&[], |(_, allowed)| allowed)
}

/// Liste blanche de test : `proptest` partout, `criterion` dans `mx-crypto` seul,
/// `mx-store-mem` dans `mx-engine`, `mx-dag`, `mx-sync` et `mx-crypto-link` seuls, `negentropy`
/// (l'oracle de la réconciliation) dans `mx-sync` seul, et dans `mx-crypto-link` les crates
/// qu'exige l'assemblage de deux moteurs sur UDP.
fn allowed_in_tests(krate: &str, dependency: &str) -> bool {
    dependency == "proptest"
        || (krate == "mx-crypto" && dependency == "criterion")
        || (matches!(krate, "mx-engine" | "mx-dag" | "mx-sync") && dependency == "mx-store-mem")
        || (krate == "mx-sync" && dependency == "negentropy")
        || (krate == "mx-crypto-link"
            && matches!(
                dependency,
                "mx-custody" | "mx-engine" | "mx-registry" | "mx-store-mem" | "mx-transport-udp"
            ))
}

/// Liste noire, contrôlée sur l'arbre de construction complet : runtimes,
/// stockages, Zenoh, HYDRIS et l'aléa du système.
fn blacklisted(name: &str) -> bool {
    matches!(
        name,
        "tokio" | "async-std" | "redb" | "sled" | "rocksdb" | "getrandom"
    ) || name.starts_with("zenoh")
        || name.contains("hydris")
}

/// Liste noire propre à `mx-sim` : tout ce qui casse le déterminisme ou tire le réel.
fn sim_blacklisted(name: &str) -> bool {
    blacklisted(name)
        || matches!(
            name,
            "matrix" | "mx-transport-zenoh" | "mx-store-redb" | "mx-adapter-hydris"
        )
}

/// Runtimes asynchrones et leurs réacteurs, interdits dans l'arbre de `mx-transport-udp`.
fn async_runtime(name: &str) -> bool {
    matches!(
        name,
        "tokio" | "async-std" | "async-io" | "smol" | "mio" | "embassy-executor"
    )
}

/// Rend un message par violation, nommant le crate et la règle numérotée de `docs/DECISIONS.md`.
pub(crate) fn check(workspace: &Workspace, require_core: bool) -> Result<Vec<String>, String> {
    let mut violations = Vec::new();
    if require_core {
        for name in CORE {
            if !workspace.members.iter().any(|member| member.name == name) {
                violations.push(format!(
                    "crate `{name}` : crate du cœur absent du workspace"
                ));
            }
        }
        for member in &workspace.members {
            let krate = member.name.as_str();
            if !CORE.contains(&krate) && !NON_CORE.contains(&krate) {
                violations.push(format!(
                    "crate `{krate}` : crate non classifié (ajouter dans CORE ou NON_CORE de xtask/src/rules.rs)"
                ));
            }
        }
    }
    for member in &workspace.members {
        let krate = member.name.as_str();
        let core = CORE.contains(&krate);
        if core {
            check_core(workspace, member, &mut violations);
        } else if krate == "mx-sim" {
            check_sim(workspace, member, &mut violations);
        } else if krate == "mx-transport-udp" {
            check_udp(workspace, member, &mut violations);
        }
        for (finding, place) in calls::forbidden(krate, &member.root, &member.sources, core)? {
            let what = match finding {
                Finding::Call => "appel hors de `mx-crypto`, `mx-store-redb` et du code de test",
                Finding::PathAttribute => "`#[path]` hors du code de test",
                Finding::IncludeMacro => "`include!` hors du code de test",
                Finding::UncheckedTarget => "source de cible hors des fichiers contrôlés :",
                Finding::UncheckedModule => "module hors des fichiers contrôlés dans",
            };
            violations.push(format!(
                "crate `{krate}` : règle 4 (appelants de `VerifiedOp::assume_verified`) : \
                 {what} dans {place}"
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
        let in_whitelist = whitelist(krate).contains(&name);
        let direct = "règle 1 (liste blanche des dépendances directes)";
        let (allowed, rule, what) = match dependency.kind {
            Kind::Normal => (in_whitelist, direct, ""),
            Kind::Build => (in_whitelist, direct, "dépendance de construction "),
            Kind::Test => (
                allowed_in_tests(krate, name),
                "règle 2 (liste blanche des dépendances de test)",
                "",
            ),
        };
        if !allowed {
            violations.push(format!(
                "crate `{krate}` : {rule} : {what}`{name}` n'y figure pas"
            ));
        }
        check_features(member, dependency, violations);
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

/// Liste noire de l'arbre complet de `mx-sim`.
fn check_sim(workspace: &Workspace, member: &Member, violations: &mut Vec<String>) {
    let krate = member.name.as_str();
    for (name, path) in workspace.tree(member) {
        if sim_blacklisted(name) {
            violations.push(format!(
                "crate `{krate}` : règle 3 (liste noire de `mx-sim`) : `{name}` \
                 (chemin : {})",
                path.join(" -> ")
            ));
        }
    }
}

/// Arbre complet de `mx-transport-udp`, dépendances de test exclues.
fn check_udp(workspace: &Workspace, member: &Member, violations: &mut Vec<String>) {
    let krate = member.name.as_str();
    for (name, path) in workspace.tree(member) {
        if async_runtime(name) {
            violations.push(format!(
                "crate `{krate}` : transport sans runtime asynchrone : `{name}` (chemin : {})",
                path.join(" -> ")
            ));
        }
    }
}

/// Complément de la règle 1 de `docs/DECISIONS.md` : les features déclarées sur la
/// dépendance et celles que la section `[features]` du crate lui ajoute.
fn check_features(member: &Member, dependency: &Dependency, violations: &mut Vec<String>) {
    let name = &dependency.name;
    let Some(allowed) = allowed_features(&member.name, name) else {
        return;
    };
    let prefix = format!(
        "crate `{}` : règle 1 (liste blanche des dépendances directes) : `{name}`",
        member.name
    );
    if dependency.default_features {
        violations.push(format!(
            "{prefix} garde les features par défaut (`default-features = false` exigé)"
        ));
    }
    let forwarded = member.enables.iter().filter_map(|value| {
        let (target, feature) = value.split_once('/')?;
        (target.trim_end_matches('?') == dependency.alias).then_some(feature)
    });
    for feature in dependency
        .features
        .iter()
        .map(String::as_str)
        .chain(forwarded)
    {
        if !allowed.contains(&feature) {
            violations.push(format!(
                "{prefix} : feature `{feature}` hors de la liste ({})",
                allowed.join(", ")
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelist_is_d035_plus_the_journal_merge_sync_and_engine_rows() {
        let d035: [(&str, &str); 12] = [
            ("mx-core", "minicbor thiserror"),
            ("mx-ports", "mx-core thiserror"),
            ("mx-crypto", "mx-core mx-ports sha2 ed25519-dalek thiserror"),
            ("mx-registry", "mx-core mx-ports mx-crypto thiserror"),
            ("mx-dag", "mx-core mx-ports thiserror"),
            ("mx-crdt", "mx-core thiserror"),
            ("mx-sched", "mx-core mx-ports thiserror"),
            ("mx-custody", "mx-core mx-ports thiserror"),
            ("mx-sync", "mx-core mx-ports sha2"),
            ("mx-metrics", ""),
            (
                "mx-engine",
                "mx-core mx-ports mx-crypto mx-registry mx-dag mx-crdt mx-sched mx-custody mx-sync mx-metrics thiserror",
            ),
            (
                "mx-crypto-link",
                "mx-core mx-ports mx-crypto thiserror aes-gcm chacha20poly1305 hkdf sha2 snow zeroize",
            ),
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

    #[test]
    fn link_encryption_dependencies_have_their_features_fixed() {
        let features = |name: &str| {
            FEATURES
                .iter()
                .find(|(dependency, _)| *dependency == name)
                .map(|(_, allowed)| allowed.join(" "))
        };
        assert_eq!(features("aes-gcm").as_deref(), Some("aes zeroize"));
        assert_eq!(features("chacha20poly1305").as_deref(), Some("zeroize"));
        assert_eq!(features("hkdf").as_deref(), Some(""));
        assert_eq!(features("zeroize").as_deref(), Some(""));
        assert_eq!(
            features("snow").as_deref(),
            Some("use-aes-gcm use-curve25519 use-sha2")
        );
    }

    #[test]
    fn the_hash_features_are_fixed_for_the_link_crate_alone() {
        let allowed = |krate: &str| allowed_features(krate, "sha2").map(|list| list.join(" "));
        assert_eq!(allowed("mx-crypto-link").as_deref(), Some("zeroize"));
        for other in ["mx-crypto", "mx-sync"] {
            assert_eq!(allowed(other), None, "{other}");
        }
    }

    #[test]
    fn only_the_link_crate_tests_on_the_udp_transport() {
        for dependency in [
            "mx-custody",
            "mx-engine",
            "mx-registry",
            "mx-store-mem",
            "mx-transport-udp",
        ] {
            assert!(
                allowed_in_tests("mx-crypto-link", dependency),
                "{dependency}"
            );
        }
        assert!(!allowed_in_tests("mx-crypto-link", "mx-sync"));
        assert!(!allowed_in_tests("mx-crypto-link", "mx-crypto"));
        assert!(!allowed_in_tests("mx-engine", "mx-transport-udp"));
    }
}
