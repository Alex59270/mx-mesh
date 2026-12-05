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
    fixture_files(name, krate, &[(target, source)])
}

/// Comme `fixture`, avec plusieurs fichiers sous `crates/<krate>/`.
fn fixture_files(name: &str, krate: &str, extra: &[(&str, &str)]) -> String {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if root.exists() {
        fs::remove_dir_all(&root).expect("nettoyage du workspace d'essai");
    }
    let manifest =
        format!("[package]\nname = \"{krate}\"\nversion = \"0.0.1\"\nedition = \"2021\"\n");
    let mut files = vec![
        (
            "Cargo.toml".to_owned(),
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n".to_owned(),
        ),
        (format!("crates/{krate}/Cargo.toml"), manifest),
    ];
    for (target, source) in extra {
        files.push((format!("crates/{krate}/{target}"), (*source).to_owned()));
    }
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
    for (case, source, count) in [
        (
            "warn",
            format!("#![cfg_attr(not(test), warn({all}))]\n"),
            18,
        ),
        ("always", format!("#![deny({all})]\n"), 9),
        (
            "outer",
            format!("#[cfg_attr(not(test), deny({all}))]\nmod m {{}}\n"),
            9,
        ),
        (
            "other-cfg",
            format!("#![cfg_attr(debug_assertions, deny({all}))]\n"),
            9,
        ),
    ] {
        let (code, stderr) = core_lib(&format!("lints-{case}"), &source);
        assert_eq!(code, Some(1), "{case} : {stderr}");
        assert!(
            stderr.contains(&format!("{count} violation(s)")),
            "{case} : {stderr}"
        );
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
fn forbid_counts_as_deny() {
    let source = format!("#![cfg_attr(not(test), forbid({}))]\n", paths(&LINTS));
    let (code, stderr) = core_lib("lints-forbid", &source);
    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn allow_or_warn_of_a_denied_lint_fails_wherever_it_is() {
    let block = lib_with(&LINTS);
    for (case, lib, sub) in [
        ("root-allow", "#![allow(clippy::unwrap_used)]\n", ""),
        (
            "root-cfg-attr",
            "#![cfg_attr(not(test), allow(clippy::panic))]\n",
            "",
        ),
        ("root-warn", "#![warn(clippy::todo)]\n", ""),
        (
            "item",
            "#[allow(clippy::as_conversions, reason = \"x\")]\nfn f() {}\n",
            "",
        ),
        (
            "statement",
            "fn f() { #[allow(clippy::indexing_slicing)] let _ = 1; }\n",
            "",
        ),
        (
            "inline-module",
            "mod m { #![allow(clippy::unreachable)] }\n",
            "",
        ),
        (
            "file-module",
            "mod sub;\n",
            "#![allow(clippy::arithmetic_side_effects)]\n",
        ),
        (
            "nested-cfg-attr",
            "#[cfg_attr(feature = \"x\", warn(clippy::expect_used))]\nfn f() {}\n",
            "",
        ),
    ] {
        let source = format!("{block}{lib}");
        let manifest = fixture_files(
            &format!("lints-{case}"),
            "mx-core",
            &[("src/lib.rs", &source), ("src/sub.rs", sub)],
        );
        let (code, stderr) = run(&manifest);
        assert_eq!(code, Some(1), "{case} : {stderr}");
        assert!(stderr.contains("`mx-core`"), "{case} : {stderr}");
        assert!(stderr.contains("1 violation(s)"), "{case} : {stderr}");
    }
}

#[test]
fn expect_with_a_reason_and_unrelated_allows_pass() {
    let source = format!(
        "{}#[expect(clippy::unwrap_used, reason = \"essai\")]\nfn f() {{}}\n\
         #[allow(dead_code)]\nfn g() {{}}\n",
        lib_with(&LINTS)
    );
    let (code, stderr) = core_lib("lints-expect", &source);
    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn a_missing_core_crate_fails_when_required() {
    let manifest = fixture(
        "lints-missing-core",
        "mx-core",
        "src/lib.rs",
        &lib_with(&LINTS),
    );
    let output = check(&["--manifest-path", &manifest, "--require-core"]);
    let stderr = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("`mx-engine`"), "{stderr}");
    assert!(stderr.contains("absent du workspace"), "{stderr}");
    assert!(!stderr.contains("`mx-core`"), "{stderr}");
}

#[test]
fn a_crate_outside_the_core_is_not_checked() {
    let manifest = fixture("lints-outside", "mx-sim", "src/lib.rs", "");
    let (code, stderr) = run(&manifest);
    assert_eq!(code, Some(0), "{stderr}");
}

#[test]
fn allow_or_warn_of_broad_lint_groups_fails() {
    let block = lib_with(&LINTS);
    for (case, snippet, expected_lint) in [
        (
            "allow-warnings",
            "#[allow(warnings)]\nfn f() {}\n",
            "warnings",
        ),
        (
            "allow-clippy-all",
            "#[allow(clippy::all)]\nfn f() {}\n",
            "clippy::all",
        ),
        (
            "allow-clippy-restriction",
            "#[allow(clippy::restriction)]\nfn f() {}\n",
            "clippy::restriction",
        ),
        (
            "cfg-attr-warn-warnings",
            "#[cfg_attr(not(test), warn(warnings))]\nfn f() {}\n",
            "warnings",
        ),
        (
            "inner-allow-clippy-all",
            "#![allow(clippy::all)]\n",
            "clippy::all",
        ),
        (
            "cfg-attr-allow-restriction",
            "#[cfg_attr(feature = \"x\", allow(clippy::restriction))]\nfn f() {}\n",
            "clippy::restriction",
        ),
    ] {
        let source = format!("{block}{snippet}");
        let (code, stderr) = core_lib(&format!("lints-group-{case}"), &source);
        assert_eq!(code, Some(1), "{case} : {stderr}");
        assert!(stderr.contains("`mx-core`"), "{case} : {stderr}");
        assert!(
            stderr.contains(&format!("`{expected_lint}`")),
            "{case} : {stderr}"
        );
        assert!(stderr.contains("1 violation(s)"), "{case} : {stderr}");
    }
}
