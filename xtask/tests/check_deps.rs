//! `check-deps` jugé sur son code de sortie, contre le vrai workspace et contre des
//! workspaces d'essai qui violent chacun une règle de dépendance (`docs/DECISIONS.md`).

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

/// Lance `xtask check-deps` avec les arguments donnés.
fn check_deps(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("check-deps")
        .args(args)
        .output()
        .expect("lancement de xtask")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn current_workspace_passes() {
    let output = check_deps(&[]);
    assert!(output.status.success(), "{}", stderr(&output));
}

/// Écrit un workspace d'essai sous le répertoire temporaire de Cargo et rend son
/// `Cargo.toml`. Les crates sous `crates/` en sont membres ; ceux sous `ext/` jouent les
/// crates externes (dépendances par chemin : aucun accès réseau).
fn fixture(name: &str, files: &[(&str, &str)]) -> String {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if root.exists() {
        fs::remove_dir_all(&root).expect("nettoyage du workspace d'essai");
    }
    let manifest = "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\nexclude = [\"ext\"]\n";
    for (path, content) in [("Cargo.toml", manifest)].iter().chain(files) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("répertoire");
        fs::write(path, content).expect("écriture");
    }
    root.join("Cargo.toml")
        .to_str()
        .expect("chemin UTF-8")
        .to_owned()
}

/// `Cargo.toml` d'un crate d'essai ; `rest` reçoit les sections de dépendances.
fn package(name: &str, rest: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.0.1\"\nedition = \"2021\"\n{rest}")
}

/// Le contrôle échoue et son message nomme chacun des fragments attendus.
fn assert_violation(manifest: &str, expected: &[&str]) {
    let output = check_deps(&["--manifest-path", manifest]);
    let stderr = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    for fragment in expected {
        assert!(
            stderr.contains(fragment),
            "`{fragment}` absent de :\n{stderr}"
        );
    }
}

#[test]
fn rule_1_dependency_outside_whitelist_fails() {
    let manifest = fixture(
        "rule1",
        &[
            (
                "crates/mx-core/Cargo.toml",
                &package(
                    "mx-core",
                    "[dependencies]\nserde = { path = \"../../ext/serde\" }\n",
                ),
            ),
            ("crates/mx-core/src/lib.rs", ""),
            ("ext/serde/Cargo.toml", &package("serde", "")),
            ("ext/serde/src/lib.rs", ""),
        ],
    );
    assert_violation(&manifest, &["mx-core", "règle 1", "serde"]);
}

#[test]
fn build_dependency_outside_whitelist_fails() {
    let manifest = fixture(
        "rule1-build",
        &[
            (
                "crates/mx-ports/Cargo.toml",
                &package(
                    "mx-ports",
                    "[build-dependencies]\ncc = { path = \"../../ext/cc\" }\n",
                ),
            ),
            ("crates/mx-ports/src/lib.rs", ""),
            ("ext/cc/Cargo.toml", &package("cc", "")),
            ("ext/cc/src/lib.rs", ""),
        ],
    );
    assert_violation(
        &manifest,
        &["mx-ports", "règle 1", "dépendance de construction `cc`"],
    );
}

