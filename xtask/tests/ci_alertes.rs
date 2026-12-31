//! Alertes de sécurité des dépendances : quand le contrôle tourne, ce qu'il contrôle et avec
//! quelles exceptions.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn checks_dependencies(paths: &[&str]) -> bool {
    let mut child = Command::new("bash")
        .arg("scripts/ci-scope.sh")
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .current_dir(repository())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("lancement de bash");
    child
        .stdin
        .take()
        .expect("entrée")
        .write_all(paths.join("\n").as_bytes())
        .expect("écriture");
    let output = child.wait_with_output().expect("sortie");
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).expect("UTF-8");
    match text.lines().find_map(|line| line.strip_prefix("deps=")) {
        Some("true") => true,
        Some("false") => false,
        other => panic!("deps : {other:?} dans {text:?}"),
    }
}

#[test]
fn a_lockfile_or_the_exception_list_triggers_the_check() {
    for path in [
        "Cargo.lock",
        "fuzz/Cargo.lock",
        "tools/mx-console/Cargo.lock",
        "tools/mesure-mcu/firmware/Cargo.lock",
        "deny.toml",
        "",
    ] {
        assert!(checks_dependencies(&[path]), "{path}");
    }
}

#[test]
fn a_change_without_dependencies_does_not_trigger_the_check() {
    for path in [
        "Cargo.toml",
        "crates/mx-sim/src/lib.rs",
        "xtask/Cargo.toml",
        "docs/PLAN.md",
        ".github/workflows/ci.yml",
        "scripts/ci.sh",
    ] {
        assert!(!checks_dependencies(&[path]), "{path}");
    }
}

const FAKE_CARGO: &str = r#"#!/usr/bin/env sh
echo "$*" >> etat/appels
[ -e etat/alerte ] && [ "$3" = "$(cat etat/alerte)" ] && exit 1
exit 0
"#;

fn write(dir: &Path, path: &str, content: &str) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().expect("parent")).expect("répertoire");
    fs::write(path, content).expect("écriture");
}

/// Dépôt jetable avec le script, les `Cargo.lock` donnés et un faux `cargo`.
fn repo(name: &str, locks: &[&str]) -> PathBuf {
    let tree = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("alertes-{name}"));
    if tree.exists() {
        fs::remove_dir_all(&tree).expect("nettoyage");
    }
    let script = fs::read_to_string(repository().join("scripts/alertes.sh")).expect("script");
    write(&tree, "scripts/alertes.sh", &script);
    write(&tree, "bin/cargo", FAKE_CARGO);
    write(&tree, "etat/appels", "");
    write(&tree, ".gitignore", "/bin/\n/etat/\n");
    for lock in locks {
        write(&tree, lock, "");
    }
    for args in [&["init", "-q"][..], &["add", "-A"]] {
        let status = Command::new("git")
            .current_dir(&tree)
            .args(args)
            .status()
            .expect("git");
        assert!(status.success());
    }
    tree
}

/// Code de sortie du script et appels reçus par `cargo`.
fn check(tree: &Path) -> (Option<i32>, Vec<String>) {
    let status = Command::new("bash")
        .current_dir(tree)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .args([
            "-c",
            r#"chmod +x bin/*; PATH="$PWD/bin:$PATH"; export PATH; exec sh scripts/alertes.sh"#,
        ])
        .status()
        .expect("lancement de bash");
    let calls = fs::read_to_string(tree.join("etat/appels")).expect("appels");
    (status.code(), calls.lines().map(str::to_owned).collect())
}

fn call(manifest: &str, config: &str) -> String {
    format!(
        "deny --manifest-path {manifest} --locked --all-features --config {config} check advisories"
    )
}

#[test]
fn every_lockfile_is_checked_and_the_exceptions_apply_to_the_root_one_only() {
    let tree = repo(
        "liste",
        &["Cargo.lock", "fuzz/Cargo.lock", "tools/a/b/Cargo.lock"],
    );
    let (code, calls) = check(&tree);
    assert_eq!(code, Some(0));
    assert_eq!(
        calls,
        [
            call("Cargo.toml", "deny.toml"),
            call("fuzz/Cargo.toml", "/dev/null"),
            call("tools/a/b/Cargo.toml", "/dev/null"),
        ]
    );
}

#[test]
fn an_alert_in_the_first_lockfile_fails_after_checking_the_others() {
    let tree = repo("alerte", &["Cargo.lock", "fuzz/Cargo.lock"]);
    write(&tree, "etat/alerte", "Cargo.toml");
    let (code, calls) = check(&tree);
    assert_eq!(code, Some(1));
    assert_eq!(calls.len(), 2);
}

#[test]
fn a_repository_without_lockfile_is_an_error_not_a_success() {
    let tree = repo("vide", &[]);
    assert_eq!(check(&tree).0, Some(1));
}

#[test]
fn the_only_exception_is_the_one_zenoh_imposes() {
    let text = fs::read_to_string(repository().join("deny.toml")).expect("deny.toml");
    assert_eq!(text.matches("RUSTSEC-").count(), 1, "{text}");
    assert!(text.contains("id = \"RUSTSEC-2026-0041\""), "{text}");
    assert!(text.contains("reason = "), "{text}");
    let tables: Vec<&str> = text.lines().filter(|line| line.starts_with('[')).collect();
    assert_eq!(tables, ["[advisories]"]);
}

fn workflow(name: &str) -> String {
    fs::read_to_string(repository().join(".github/workflows").join(name)).expect(name)
}

fn has_line(text: &str, wanted: &str) -> bool {
    text.lines().any(|line| line.trim() == wanted)
}

#[test]
fn the_check_runs_weekly_and_installs_a_fixed_cargo_deny() {
    let text = workflow("alertes.yml");
    for line in [
        "schedule:",
        "- cron: \"17 5 * * 1\"",
        "workflow_call:",
        "tool: cargo-deny@0.22.3",
        "- run: sh scripts/alertes.sh",
    ] {
        assert!(has_line(&text, line), "{line}");
    }
    assert!(!text.contains("continue-on-error"), "{text}");
    assert!(!text.contains("|| true"), "{text}");
}

#[test]
fn a_pull_request_is_checked_only_when_it_touches_dependencies() {
    let text = workflow("ci.yml");
    assert!(has_line(&text, "deps: ${{ steps.scope.outputs.deps }}"));
    let job = text
        .split_once("\n  alertes:\n")
        .expect("job")
        .1
        .lines()
        .take_while(|line| line.starts_with("   "))
        .collect::<Vec<_>>()
        .join("\n");
    for line in [
        "needs: scope",
        "if: github.event_name == 'pull_request' && needs.scope.outputs.deps == 'true'",
        "uses: ./.github/workflows/alertes.yml",
    ] {
        assert!(has_line(&job, line), "{line}");
    }
}
