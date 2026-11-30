//! `check-core-lints` jugé sur son code de sortie, contre le vrai workspace et contre des
//! workspaces d'essai dont un crate du cœur n'a pas tout le bloc de non-panique.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const LINTS: [&str; 9] = [
    "unwrap_used",
    "expect_used",
    "panic",
    "todo",
    "unimplemented",
    "unreachable",
    "indexing_slicing",
    "arithmetic_side_effects",
    "as_conversions",
];

fn check(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("check-core-lints")
        .args(args)
        .output()
        .expect("lancement de xtask")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn paths(lints: &[&str]) -> String {
    let list: Vec<String> = lints.iter().map(|lint| format!("clippy::{lint}")).collect();
    list.join(", ")
}

/// Le bloc de `docs/agents/rust.md` §2, restreint à `lints`.
fn lib_with(lints: &[&str]) -> String {
    format!(
        "#![forbid(unsafe_code)]\n#![cfg_attr(not(test), deny({}))]\n",
        paths(lints)
    )
}

/// Écrit un workspace d'essai à un seul crate, `krate`, et rend son `Cargo.toml`.
fn fixture(name: &str, krate: &str, target: &str, source: &str) -> String {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if root.exists() {
        fs::remove_dir_all(&root).expect("nettoyage du workspace d'essai");
    }
    let manifest =
        format!("[package]\nname = \"{krate}\"\nversion = \"0.0.1\"\nedition = \"2021\"\n");
    let files = [
        (
            "Cargo.toml".to_owned(),
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n".to_owned(),
        ),
        (format!("crates/{krate}/Cargo.toml"), manifest),
        (format!("crates/{krate}/{target}"), source.to_owned()),
    ];
    for (path, content) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("répertoire");
        fs::write(path, content).expect("écriture");
    }
    root.join("Cargo.toml")
        .to_str()
        .expect("chemin UTF-8")
        .to_owned()
}

fn run(manifest: &str) -> (Option<i32>, String) {
    let output = check(&["--manifest-path", manifest]);
    (output.status.code(), stderr(&output))
}

fn core_lib(name: &str, source: &str) -> (Option<i32>, String) {
    run(&fixture(name, "mx-core", "src/lib.rs", source))
}

#[test]
fn current_workspace_passes() {
    let output = check(&[]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn a_complete_block_passes() {
    let (code, stderr) = core_lib("lints-ok", &lib_with(&LINTS));
    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn a_core_crate_without_the_block_fails() {
    let (code, stderr) = core_lib("lints-none", "#![forbid(unsafe_code)]\n");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("`mx-core`"), "{stderr}");
    for lint in LINTS {
        assert!(
            stderr.contains(&format!("clippy::{lint}`")),
            "{lint} absent de :\n{stderr}"
        );
    }
}

#[test]
fn a_single_missing_lint_is_named_alone() {
    for missing in LINTS {
        let kept: Vec<&str> = LINTS.into_iter().filter(|lint| *lint != missing).collect();
        let (code, stderr) = core_lib(&format!("lints-missing-{missing}"), &lib_with(&kept));
        assert_eq!(code, Some(1), "{missing} : {stderr}");
        assert!(stderr.contains("`mx-core`"), "{stderr}");
        assert!(stderr.contains(&format!("clippy::{missing}`")), "{stderr}");
        assert!(stderr.contains("1 violation(s)"), "{missing} : {stderr}");
    }
}

#[test]
fn a_lint_that_is_not_denied_outside_tests_fails() {
    let all = paths(&LINTS);
    for (case, source) in [
        ("warn", format!("#![cfg_attr(not(test), warn({all}))]\n")),
        ("always", format!("#![deny({all})]\n")),
        (
            "outer",
            format!("#[cfg_attr(not(test), deny({all}))]\nmod m {{}}\n"),
        ),
        (
            "other-cfg",
            format!("#![cfg_attr(debug_assertions, deny({all}))]\n"),
        ),
    ] {
        let (code, stderr) = core_lib(&format!("lints-{case}"), &source);
        assert_eq!(code, Some(1), "{case} : {stderr}");
        assert!(stderr.contains("9 violation(s)"), "{case} : {stderr}");
    }
}

#[test]
fn a_block_split_over_several_attributes_passes() {
    let (first, second) = LINTS.split_at(4);
    let source = format!("{}{}", lib_with(first), lib_with(second));
    let (code, stderr) = core_lib("lints-split", &source);
    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn a_core_crate_without_lib_rs_fails() {
    let manifest = fixture("lints-no-lib", "mx-core", "src/main.rs", "fn main() {}\n");
    let (code, stderr) = run(&manifest);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("`mx-core`"), "{stderr}");
    assert!(stderr.contains("lib.rs"), "{stderr}");
}

#[test]
fn a_crate_outside_the_core_is_not_checked() {
    let manifest = fixture("lints-outside", "mx-sim", "src/lib.rs", "");
    let (code, stderr) = run(&manifest);
    assert_eq!(code, Some(0), "{stderr}");
}