/// Un workspace qui déclare tout ce que la liste blanche autorise, et un crate hors du
/// cœur libre de ses dépendances.
#[test]
fn d035_dependencies_pass() {
    let ext = |name: &str| format!("{name} = {{ path = \"../../ext/{name}\" }}\n");
    let internal = |name: &str| format!("{name} = {{ path = \"../{name}\" }}\n");
    let core = format!("[dependencies]\n{}{}", ext("minicbor"), ext("thiserror"));
    let ports = format!(
        "[dependencies]\n{}{}",
        internal("mx-core"),
        ext("thiserror")
    );
    let crypto = format!(
        "[dependencies]\n{}{}{}{}ed25519-dalek = {{ path = \"../../ext/ed25519-dalek\", \
         default-features = false, features = [\"fast\", \"zeroize\"] }}\n[dev-dependencies]\n{}{}",
        internal("mx-core"),
        internal("mx-ports"),
        ext("sha2"),
        ext("thiserror"),
        ext("proptest"),
        ext("criterion"),
    );
    let registry = format!(
        "[dependencies]\n{}{}{}[dev-dependencies]\n{}",
        internal("mx-core"),
        internal("mx-crypto"),
        ext("thiserror"),
        ext("proptest"),
    );
    let tool = format!("[dependencies]\n{}", ext("serde"));
    let dalek = package("ed25519-dalek", "[features]\nfast = []\nzeroize = []\n");
    let manifest = fixture(
        "conforming",
        &[
            ("crates/mx-core/Cargo.toml", &package("mx-core", &core)),
            ("crates/mx-core/src/lib.rs", ""),
            ("crates/mx-ports/Cargo.toml", &package("mx-ports", &ports)),
            ("crates/mx-ports/src/lib.rs", ""),
            (
                "crates/mx-crypto/Cargo.toml",
                &package("mx-crypto", &crypto),
            ),
            ("crates/mx-crypto/src/lib.rs", ""),
            (
                "crates/mx-registry/Cargo.toml",
                &package("mx-registry", &registry),
            ),
            ("crates/mx-registry/src/lib.rs", ""),
            ("crates/mx-sim/Cargo.toml", &package("mx-sim", &tool)),
            ("crates/mx-sim/src/lib.rs", ""),
            ("ext/minicbor/Cargo.toml", &package("minicbor", "")),
            ("ext/minicbor/src/lib.rs", ""),
            ("ext/thiserror/Cargo.toml", &package("thiserror", "")),
            ("ext/thiserror/src/lib.rs", ""),
            ("ext/sha2/Cargo.toml", &package("sha2", "")),
            ("ext/sha2/src/lib.rs", ""),
            ("ext/ed25519-dalek/Cargo.toml", &dalek),
            ("ext/ed25519-dalek/src/lib.rs", ""),
            ("ext/proptest/Cargo.toml", &package("proptest", "")),
            ("ext/proptest/src/lib.rs", ""),
            ("ext/criterion/Cargo.toml", &package("criterion", "")),
            ("ext/criterion/src/lib.rs", ""),
            ("ext/serde/Cargo.toml", &package("serde", "")),
            ("ext/serde/src/lib.rs", ""),
        ],
    );
    let output = check_deps(&["--manifest-path", &manifest]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn rule_2_dev_dependency_outside_test_list_fails() {
    let criterion = "[dev-dependencies]\ncriterion = { path = \"../../ext/criterion\" }\n";
    let manifest = fixture(
        "rule2",
        &[
            ("crates/mx-core/Cargo.toml", &package("mx-core", criterion)),
            ("crates/mx-core/src/lib.rs", ""),
            ("ext/criterion/Cargo.toml", &package("criterion", "")),
            ("ext/criterion/src/lib.rs", ""),
        ],
    );
    assert_violation(&manifest, &["mx-core", "règle 2", "criterion"]);
}

/// `minicbor` est autorisé en direct ; ce qu'il tire ne doit pas être en liste noire.
#[test]
fn rule_3_blacklisted_crate_in_tree_fails() {
    for banned in [
        "tokio",
        "async-std",
        "zenoh-link",
        "redb",
        "sled",
        "rocksdb",
        "hydris-sdk",
        "getrandom",
    ] {
        let middle = format!("[dependencies]\n{banned} = {{ path = \"../{banned}\" }}\n");
        let banned_dir = format!("ext/{banned}/Cargo.toml");
        let banned_lib = format!("ext/{banned}/src/lib.rs");
        let manifest = fixture(
            &format!("rule3-{banned}"),
            &[
                (
                    "crates/mx-core/Cargo.toml",
                    &package(
                        "mx-core",
                        "[dependencies]\nminicbor = { path = \"../../ext/minicbor\" }\n",
                    ),
                ),
                ("crates/mx-core/src/lib.rs", ""),
                ("ext/minicbor/Cargo.toml", &package("minicbor", &middle)),
                ("ext/minicbor/src/lib.rs", ""),
                (&banned_dir, &package(banned, "")),
                (&banned_lib, ""),
            ],
        );
        assert_violation(&manifest, &["mx-core", "règle 3", banned]);
    }
}

/// `proptest` tire `getrandom` : l'arbre contrôlé est celui de la construction, pas celui
/// des tests.
#[test]
fn rule_3_ignores_dev_dependencies_of_the_tree() {
    let manifest = fixture(
        "rule3-dev",
        &[
            (
                "crates/mx-core/Cargo.toml",
                &package(
                    "mx-core",
                    "[dev-dependencies]\nproptest = { path = \"../../ext/proptest\" }\n",
                ),
            ),
            ("crates/mx-core/src/lib.rs", ""),
            (
                "ext/proptest/Cargo.toml",
                &package(
                    "proptest",
                    "[dependencies]\ngetrandom = { path = \"../getrandom\" }\n",
                ),
            ),
            ("ext/proptest/src/lib.rs", ""),
            ("ext/getrandom/Cargo.toml", &package("getrandom", "")),
            ("ext/getrandom/src/lib.rs", ""),
        ],
    );
    let output = check_deps(&["--manifest-path", &manifest]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn an_async_runtime_in_the_udp_transport_tree_fails() {
    for banned in [
        "tokio",
        "async-std",
        "async-io",
        "smol",
        "mio",
        "embassy-executor",
    ] {
        let banned_dir = format!("ext/{banned}/Cargo.toml");
        let banned_lib = format!("ext/{banned}/src/lib.rs");
        let through = format!("[dependencies]\n{banned} = {{ path = \"../{banned}\" }}\n");
        let manifest = fixture(
            &format!("udp-{banned}"),
            &[
                (
                    "crates/mx-transport-udp/Cargo.toml",
                    &package(
                        "mx-transport-udp",
                        "[dependencies]\nsocket = { path = \"../../ext/socket\" }\n",
                    ),
                ),
                ("crates/mx-transport-udp/src/lib.rs", ""),
                ("ext/socket/Cargo.toml", &package("socket", &through)),
                ("ext/socket/src/lib.rs", ""),
                (&banned_dir, &package(banned, "")),
                (&banned_lib, ""),
            ],
        );
        assert_violation(&manifest, &["mx-transport-udp", "sans runtime", banned]);
    }
}

/// La définition dans `mx-core` n'est pas un appel.
const DEFINITION: &str = "
pub struct VerifiedOp;
impl VerifiedOp {
    /// Voir `VerifiedOp::assume_verified`.
    pub fn assume_verified() -> Self { VerifiedOp }
}
";

#[test]
fn rule_4_call_outside_mx_crypto_fails() {
    // Appel direct, fonction passée comme valeur, appel caché dans une macro, et code qui
    // n'est de test qu'en apparence.
    for (case, file, source) in [
        (
            "call",
            "src/lib.rs",
            "fn f() { VerifiedOp::assume_verified(); }",
        ),
        (
            "value",
            "src/lib.rs",
            "fn f() { g(VerifiedOp::assume_verified); }",
        ),
        (
            "method",
            "src/lib.rs",
            "fn f(op: Op) { op.assume_verified(); }",
        ),
        (
            "macro",
            "src/lib.rs",
            "fn f() { vec![VerifiedOp::assume_verified()]; }",
        ),
        (
            "macro-def",
            "src/lib.rs",
            "macro_rules! m { () => { VerifiedOp::assume_verified() } }",
        ),
        (
            "not-test",
            "src/lib.rs",
            "#[cfg(not(test))] fn f() { VerifiedOp::assume_verified(); }",
        ),
        (
            "example",
            "examples/demo.rs",
            "fn main() { VerifiedOp::assume_verified(); }",
        ),
        (
            "build",
            "build.rs",
            "fn main() { VerifiedOp::assume_verified(); }",
        ),
        (
            "src-tests",
            "src/tests/helper.rs",
            "fn f() { VerifiedOp::assume_verified(); }",
        ),
    ] {
        let path = format!("crates/mx-dag/{file}");
        let mut files = vec![
            ("crates/mx-dag/Cargo.toml", package("mx-dag", "")),
            (path.as_str(), source.to_owned()),
        ];
        if file != "src/lib.rs" {
            files.push(("crates/mx-dag/src/lib.rs", String::new()));
        }
        let files: Vec<(&str, &str)> = files.iter().map(|(p, c)| (*p, c.as_str())).collect();
        let manifest = fixture(&format!("rule4-{case}"), &files);
        assert_violation(&manifest, &["mx-dag", "règle 4", "assume_verified", file]);
    }
}

#[test]
fn rule_4_allows_mx_crypto_and_test_code() {
    let call = "fn f() { VerifiedOp::assume_verified(); }";
    let lib = "
        // VerifiedOp::assume_verified() en commentaire
        const TEXT: &str = \"assume_verified\";
        #[cfg(test)]
        mod tests {
            fn f() { VerifiedOp::assume_verified(); }
        }
        #[cfg(all(test, unix))]
        fn helper() { VerifiedOp::assume_verified(); }
        #[test]
        fn unit() { VerifiedOp::assume_verified(); }
        #[cfg(test)]
        mod support;
        mod inner;
    ";
    let manifest = fixture(
        "rule4-allowed",
        &[
            ("crates/mx-core/Cargo.toml", &package("mx-core", "")),
            ("crates/mx-core/src/lib.rs", DEFINITION),
            ("crates/mx-crypto/Cargo.toml", &package("mx-crypto", "")),
            ("crates/mx-crypto/src/lib.rs", call),
            ("crates/mx-dag/Cargo.toml", &package("mx-dag", "")),
            ("crates/mx-dag/src/lib.rs", lib),
            ("crates/mx-dag/src/support.rs", "mod deeper;"),
            ("crates/mx-dag/src/support/deeper.rs", call),
            (
                "crates/mx-dag/src/inner/mod.rs",
                "#[cfg(test)] mod fixtures;",
            ),
            ("crates/mx-dag/src/inner/fixtures.rs", call),
            (
                "crates/mx-dag/src/whole.rs",
                &format!("#![cfg(test)]\n{call}"),
            ),
            ("crates/mx-dag/tests/it.rs", call),
            ("crates/mx-dag/benches/bench.rs", call),
        ],
    );
    let output = check_deps(&["--manifest-path", &manifest]);
    assert!(output.status.success(), "{}", stderr(&output));
}

/// Racine du vrai workspace.
fn repository() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("racine du dépôt")
}

#[test]
fn both_ci_scripts_run_the_check() {
    for (script, command) in [
        (
            "scripts/ci.sh",
            "step cargo fmt --manifest-path fuzz/Cargo.toml --all --check",
        ),
        ("scripts/ci.sh", "step cargo run -p xtask -- check-deps"),
        (
            "scripts/ci.sh",
            "step cargo run -p xtask -- check-core-lints",
        ),
        ("scripts/ci.sh", "step cargo run -p xtask -- check-hygiene"),
        (
            "scripts/ci.ps1",
            "Invoke-Step @('fmt', '--manifest-path', 'fuzz/Cargo.toml', '--all', '--check')",
        ),
        (
            "scripts/ci.ps1",
            "Invoke-Step @('run', '-p', 'xtask', '--', 'check-deps')",
        ),
        (
            "scripts/ci.ps1",
            "Invoke-Step @('run', '-p', 'xtask', '--', 'check-core-lints')",
        ),
        (
            "scripts/ci.ps1",
            "Invoke-Step @('run', '-p', 'xtask', '--', 'check-hygiene')",
        ),
    ] {
        let content = fs::read_to_string(repository().join(script)).expect("script de CI");
        assert!(
            content.lines().any(|line| line.trim() == command),
            "{script} ne lance pas `{command}`"
        );
    }
}

/// Noms des paquets du graphe résolu de `manifest` qui ont une arête, de quelque genre que
/// ce soit, vers le membre `xtask` du workspace (reconnu à son identifiant, pas à son nom).
fn dependents_of_xtask(manifest: &Path) -> Vec<String> {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--all-features"])
        .arg("--manifest-path")
        .arg(manifest)
        .output()
        .expect("lancement de cargo metadata");
    assert!(output.status.success(), "{}", stderr(&output));
    let metadata: Value = serde_json::from_slice(&output.stdout).expect("JSON");

    let names: HashMap<&str, &str> = metadata["packages"]
        .as_array()
        .expect("packages")
        .iter()
        .map(|package| {
            let text = |key: &str| package[key].as_str().expect("texte");
            (text("id"), text("name"))
        })
        .collect();
    // Sans membre `xtask`, le contrôle ne prouverait rien.
    let xtask = metadata["workspace_members"]
        .as_array()
        .expect("workspace_members")
        .iter()
        .filter_map(Value::as_str)
        .find(|id| names.get(id) == Some(&"xtask"))
        .expect("membre xtask absent");
    metadata["resolve"]["nodes"]
        .as_array()
        .expect("resolve")
        .iter()
        .filter(|node| {
            node["deps"]
                .as_array()
                .expect("deps")
                .iter()
                .any(|edge| edge["pkg"].as_str() == Some(xtask))
        })
        .map(|node| names[node["id"].as_str().expect("id")].to_owned())
        .collect()
}

#[test]
fn nothing_depends_on_xtask() {
    let dependents = dependents_of_xtask(&repository().join("Cargo.toml"));
    assert!(dependents.is_empty(), "dépendent de xtask : {dependents:?}");
}

/// Le contrôle ci-dessus voit une dépendance cachée sous un autre nom.
#[test]
fn a_renamed_dependency_on_xtask_is_detected() {
    let renamed = "[dev-dependencies]
outil = { package = \"xtask\", path = \"../xtask\" }
";
    let manifest = fixture(
        "depends-on-xtask",
        &[
            ("crates/mx-sim/Cargo.toml", &package("mx-sim", renamed)),
            ("crates/mx-sim/src/lib.rs", ""),
            ("crates/xtask/Cargo.toml", &package("xtask", "")),
            ("crates/xtask/src/lib.rs", ""),
        ],
    );
    assert_eq!(dependents_of_xtask(Path::new(&manifest)), ["mx-sim"]);
}

/// Un paquet externe qui s'appelle aussi `xtask` n'est pas l'outil du workspace.
#[test]
fn a_dependency_on_a_namesake_of_xtask_is_not_counted() {
    let namesake = "[dependencies]
xtask = { path = \"../../ext/xtask\" }
";
    let external = "[package]
name = \"xtask\"
version = \"9.0.0\"
edition = \"2021\"
";
    let manifest = fixture(
        "depends-on-namesake",
        &[
            ("crates/mx-sim/Cargo.toml", &package("mx-sim", namesake)),
            ("crates/mx-sim/src/lib.rs", ""),
            ("crates/xtask/Cargo.toml", &package("xtask", "")),
            ("crates/xtask/src/lib.rs", ""),
            ("ext/xtask/Cargo.toml", external),
            ("ext/xtask/src/lib.rs", ""),
        ],
    );
    let dependents = dependents_of_xtask(Path::new(&manifest));
    assert!(dependents.is_empty(), "{dependents:?}");
}

/// Workspace d'essai où `mx-crypto` déclare `ed25519-dalek` avec la ligne donnée ;
/// `rest` complète son `Cargo.toml`.
fn dalek_fixture(name: &str, declaration: &str, rest: &str) -> String {
    let crypto = format!("[dependencies]\n{declaration}\n{rest}");
    let dalek = package(
        "ed25519-dalek",
        "[features]\ndefault = [\"fast\"]\nfast = []\nbatch = []\nzeroize = []\nhazmat = []\n",
    );
    fixture(
        name,
        &[
            (
                "crates/mx-crypto/Cargo.toml",
                &package("mx-crypto", &crypto),
            ),
            ("crates/mx-crypto/src/lib.rs", ""),
            ("ext/ed25519-dalek/Cargo.toml", &dalek),
            ("ext/ed25519-dalek/src/lib.rs", ""),
        ],
    )
}

#[test]
fn ed25519_dalek_extra_feature_fails() {
    let manifest = dalek_fixture(
        "dalek-extra",
        "ed25519-dalek = { path = \"../../ext/ed25519-dalek\", default-features = false, \
         features = [\"fast\", \"hazmat\"] }",
        "",
    );
    assert_violation(
        &manifest,
        &["mx-crypto", "règle 1", "ed25519-dalek", "hazmat"],
    );
}

#[test]
fn ed25519_dalek_batch_feature_fails() {
    let manifest = dalek_fixture(
        "dalek-batch",
        "ed25519-dalek = { path = \"../../ext/ed25519-dalek\", default-features = false, \
         features = [\"batch\", \"zeroize\"] }",
        "",
    );
    assert_violation(
        &manifest,
        &["mx-crypto", "règle 1", "ed25519-dalek", "batch"],
    );
}

/// Les features par défaut sont refusées même quand elles sont toutes listées.
#[test]
fn ed25519_dalek_default_features_fail() {
    let manifest = dalek_fixture(
        "dalek-default",
        "ed25519-dalek = { path = \"../../ext/ed25519-dalek\", features = [\"fast\"] }",
        "",
    );
    assert_violation(&manifest, &["mx-crypto", "règle 1", "features par défaut"]);
}

/// La section `[features]` du crate ne doit pas contourner la limite, même sous un nom de
/// dépendance changé.
#[test]
fn ed25519_dalek_feature_enabled_through_features_table_fails() {
    for (case, enabled) in [("slash", "dalek/hazmat"), ("weak", "dalek?/hazmat")] {
        let manifest = dalek_fixture(
            &format!("dalek-forward-{case}"),
            "dalek = { package = \"ed25519-dalek\", path = \"../../ext/ed25519-dalek\", \
             default-features = false, optional = true }",
            &format!("[features]\nextra = [\"{enabled}\"]\n"),
        );
        assert_violation(
            &manifest,
            &["mx-crypto", "règle 1", "ed25519-dalek", "hazmat"],
        );
    }
}

fn link_fixture(name: &str, dependency: &str, declaration: &str) -> String {
    let manifest = format!("[dependencies]\n{declaration}\n");
    let external = package(dependency, "[features]\nzeroize = []\nextra = []\n");
    let external_manifest = format!("ext/{dependency}/Cargo.toml");
    let external_library = format!("ext/{dependency}/src/lib.rs");
    fixture(
        name,
        &[
            (
                "crates/mx-crypto-link/Cargo.toml",
                &package("mx-crypto-link", &manifest),
            ),
            ("crates/mx-crypto-link/src/lib.rs", ""),
            (&external_manifest, &external),
            (&external_library, ""),
        ],
    )
}

/// Les features de `sha2` et de `snow` sont fixées : toute autre est refusée.
#[test]
fn a_link_dependency_with_another_feature_fails() {
    for dependency in ["sha2", "snow"] {
        let manifest = link_fixture(
            &format!("link-{dependency}"),
            dependency,
            &format!(
                "{dependency} = {{ path = \"../../ext/{dependency}\", default-features = false, \
                 features = [\"extra\"] }}"
            ),
        );
        assert_violation(
            &manifest,
            &["mx-crypto-link", "règle 1", dependency, "extra"],
        );
    }
}

/// Un crate du cœur renommé ou retiré ne doit pas sortir du contrôle sans bruit.
#[test]
fn missing_core_crate_fails_when_required() {
    let manifest = fixture(
        "missing-core",
        &[
            ("crates/mx-core/Cargo.toml", &package("mx-core", "")),
            ("crates/mx-core/src/lib.rs", ""),
        ],
    );
    let output = check_deps(&["--manifest-path", &manifest, "--require-core"]);
    let stderr = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("`mx-engine`"), "{stderr}");
    assert!(stderr.contains("absent du workspace"), "{stderr}");
    assert!(!stderr.contains("`mx-core`"), "{stderr}");
}

/// `#[path]` peut compiler un fichier de `tests/`, que la règle 4
/// (`docs/DECISIONS.md`) ne lit pas.
#[test]
fn path_attribute_in_core_code_fails() {
    for (case, krate, source) in [
        (
            "file",
            "mx-dag",
            "#[path = \"../tests/helper.rs\"] mod helper;",
        ),
        ("inline", "mx-dag", "#[path = \"other\"] mod outer {}"),
        (
            "nested",
            "mx-dag",
            "mod outer { #[path = \"x.rs\"] mod inner; }",
        ),
        (
            "cfg-attr",
            "mx-dag",
            "#[cfg_attr(unix, path = \"../tests/helper.rs\")] mod helper;",
        ),
        (
            "macro",
            "mx-dag",
            "macro_rules! m { () => { #[path = \"../tests/helper.rs\"] mod helper; } }",
        ),
        // `mx-crypto` peut appeler `assume_verified`, pas sortir de `src/`.
        (
            "crypto",
            "mx-crypto",
            "#[path = \"../tests/helper.rs\"] mod helper;",
        ),
    ] {
        let cargo_toml = format!("crates/{krate}/Cargo.toml");
        let lib = format!("crates/{krate}/src/lib.rs");
        let manifest = fixture(
            &format!("path-{case}"),
            &[(&cargo_toml, &package(krate, "")), (&lib, source)],
        );
        assert_violation(&manifest, &[krate, "règle 4", "#[path]", "src/lib.rs:1"]);
    }
}

#[test]
fn path_attribute_is_allowed_in_test_code_and_outside_the_core() {
    let path = "#[path = \"support.rs\"] mod support;";
    let lib = format!(
        "#[cfg(test)] {path}\n#[cfg(test)] mod tests {{ {path} }}\n\
         #[cfg_attr(test, path = \"x.rs\")] mod x {{}}"
    );
    let manifest = fixture(
        "path-allowed",
        &[
            ("crates/mx-dag/Cargo.toml", &package("mx-dag", "")),
            ("crates/mx-dag/src/lib.rs", &lib),
            ("crates/mx-dag/tests/it.rs", path),
            ("crates/mx-sim/Cargo.toml", &package("mx-sim", "")),
            ("crates/mx-sim/src/lib.rs", path),
        ],
    );
    let output = check_deps(&["--manifest-path", &manifest]);
    assert!(output.status.success(), "{}", stderr(&output));
}

/// L'ensemble complet que la liste blanche permet, `fast` et `zeroize`.
#[test]
fn ed25519_dalek_listed_features_pass() {
    let manifest = dalek_fixture(
        "dalek-listed",
        "ed25519-dalek = { path = \"../../ext/ed25519-dalek\", default-features = false, \
         features = [\"fast\", \"zeroize\"] }",
        "",
    );
    let output = check_deps(&["--manifest-path", &manifest]);
    assert!(output.status.success(), "{}", stderr(&output));
}

/// Un workspace d'essai à un crate `mx-dag` de source `source` passe le contrôle.
fn assert_dag_passes(case: &str, source: &str) {
    let manifest = fixture(
        case,
        &[
            ("crates/mx-dag/Cargo.toml", &package("mx-dag", "")),
            ("crates/mx-dag/src/lib.rs", source),
        ],
    );
    let output = check_deps(&["--manifest-path", &manifest]);
    assert!(output.status.success(), "{case} : {}", stderr(&output));
}

/// Le même, mais le contrôle échoue en nommant la règle 4 à la ligne 1.
fn assert_dag_call_fails(case: &str, source: &str) {
    let manifest = fixture(
        case,
        &[
            ("crates/mx-dag/Cargo.toml", &package("mx-dag", "")),
            ("crates/mx-dag/src/lib.rs", source),
        ],
    );
    assert_violation(
        &manifest,
        &["mx-dag", "règle 4", "assume_verified", "src/lib.rs:1"],
    );
}

#[test]
fn rule_4_allows_cfg_test_constants_and_statics() {
    for (case, source) in [
        (
            "const",
            "#[cfg(test)] const A: Op = VerifiedOp::assume_verified();",
        ),
        (
            "static",
            "#[cfg(test)] static A: Op = VerifiedOp::assume_verified();",
        ),
        (
            "impl-const",
            "impl S { #[cfg(test)] const A: Op = VerifiedOp::assume_verified(); }",
        ),
        (
            "trait-const",
            "trait T { #[cfg(test)] const A: Op = VerifiedOp::assume_verified(); }",
        ),
    ] {
        assert_dag_passes(&format!("cfg-{case}"), source);
    }
}

#[test]
fn rule_4_still_refuses_constants_outside_test_code() {
    for (case, source) in [
        ("const", "const A: Op = VerifiedOp::assume_verified();"),
        (
            "static",
            "#[cfg(not(test))] static A: Op = VerifiedOp::assume_verified();",
        ),
        (
            "impl-const",
            "impl S { #[cfg(any(test, unix))] const A: Op = VerifiedOp::assume_verified(); }",
        ),
    ] {
        assert_dag_call_fails(&format!("nocfg-{case}"), source);
    }
}

#[test]
fn rule_4_allows_cfg_test_statements_and_expressions() {
    let call = "VerifiedOp::assume_verified()";
    for (case, body) in [
        ("let", format!("#[cfg(test)] let _a = {call};")),
        ("call", format!("#[cfg(test)] {call};")),
        ("method", "#[cfg(test)] op.assume_verified();".to_owned()),
        ("block", format!("#[cfg(test)] {{ {call}; }}")),
        ("if", format!("#[cfg(test)] if x {{ {call}; }}")),
        ("macro", format!("#[cfg(test)] assert!({call}.ok());")),
        ("element", format!("let _a = [#[cfg(test)] {call}];")),
        ("argument", format!("g(#[cfg(test)] {call});")),
        (
            "arm",
            format!("match x {{ #[cfg(test)] 0 => {call}, _ => {{}} }}"),
        ),
        ("field", format!("let _s = S {{ #[cfg(test)] a: {call} }};")),
    ] {
        assert_dag_passes(&format!("cfg-body-{case}"), &format!("fn f() {{ {body} }}"));
    }
}

/// Seul l'élément marqué est du code de test, pas ce qui le suit.
#[test]
fn rule_4_cfg_test_does_not_leak_to_the_next_statement() {
    let call = "VerifiedOp::assume_verified()";
    for (case, body) in [
        ("let", format!("#[cfg(test)] let _a = 0; {call};")),
        ("element", format!("let _a = [#[cfg(test)] 0, {call}];")),
        (
            "arm",
            format!("match x {{ #[cfg(test)] 0 => {{}} _ => {call} }}"),
        ),
        ("not-test", format!("#[cfg(not(test))] {{ {call}; }}")),
    ] {
        assert_dag_call_fails(&format!("leak-{case}"), &format!("fn f() {{ {body} }}"));
    }
}

/// `include!` peut compiler un fichier de `tests/`, que la règle 4
/// (`docs/DECISIONS.md`) ne lit pas.
#[test]
fn include_macro_in_core_code_fails() {
    for (case, krate, source) in [
        ("item", "mx-dag", "include!(\"../tests/helper.rs\");"),
        (
            "expr",
            "mx-dag",
            "fn f() -> Op { include!(\"../tests/helper.rs\") }",
        ),
        (
            "qualified",
            "mx-dag",
            "::core::include!(\"../tests/helper.rs\");",
        ),
        (
            "macro",
            "mx-dag",
            "macro_rules! m { () => { include!(\"../tests/helper.rs\"); } }",
        ),
        (
            "renamed",
            "mx-dag",
            "use std::{include as inc}; inc!(\"../tests/helper.rs\");",
        ),
        // `mx-crypto` peut appeler `assume_verified`, pas sortir de `src/`.
        ("crypto", "mx-crypto", "include!(\"../tests/helper.rs\");"),
    ] {
        let cargo_toml = format!("crates/{krate}/Cargo.toml");
        let lib = format!("crates/{krate}/src/lib.rs");
        let manifest = fixture(
            &format!("include-{case}"),
            &[(&cargo_toml, &package(krate, "")), (&lib, source)],
        );
        assert_violation(&manifest, &[krate, "règle 4", "include!", "src/lib.rs:1"]);
    }
}

#[test]
fn include_macro_is_allowed_in_test_code_and_outside_the_core() {
    let include = "include!(\"../tests/helper.rs\");";
    // Les données incluses ne sont pas compilées comme du code.
    let lib = format!(
        "#[cfg(test)] {include}\n#[cfg(test)] mod tests {{ {include} }}\n\
         #[test] fn t() {{ {include} }}\n\
         const TEXT: &str = include_str!(\"x.txt\");\n\
         macro_rules! include_all {{ () => {{ include_bytes!(\"x.bin\") }} }}"
    );
    let manifest = fixture(
        "include-allowed",
        &[
            ("crates/mx-dag/Cargo.toml", &package("mx-dag", "")),
            ("crates/mx-dag/src/lib.rs", &lib),
            ("crates/mx-dag/tests/it.rs", include),
            ("crates/mx-sim/Cargo.toml", &package("mx-sim", "")),
            ("crates/mx-sim/src/lib.rs", include),
        ],
    );
    let output = check_deps(&["--manifest-path", &manifest]);
    assert!(output.status.success(), "{}", stderr(&output));
}

/// Le `!` de `#![…]` ne doit pas faire perdre l'attribut écrit dans une macro.
#[test]
fn inner_path_attribute_in_a_macro_fails() {
    for (case, source) in [
        (
            "rules",
            "macro_rules! m { () => { mod x { #![path = \"../tests\"] mod helper; } } }",
        ),
        (
            "call",
            "m! { mod x { #![cfg_attr(unix, path = \"../tests\")] } }",
        ),
    ] {
        let manifest = fixture(
            &format!("inner-path-{case}"),
            &[
                ("crates/mx-dag/Cargo.toml", &package("mx-dag", "")),
                ("crates/mx-dag/src/lib.rs", source),
            ],
        );
        assert_violation(&manifest, &["mx-dag", "règle 4", "#[path]", "src/lib.rs:1"]);
    }
}

/// Une cible de production dont la source n'est pas lue échappe à la règle 4
/// (`docs/DECISIONS.md`).
#[test]
fn production_target_outside_the_checked_files_fails() {
    for (case, section, file) in [
        (
            "lib-tests",
            "[lib]\npath = \"tests/lib.rs\"\n",
            "tests/lib.rs",
        ),
        (
            "bin-benches",
            "[[bin]]\nname = \"b\"\npath = \"benches/main.rs\"\n",
            "benches/main.rs",
        ),
        (
            "outside",
            "[lib]\npath = \"../shared.rs\"\n",
            "../shared.rs",
        ),
        ("extension", "[lib]\npath = \"src/lib.in\"\n", "src/lib.in"),
        ("build", "build = \"tests/build.rs\"\n", "tests/build.rs"),
    ] {
        // `build` est une clé de `[package]` : la section suit directement l'en-tête.
        let cargo_toml = package("mx-dag", section);
        let source = format!("crates/mx-dag/{file}");
        let manifest = fixture(
            &format!("target-{case}"),
            &[
                ("crates/mx-dag/Cargo.toml", &cargo_toml),
                ("crates/mx-dag/src/lib.rs", ""),
                (&source, "fn main() {}"),
            ],
        );
        assert_violation(&manifest, &["mx-dag", "règle 4", "cible", file]);
    }
}

#[test]
fn production_targets_in_checked_files_and_test_targets_pass() {
    let call = "fn f() { VerifiedOp::assume_verified(); }";
    let outside_core = package("mx-sim", "[lib]\npath = \"tests/lib.rs\"\n");
    let manifest = fixture(
        "target-allowed",
        &[
            (
                "crates/mx-dag/Cargo.toml",
                &package(
                    "mx-dag",
                    "[lib]\npath = \"./src/entry.rs\"\n\
                     [[test]]\nname = \"t\"\npath = \"tests/it.rs\"\n\
                     [[bench]]\nname = \"b\"\npath = \"benches/b.rs\"\n",
                ),
            ),
            // `entry.rs` est une racine : ses modules sont à côté de lui.
            ("crates/mx-dag/src/entry.rs", "#[cfg(test)] mod support;"),
            ("crates/mx-dag/src/support.rs", call),
            ("crates/mx-dag/tests/it.rs", call),
            ("crates/mx-dag/benches/b.rs", call),
            ("crates/mx-sim/Cargo.toml", &outside_core),
            ("crates/mx-sim/tests/lib.rs", ""),
        ],
    );
    let output = check_deps(&["--manifest-path", &manifest]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn rule_4_allows_the_persistent_store() {
    let manifest = fixture(
        "rule4-store-redb",
        &[
            (
                "crates/mx-store-redb/Cargo.toml",
                &package("mx-store-redb", ""),
            ),
            (
                "crates/mx-store-redb/src/lib.rs",
                "fn f() { VerifiedOp::assume_verified(); }",
            ),
        ],
    );
    let output = check_deps(&["--manifest-path", &manifest]);
    assert!(output.status.success(), "{}", stderr(&output));
}

/// Le droit du journal persistant s'arrête à son `src/`, et ne s'étend ni à la mémoire ni
/// au DAG.
#[test]
fn rule_4_still_refuses_the_other_callers() {
    let call = "fn f() { VerifiedOp::assume_verified(); }";
    for (case, krate, file) in [
        ("redb-build", "mx-store-redb", "build.rs"),
        ("redb-example", "mx-store-redb", "examples/demo.rs"),
        ("store-mem", "mx-store-mem", "src/lib.rs"),
        ("dag", "mx-dag", "src/lib.rs"),
    ] {
        let cargo_toml = format!("crates/{krate}/Cargo.toml");
        let lib = format!("crates/{krate}/src/lib.rs");
        let path = format!("crates/{krate}/{file}");
        let package = package(krate, "");
        let mut files = vec![
            (cargo_toml.as_str(), package.as_str()),
            (path.as_str(), call),
        ];
        if path != lib {
            files.push((lib.as_str(), ""));
        }
        let manifest = fixture(&format!("rule4-caller-{case}"), &files);
        assert_violation(&manifest, &[krate, "règle 4", "assume_verified", file]);
    }
}

/// Sans `#[path]`, un `mod` peut viser un fichier non lu : depuis une racine placée à côté
/// de `tests/`, ou dans un répertoire qui porte son propre `Cargo.toml`.
#[test]
fn module_resolving_to_an_unchecked_file_fails() {
    let root_lib = "[lib]\npath = \"lib.rs\"\n";
    for (case, section, lib, source, module) in [
        ("mod-rs", root_lib, "lib.rs", "mod tests;", "tests/mod.rs"),
        (
            "file",
            root_lib,
            "lib.rs",
            "mod benches {\n mod b; }",
            "benches/b.rs",
        ),
        ("nested", "", "src/lib.rs", "mod sub;", "src/sub/mod.rs"),
    ] {
        let cargo_toml = package("mx-dag", section);
        let lib_path = format!("crates/mx-dag/{lib}");
        let module_path = format!("crates/mx-dag/{module}");
        let mut files = vec![
            ("crates/mx-dag/Cargo.toml", cargo_toml.as_str()),
            (lib_path.as_str(), source),
            (module_path.as_str(), ""),
        ];
        if case == "nested" {
            files.push(("crates/mx-dag/src/sub/Cargo.toml", ""));
        }
        let manifest = fixture(&format!("module-{case}"), &files);
        assert_violation(&manifest, &["mx-dag", "règle 4", "module", lib]);
    }
}

#[test]
fn test_module_resolving_to_the_tests_directory_passes() {
    let manifest = fixture(
        "module-allowed",
        &[
            (
                "crates/mx-dag/Cargo.toml",
                &package("mx-dag", "[lib]\npath = \"lib.rs\"\n"),
            ),
            ("crates/mx-dag/lib.rs", "#[cfg(test)] mod tests;"),
            (
                "crates/mx-dag/tests/mod.rs",
                "fn f() { VerifiedOp::assume_verified(); }",
            ),
        ],
    );
    let output = check_deps(&["--manifest-path", &manifest]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn sim_blacklisted_dependencies_fail() {
    for banned in [
        "matrix",
        "mx-transport-zenoh",
        "mx-store-redb",
        "mx-adapter-hydris",
        "tokio",
        "async-std",
        "redb",
        "sled",
        "rocksdb",
        "getrandom",
        "zenoh-link",
        "hydris-sdk",
    ] {
        let dep = format!("[dependencies]\n{banned} = {{ path = \"../../ext/{banned}\" }}\n");
        let banned_toml = format!("ext/{banned}/Cargo.toml");
        let banned_lib = format!("ext/{banned}/src/lib.rs");
        let manifest = fixture(
            &format!("sim-ban-{banned}"),
            &[
                ("crates/mx-sim/Cargo.toml", &package("mx-sim", &dep)),
                ("crates/mx-sim/src/lib.rs", ""),
                (&banned_toml, &package(banned, "")),
                (&banned_lib, ""),
            ],
        );
        assert_violation(&manifest, &["mx-sim", "règle 3", banned]);
    }
}

#[test]
fn sim_allows_serde_and_core_dependencies() {
    let deps = "[dependencies]\n\
                serde = { path = \"../../ext/serde\" }\n\
                mx-core = { path = \"../mx-core\" }\n\
                mx-store-mem = { path = \"../mx-store-mem\" }\n\
                mx-transport-sim = { path = \"../mx-transport-sim\" }\n";
    let manifest = fixture(
        "sim-allowed",
        &[
            ("crates/mx-sim/Cargo.toml", &package("mx-sim", deps)),
            ("crates/mx-sim/src/lib.rs", ""),
            ("crates/mx-core/Cargo.toml", &package("mx-core", "")),
            ("crates/mx-core/src/lib.rs", ""),
            (
                "crates/mx-store-mem/Cargo.toml",
                &package("mx-store-mem", ""),
            ),
            ("crates/mx-store-mem/src/lib.rs", ""),
            (
                "crates/mx-transport-sim/Cargo.toml",
                &package("mx-transport-sim", ""),
            ),
            ("crates/mx-transport-sim/src/lib.rs", ""),
            ("ext/serde/Cargo.toml", &package("serde", "")),
            ("ext/serde/src/lib.rs", ""),
        ],
    );
    let output = check_deps(&["--manifest-path", &manifest]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn unclassified_workspace_crate_fails_when_core_required() {
    let manifest = fixture(
        "unclassified-crate",
        &[
            ("crates/mx-mystery/Cargo.toml", &package("mx-mystery", "")),
            ("crates/mx-mystery/src/lib.rs", ""),
        ],
    );
    let output = check_deps(&["--manifest-path", &manifest, "--require-core"]);
    let stderr = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("`mx-mystery`"), "{stderr}");
    assert!(stderr.contains("crate non classifié"), "{stderr}");
}

/// `mx-store-mem` est une dépendance de test de `mx-engine` (D-121) et de `mx-dag`, et d'aucun
/// autre crate du cœur.
#[test]
fn rule_2_admits_the_memory_store_for_the_engine_and_the_journal_only() {
    let dev = "[dev-dependencies]\nmx-store-mem = { path = \"../mx-store-mem\" }\n";
    let files = |krate: &str| {
        [
            (format!("crates/{krate}/Cargo.toml"), package(krate, dev)),
            (format!("crates/{krate}/src/lib.rs"), String::new()),
            (
                "crates/mx-store-mem/Cargo.toml".to_owned(),
                package("mx-store-mem", ""),
            ),
            ("crates/mx-store-mem/src/lib.rs".to_owned(), String::new()),
        ]
    };
    let build = |name: &str, krate: &str| {
        let owned = files(krate);
        let borrowed: Vec<(&str, &str)> = owned
            .iter()
            .map(|(path, content)| (path.as_str(), content.as_str()))
            .collect();
        fixture(name, &borrowed)
    };
    for krate in ["mx-engine", "mx-dag"] {
        let manifest = build(&format!("rule2-{krate}"), krate);
        let output = check_deps(&["--manifest-path", &manifest]);
        assert!(output.status.success(), "{krate} : {}", stderr(&output));
    }
    let registry = build("rule2-registry", "mx-registry");
    assert_violation(&registry, &["mx-registry", "règle 2", "mx-store-mem"]);
}
