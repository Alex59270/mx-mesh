//! Déclenchement et forme de la mesure de taille en classe 0.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(relative: &str) -> String {
    fs::read_to_string(repository().join(relative)).expect(relative)
}

fn measures(path: &str) -> bool {
    let mut child = Command::new("bash")
        .arg("scripts/ci-scope.sh")
        // Sous Windows, passer PATH fait trouver le bash de Git et non celui de System32.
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
        .write_all(path.as_bytes())
        .expect("écriture");
    let output = child.wait_with_output().expect("sortie");
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).expect("UTF-8");
    match text.lines().find_map(|line| line.strip_prefix("taille=")) {
        Some("true") => true,
        Some("false") => false,
        other => panic!("taille : {other:?} dans {text:?}"),
    }
}

/// Dossiers de `crates/` liés dans le firmware mesuré, d'après `cargo metadata`.
fn embedded_crates() -> BTreeSet<String> {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--locked"])
        .args(["--features", "signature"])
        .args(["--filter-platform", "thumbv7em-none-eabihf"])
        .args(["--manifest-path", "tools/mesure-mcu/firmware/Cargo.toml"])
        .current_dir(repository())
        .output()
        .expect("cargo metadata");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).expect("JSON");
    let text = |value: &Value| value.as_str().expect("texte").to_owned();
    let nodes: HashMap<String, &Value> = metadata["resolve"]["nodes"]
        .as_array()
        .expect("nœuds")
        .iter()
        .map(|node| (text(&node["id"]), node))
        .collect();

    let mut reached = BTreeSet::new();
    let mut pending = vec![text(&metadata["resolve"]["root"])];
    while let Some(id) = pending.pop() {
        if !reached.insert(id.clone()) {
            continue;
        }
        for dep in nodes[&id]["deps"].as_array().expect("dépendances") {
            let kinds = dep["dep_kinds"].as_array().expect("genres");
            if kinds
                .iter()
                .any(|kind| kind["kind"].as_str() != Some("dev"))
            {
                pending.push(text(&dep["pkg"]));
            }
        }
    }

    let crates = repository().join("crates").canonicalize().expect("crates");
    metadata["packages"]
        .as_array()
        .expect("paquets")
        .iter()
        .filter(|package| reached.contains(&text(&package["id"])))
        .filter_map(|package| {
            let manifest = PathBuf::from(text(&package["manifest_path"]))
                .canonicalize()
                .expect("manifeste");
            let inside = manifest.strip_prefix(&crates).ok()?;
            let directory = inside.components().next()?;
            Some(directory.as_os_str().to_string_lossy().into_owned())
        })
        .collect()
}

#[test]
fn exactly_the_crates_linked_in_the_firmware_trigger_the_measure() {
    let embedded = embedded_crates();
    assert!(embedded.contains("mx-engine"), "{embedded:?}");
    let mut outside = 0;
    for entry in fs::read_dir(repository().join("crates")).expect("crates") {
        let name = entry.expect("entrée").file_name();
        let name = name.to_string_lossy();
        let linked = embedded.contains(name.as_ref());
        assert_eq!(
            measures(&format!("crates/{name}/src/lib.rs")),
            linked,
            "{name}"
        );
        outside += usize::from(!linked);
    }
    assert!(outside > 0, "aucune crate hors du firmware");
}

#[test]
fn what_changes_the_size_or_its_measure_triggers_it() {
    for path in [
        "tools/mesure-mcu/mcu-core/src/runner.rs",
        "tools/mesure-mcu/firmware/Cargo.lock",
        "tools/mesure-mcu/Cargo.lock",
        "Cargo.lock",
        "Cargo.toml",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        "scripts/mesure-taille-classe0.sh",
        "scripts/ci-scope.sh",
        ".github/workflows/ci.yml",
        "",
    ] {
        assert!(measures(path), "{path}");
    }
    for path in [
        "docs/PLAN.md",
        "scripts/ci.sh",
        "fuzz/Cargo.lock",
        "xtask/src/lib.rs",
    ] {
        assert!(!measures(path), "{path}");
    }
}

#[test]
fn the_job_measures_on_main_and_on_touching_pull_requests_without_hiding_errors() {
    let workflow = read(".github/workflows/ci.yml");
    let has = |text: &str, wanted: &str| text.lines().any(|line| line.trim() == wanted);
    assert!(has(&workflow, "taille: ${{ steps.scope.outputs.taille }}"));
    let body = workflow
        .split_once("\n  mesure-taille-classe0:\n")
        .expect("job")
        .1
        .lines()
        .take_while(|line| line.starts_with("   "))
        .collect::<Vec<_>>()
        .join("\n");
    for line in [
        "needs: scope",
        "if: github.event_name == 'push' || needs.scope.outputs.taille == 'true'",
        "- run: cargo test --manifest-path tools/mesure-mcu/Cargo.toml -p mcu-gen --locked",
        "- run: sh scripts/mesure-taille-classe0.sh",
    ] {
        assert!(has(&body, line), "{line}");
    }
    assert!(!body.contains("continue-on-error"), "{body}");
    assert!(!body.contains("|| true"), "{body}");
}
