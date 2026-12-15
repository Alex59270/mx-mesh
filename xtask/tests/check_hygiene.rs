//! `check-hygiene` jugé sur son code de sortie, contre le vrai workspace et contre des
//! workspaces d'essai violant chacun une règle d'hygiène (`docs/agents/rust.md`).

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn check_hygiene(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("check-hygiene")
        .args(args)
        .output()
        .expect("lancement de xtask")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn fixture(name: &str, files: &[(&str, &str)]) -> String {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("hygiene-{name}"));
    if root.exists() {
        fs::remove_dir_all(&root).expect("nettoyage du workspace d'essai");
    }
    let manifest = "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n\
                    [workspace.lints.rust]\nunsafe_code = \"forbid\"\n";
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

fn package(name: &str, with_lints: bool, extra: &str) -> String {
    let lints = if with_lints {
        "[lints]\nworkspace = true\n"
    } else {
        ""
    };
    format!("[package]\nname = \"{name}\"\nversion = \"0.0.1\"\nedition = \"2021\"\n{lints}{extra}")
}

fn assert_violation(manifest: &str, expected: &[&str]) {
    let output = check_hygiene(&["--manifest-path", manifest]);
    let stderr = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    for fragment in expected {
        assert!(
            stderr.contains(fragment),
            "`{fragment}` absent de :\n{stderr}"
        );
    }
}

fn assert_passes(manifest: &str) {
    let output = check_hygiene(&["--manifest-path", manifest]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn current_workspace_passes() {
    let output = check_hygiene(&[]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn missing_workspace_lints_fails() {
    let manifest = fixture(
        "no-lints",
        &[
            ("crates/mx-core/Cargo.toml", &package("mx-core", false, "")),
            ("crates/mx-core/src/lib.rs", "#![forbid(unsafe_code)]\n"),
        ],
    );
    assert_violation(&manifest, &["mx-core", "[lints] workspace = true"]);
}

#[test]
fn inline_workspace_lints_passes() {
    let toml = "lints.workspace = true\n[package]\nname = \"mx-core\"\n\
                version = \"0.0.1\"\nedition = \"2021\"\n";
    let manifest = fixture(
        "inline-lints",
        &[
            ("crates/mx-core/Cargo.toml", toml),
            (
                "crates/mx-core/src/lib.rs",
                "#![no_std]\n#![forbid(unsafe_code)]\n",
            ),
        ],
    );
    assert_passes(&manifest);
}

#[test]
fn missing_forbid_unsafe_code_fails() {
    for (case, target, source) in [
        ("lib", "src/lib.rs", "pub fn f() {}\n"),
        ("bin", "src/main.rs", "fn main() {}\n"),
    ] {
        let target_path = format!("crates/mx-core/{target}");
        let manifest = fixture(
            &format!("no-forbid-{case}"),
            &[
                ("crates/mx-core/Cargo.toml", &package("mx-core", true, "")),
                (&target_path, source),
            ],
        );
        assert_violation(&manifest, &["mx-core", "#![forbid(unsafe_code)]", target]);
    }
}

#[test]
fn core_crate_forbids_std_io_clock_os_apis_outside_tests() {
    for (case, snippet, module) in [
        ("use-fs", "use std::fs::read;\n", "fs"),
        ("use-leading-colon", "use ::std::net::TcpStream;\n", "net"),
        ("use-glob", "use std::*;\n", "*"),
        ("use-glob-leading-colon", "use ::std::*;\n", "*"),
        (
            "use-group",
            "use std::{collections::BTreeMap, time::Instant};\n",
            "time",
        ),
        (
            "expr-thread",
            "pub fn f() { std::thread::yield_now(); }\n",
            "thread",
        ),
        (
            "type-process",
            "pub fn f() -> Option<std::process::ExitCode> { None }\n",
            "process",
        ),
        (
            "macro-env",
            "pub fn f() { let _ = format!(\"{:?}\", std::env::args()); }\n",
            "env",
        ),
    ] {
        let source = format!("#![forbid(unsafe_code)]\n{snippet}");
        let manifest = fixture(
            &format!("core-std-{case}"),
            &[
                ("crates/mx-core/Cargo.toml", &package("mx-core", true, "")),
                ("crates/mx-core/src/lib.rs", &source),
            ],
        );
        assert_violation(
            &manifest,
            &[
                "mx-core",
                "sans-I/O",
                &format!("std::{module}"),
                "src/lib.rs",
            ],
        );
    }
}

#[test]
fn core_crate_allows_std_apis_in_test_code() {
    let lib = "#![no_std]\n\
               #![forbid(unsafe_code)]\n\
               #[cfg(test)]\n\
               mod helper;\n\
               #[cfg(test)]\n\
               mod tests {\n\
                   use std::time::Instant;\n\
                   fn f() { let _ = Instant::now(); }\n\
               }\n\
               #[test]\n\
               fn unit() { let _ = std::env::vars(); }\n";
    let manifest = fixture(
        "core-std-tests-ok",
        &[
            ("crates/mx-core/Cargo.toml", &package("mx-core", true, "")),
            ("crates/mx-core/src/lib.rs", lib),
            ("crates/mx-core/src/helper.rs", "use std::fs::read;\n"),
            ("crates/mx-core/tests/it.rs", "use std::process::Command;\n"),
        ],
    );
    assert_passes(&manifest);
}

#[test]
fn mx_sim_forbids_clock_and_os_apis_but_allows_fs_and_env() {
    for module in ["time", "thread", "process", "net"] {
        let source = format!("#![forbid(unsafe_code)]\nuse std::{module};\n");
        let manifest = fixture(
            &format!("sim-forbid-{module}"),
            &[
                ("crates/mx-sim/Cargo.toml", &package("mx-sim", true, "")),
                ("crates/mx-sim/src/lib.rs", &source),
            ],
        );
        assert_violation(
            &manifest,
            &["mx-sim", "sans-I/O", &format!("std::{module}")],
        );
    }

    let allowed = "#![forbid(unsafe_code)]\n\
                   use std::env;\n\
                   use std::fs;\n\
                   pub fn load() { let _ = (env::args(), fs::read_to_string(\"a\")); }\n";
    let manifest = fixture(
        "sim-allow-fs-env",
        &[
            ("crates/mx-sim/Cargo.toml", &package("mx-sim", true, "")),
            ("crates/mx-sim/src/lib.rs", allowed),
        ],
    );
    assert_passes(&manifest);
}

#[test]
fn order_handler_non_empty_trait_or_impl_fails() {
    let non_empty = "#![forbid(unsafe_code)]\npub trait OrderHandler { fn execute(&self); }\n";
    let manifest = fixture(
        "order-non-empty",
        &[
            ("crates/mx-ports/Cargo.toml", &package("mx-ports", true, "")),
            ("crates/mx-ports/src/lib.rs", non_empty),
        ],
    );
    assert_violation(&manifest, &["mx-ports", "OrderHandler", "vide"]);

    let impl_in_test = "struct Dummy;\nimpl mx_ports::OrderHandler for Dummy {}\n";
    let manifest = fixture(
        "order-impl",
        &[
            ("crates/mx-core/Cargo.toml", &package("mx-core", true, "")),
            ("crates/mx-core/src/lib.rs", "#![forbid(unsafe_code)]\n"),
            ("crates/mx-core/tests/it.rs", impl_in_test),
        ],
    );
    assert_violation(&manifest, &["mx-core", "OrderHandler", "tests/it.rs:2"]);
}

#[test]
fn forbidden_comments_fail_in_src_and_tests() {
    for (case, path, content, expected) in [
        (
            "decision-ref",
            "crates/mx-core/src/lib.rs",
            "#![forbid(unsafe_code)]\n// Voir D-039 pour la raison.\n",
            "D-039",
        ),
        (
            "decision-ref-in-tests",
            "crates/mx-core/tests/it.rs",
            "// Conforme à D-010.\n",
            "D-010",
        ),
        (
            "decision-ref-in-examples",
            "crates/mx-core/examples/demo.rs",
            "// Voir D-042.\n",
            "D-042",
        ),
        (
            "banner-in-benches",
            "crates/mx-core/benches/perf.rs",
            "// ---- Bench ----\n",
            "bandeau",
        ),
        (
            "statut-line",
            "crates/mx-core/src/lib.rs",
            "#![forbid(unsafe_code)]\n/// Statut : en cours.\npub fn f() {}\n",
            "Statut :",
        ),
        (
            "statut-blockquote",
            "crates/mx-core/src/lib.rs",
            "//! > Statut : en cours\n#![forbid(unsafe_code)]\n",
            "Statut :",
        ),
        (
            "statut-lowercase",
            "crates/mx-core/src/lib.rs",
            "#![forbid(unsafe_code)]\n/* statut: brouillon */\n",
            "Statut :",
        ),
        (
            "banner-dash",
            "crates/mx-core/src/lib.rs",
            "#![forbid(unsafe_code)]\n// ---- Section ----\n",
            "bandeau",
        ),
        (
            "banner-eq",
            "crates/mx-core/src/lib.rs",
            "#![forbid(unsafe_code)]\n// ========\n",
            "bandeau",
        ),
    ] {
        let mut files = vec![
            ("crates/mx-core/Cargo.toml", package("mx-core", true, "")),
            (
                "crates/mx-core/src/lib.rs",
                "#![forbid(unsafe_code)]\n".to_owned(),
            ),
        ];
        if path == "crates/mx-core/src/lib.rs" {
            files[1].1 = content.to_owned();
        } else {
            files.push((path, content.to_owned()));
        }
        let refs: Vec<(&str, &str)> = files.iter().map(|(p, c)| (*p, c.as_str())).collect();
        let manifest = fixture(&format!("comment-{case}"), &refs);
        assert_violation(&manifest, &["mx-core", "commentaire interdit", expected]);
    }
}

#[test]
fn strings_markdown_tables_and_normal_comments_pass() {
    let source = r####"//! Tableau documenté :
//! | Colonne | Valeur |
//! |---|---|
//! | A | B |
#![no_std]
#![forbid(unsafe_code)]

/// Résumé concis.
/// ---
pub fn ok<'a>(s: &'a str) -> &'a str {
    // Le statut est vérifié ailleurs.
    let _ = "D-039 // ---- Statut: ok";
    let _ = r#"/* D-039 */ // ===="#;
    let _ = '"';
    s
}
"####;
    let manifest = fixture(
        "comments-allowed",
        &[
            ("crates/mx-core/Cargo.toml", &package("mx-core", true, "")),
            ("crates/mx-core/src/lib.rs", source),
        ],
    );
    assert_passes(&manifest);
}

#[test]
fn library_error_enums_and_public_returns_forbid_string_and_dyn_error() {
    for (case, snippet, expected) in [
        (
            "enum-string",
            "pub enum FooError { Bad(String) }\n",
            "`String`",
        ),
        (
            "enum-dyn-error",
            "pub enum BarError { Other(Box<dyn std::error::Error>) }\n",
            "`dyn Error`",
        ),
        (
            "pub-fn-dyn-error",
            "pub fn run() -> Result<(), Box<dyn std::error::Error + Send + Sync>> { Ok(()) }\n",
            "`dyn Error`",
        ),
        (
            "pub-method-dyn-error",
            "pub struct S;\nimpl S { pub fn run(&self) -> Result<(), Box<dyn std::error::Error>> { Ok(()) } }\n",
            "`dyn Error`",
        ),
    ] {
        let source = format!("#![forbid(unsafe_code)]\n{snippet}");
        let manifest = fixture(
            &format!("err-{case}"),
            &[
                ("crates/mx-core/Cargo.toml", &package("mx-core", true, "")),
                ("crates/mx-core/src/lib.rs", &source),
            ],
        );
        assert_violation(&manifest, &["mx-core", "erreurs de bibliothèque", expected]);
    }
}

#[test]
fn store_error_backend_and_non_library_crates_pass() {
    let ports = "#![no_std]\n\
                 #![forbid(unsafe_code)]\n\
                 pub enum StoreError { Corrupted, Backend(String) }\n";
    let matrix = "#![forbid(unsafe_code)]
                  pub enum FacadeError { Message(String) }
                  pub fn run() -> Result<(), Box<dyn std::error::Error>> { Ok(()) }
";
    let core_test_only = "#![no_std]\n\
                          #![forbid(unsafe_code)]\n\
                          #[cfg(test)]\n\
                          pub fn helper() -> Result<(), Box<dyn std::error::Error>> { Ok(()) }\n";
    let manifest = fixture(
        "err-allowed",
        &[
            ("crates/mx-ports/Cargo.toml", &package("mx-ports", true, "")),
            ("crates/mx-ports/src/lib.rs", ports),
            ("crates/matrix/Cargo.toml", &package("matrix", true, "")),
            ("crates/matrix/src/lib.rs", matrix),
            ("crates/mx-core/Cargo.toml", &package("mx-core", true, "")),
            ("crates/mx-core/src/lib.rs", core_test_only),
        ],
    );
    assert_passes(&manifest);
}

#[test]
fn mx_sim_error_enums_and_public_returns_forbid_string_and_dyn_error() {
    for (case, snippet, expected) in [
        (
            "enum-string",
            "pub enum SimError { Enrolment(String) }
",
            "`String`",
        ),
        (
            "pub-fn-dyn-error",
            "pub fn run() -> Result<(), Box<dyn std::error::Error>> { Ok(()) }
",
            "`dyn Error`",
        ),
    ] {
        let source = format!(
            "#![forbid(unsafe_code)]
{snippet}"
        );
        let manifest = fixture(
            &format!("err-sim-{case}"),
            &[
                ("crates/mx-sim/Cargo.toml", &package("mx-sim", true, "")),
                ("crates/mx-sim/src/lib.rs", &source),
            ],
        );
        assert_violation(&manifest, &["mx-sim", "erreurs de bibliothèque", expected]);
    }
}

#[test]
fn mx_registry_theatre_error_exceptions_pass_and_other_variants_fail() {
    let allowed = "#![no_std]\n\
                   #![forbid(unsafe_code)]\n\
                   pub enum RegistryError {\n\
                       ForeignTheatre(String),\n\
                       MismatchedTheatre { expected: String, found: String },\n\
                   }\n";
    let manifest = fixture(
        "err-registry-allowed",
        &[
            (
                "crates/mx-registry/Cargo.toml",
                &package("mx-registry", true, ""),
            ),
            ("crates/mx-registry/src/lib.rs", allowed),
        ],
    );
    assert_passes(&manifest);

    let forbidden = "#![forbid(unsafe_code)]\n\
                     pub enum RegistryError {\n\
                         ForeignTheatre(String),\n\
                         Other(String),\n\
                     }\n";
    let manifest = fixture(
        "err-registry-forbidden",
        &[
            (
                "crates/mx-registry/Cargo.toml",
                &package("mx-registry", true, ""),
            ),
            ("crates/mx-registry/src/lib.rs", forbidden),
        ],
    );
    assert_violation(
        &manifest,
        &[
            "mx-registry",
            "erreurs de bibliothèque",
            "`String`",
            "RegistryError::Other",
        ],
    );
}

#[test]
fn missing_core_crate_fails_when_required() {
    let manifest = fixture(
        "missing-core",
        &[
            ("crates/mx-core/Cargo.toml", &package("mx-core", true, "")),
            (
                "crates/mx-core/src/lib.rs",
                "#![no_std]\n#![forbid(unsafe_code)]\n",
            ),
        ],
    );
    let output = check_hygiene(&["--manifest-path", &manifest, "--require-core"]);
    let stderr = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("`mx-engine`"), "{stderr}");
    assert!(stderr.contains("absent du workspace"), "{stderr}");
}

#[test]
fn missing_no_std_in_core_crate_fails_and_non_core_passes() {
    for (case, source) in [
        ("absent", "#![forbid(unsafe_code)]\n"),
        (
            "cfg-attr",
            "#![cfg_attr(not(test), no_std)]\n#![forbid(unsafe_code)]\n",
        ),
    ] {
        let manifest = fixture(
            &format!("no-std-{case}"),
            &[
                ("crates/mx-core/Cargo.toml", &package("mx-core", true, "")),
                ("crates/mx-core/src/lib.rs", source),
            ],
        );
        assert_violation(&manifest, &["mx-core", "#![no_std]", "src/lib.rs"]);
    }

    let non_core = fixture(
        "non-core-std-ok",
        &[
            ("crates/mx-sim/Cargo.toml", &package("mx-sim", true, "")),
            ("crates/mx-sim/src/lib.rs", "#![forbid(unsafe_code)]\n"),
        ],
    );
    assert_passes(&non_core);
}

#[test]
fn core_crate_forbids_hash_collections_outside_tests() {
    for (case, snippet, collection) in [
        ("use-hashmap", "use std::collections::HashMap;\n", "HashMap"),
        (
            "use-hashset-group",
            "use std::collections::{BTreeMap, HashSet};\n",
            "HashSet",
        ),
        (
            "path-hashmap",
            "pub fn f() -> Option<std::collections::HashMap<u8, u8>> { None }\n",
            "HashMap",
        ),
        (
            "macro-hashset",
            "pub fn f() { let _ = stringify!(HashSet); }\n",
            "HashSet",
        ),
    ] {
        let source = format!("#![no_std]\n#![forbid(unsafe_code)]\n{snippet}");
        let manifest = fixture(
            &format!("core-hash-{case}"),
            &[
                (
                    "crates/mx-crypto/Cargo.toml",
                    &package("mx-crypto", true, ""),
                ),
                ("crates/mx-crypto/src/lib.rs", &source),
            ],
        );
        assert_violation(
            &manifest,
            &["mx-crypto", "no_std", collection, "src/lib.rs"],
        );
    }

    let allowed = "#![no_std]\n\
                   #![forbid(unsafe_code)]\n\
                   #[cfg(test)]\n\
                   mod tests {\n\
                       use std::collections::{HashMap, HashSet};\n\
                       fn f() { let _: HashMap<u8, u8> = HashMap::new(); let _: HashSet<u8> = HashSet::new(); }\n\
                   }\n";
    let manifest = fixture(
        "core-hash-tests-ok",
        &[
            (
                "crates/mx-crypto/Cargo.toml",
                &package("mx-crypto", true, ""),
            ),
            ("crates/mx-crypto/src/lib.rs", allowed),
            (
                "crates/mx-crypto/tests/it.rs",
                "use std::collections::HashMap;\n",
            ),
        ],
    );
    assert_passes(&manifest);
}
