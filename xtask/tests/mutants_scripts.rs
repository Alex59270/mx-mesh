//! Mutation sur le cœur (#207) : `mutants-diff.sh` et `mutants-full.sh` tirent la liste des
//! crates de `scripts/core-packages.sh`, qui lit `CORE` de `xtask/src/rules.rs` (D-111).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(relative: &str) -> String {
    fs::read_to_string(repository().join(relative)).expect(relative)
}

fn run(script: &str, args: &[&str]) -> (bool, String, String) {
    let output = Command::new("bash")
        .arg(script)
        .args(args)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .current_dir(repository())
        .output()
        .expect("lancement de bash");
    (
        output.status.success(),
        String::from_utf8(output.stdout).expect("UTF-8"),
        String::from_utf8(output.stderr).expect("UTF-8"),
    )
}

/// Les noms entre guillemets du tableau `CORE`, lus sans passer par le script.
fn core_of_rules() -> Vec<String> {
    let rules = read("xtask/src/rules.rs");
    let start = rules.find("const CORE").expect("CORE");
    let body = &rules[start..];
    let body = &body[..body.find("];").expect("fin de CORE")];
    body.split('"')
        .skip(1)
        .step_by(2)
        .filter(|name| name.starts_with("mx-"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn la_liste_partagee_est_le_core_de_rules_rs() {
    let (ok, stdout, stderr) = run("scripts/core-packages.sh", &[]);
    assert!(ok, "{stderr}");
    let listed: Vec<String> = stdout.split_whitespace().map(str::to_owned).collect();
    assert!(listed.len() >= 10, "{listed:?}");
    assert_eq!(listed, core_of_rules());
}

#[test]
fn les_deux_scripts_lisent_la_liste_partagee_sans_la_recopier() {
    for script in ["scripts/mutants-diff.sh", "scripts/mutants-full.sh"] {
        let text = read(script);
        assert!(text.contains("core-packages.sh"), "{script}");
        assert!(!text.contains("\"mx-"), "{script} recopie un crate");
    }
}

#[test]
fn l_essai_a_blanc_affiche_la_commande_sur_chaque_crate_du_coeur() {
    let (ok, stdout, stderr) = run("scripts/mutants-full.sh", &["--dry-run", "--jobs", "3"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("cargo mutants"), "{stdout}");
    assert!(stdout.contains("--jobs 3"), "{stdout}");
    assert!(stdout.contains("target/mutants-full-"), "{stdout}");
    for name in core_of_rules() {
        assert!(stdout.contains(&format!("--package {name}")), "{name}");
    }
}

#[test]
fn un_parallelisme_invalide_est_refuse() {
    let (ok, _, stderr) = run("scripts/mutants-full.sh", &["--dry-run", "--jobs", "zéro"]);
    assert!(!ok);
    assert!(stderr.contains("--jobs"), "{stderr}");
}
