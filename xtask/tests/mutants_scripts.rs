//! Mutation (#207, #260) : `mutants-diff.sh` et `mutants-full.sh` tirent la liste des crates de
//! `xtask mutated-packages`, qui lit `CORE` et `MUTATION_EXTRA` de `xtask/src/rules.rs` (D-111).
//! `CORE` ne change pas : `mx-store-mem` n'en fait pas partie, il est seulement muté.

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

/// Les noms entre guillemets d'un tableau de `rules.rs`, lus sans passer par la commande.
fn names_of(constant: &str) -> Vec<String> {
    let rules = read("xtask/src/rules.rs");
    let start = rules.find(constant).expect(constant);
    let body = &rules[start..];
    let body = &body[..body.find("];").expect("fin du tableau")];
    body.split('"')
        .skip(1)
        .step_by(2)
        .filter(|name| name.starts_with("mx-"))
        .map(str::to_owned)
        .collect()
}

fn mutated_of_rules() -> Vec<String> {
    let mut names = names_of("const CORE");
    names.extend(names_of("const MUTATION_EXTRA"));
    names
}

fn mutated_packages() -> Vec<String> {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("mutated-packages")
        .output()
        .expect("lancement de xtask");
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .expect("UTF-8")
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

#[test]
fn la_liste_de_mutation_est_le_core_plus_les_ajouts_de_rules_rs() {
    let listed = mutated_packages();
    assert!(listed.len() >= 11, "{listed:?}");
    assert_eq!(listed, mutated_of_rules());
}

#[test]
fn mx_store_mem_est_mute_sans_entrer_dans_le_core() {
    assert!(mutated_packages().iter().any(|name| name == "mx-store-mem"));
    assert!(!names_of("const CORE")
        .iter()
        .any(|name| name == "mx-store-mem"));
}

#[test]
fn mx_store_redb_est_mute_sans_entrer_dans_le_core() {
    assert!(mutated_packages()
        .iter()
        .any(|name| name == "mx-store-redb"));
    assert!(!names_of("const CORE")
        .iter()
        .any(|name| name == "mx-store-redb"));
}

#[test]
fn les_deux_scripts_lisent_la_liste_partagee_sans_la_recopier() {
    for script in ["scripts/mutants-diff.sh", "scripts/mutants-full.sh"] {
        let text = read(script);
        assert!(text.contains("mutated-packages"), "{script}");
        assert!(!text.contains("\"mx-"), "{script} recopie un crate");
    }
}

#[test]
fn l_essai_a_blanc_affiche_la_commande_sur_chaque_crate_mute() {
    let (ok, stdout, stderr) = run("scripts/mutants-full.sh", &["--dry-run", "--jobs", "3"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("cargo mutants"), "{stdout}");
    assert!(stdout.contains("--jobs 3"), "{stdout}");
    assert!(stdout.contains("target/mutants-full-"), "{stdout}");
    for name in mutated_of_rules() {
        assert!(stdout.contains(&format!("--package {name}")), "{name}");
    }
}

#[test]
fn chaque_crate_a_sa_commande_et_son_dossier_sous_la_sortie_demandee() {
    let args = ["--dry-run", "--output", "target/reprise"];
    let (ok, stdout, stderr) = run("scripts/mutants-full.sh", &args);
    assert!(ok, "{stderr}");
    let expected: Vec<String> = mutated_of_rules()
        .iter()
        .map(|name| {
            format!("cargo mutants --jobs 4 --output target/reprise/{name} --package {name}")
        })
        .collect();
    assert_eq!(stdout.lines().collect::<Vec<_>>(), expected);
}

#[test]
fn un_parallelisme_invalide_est_refuse() {
    let (ok, _, stderr) = run("scripts/mutants-full.sh", &["--dry-run", "--jobs", "zéro"]);
    assert!(!ok);
    assert!(stderr.contains("--jobs"), "{stderr}");
}

#[test]
fn les_mutants_se_compilent_sans_informations_de_debogage() {
    for script in ["scripts/mutants-diff.sh", "scripts/mutants-full.sh"] {
        let text = read(script);
        let export = text
            .find("export CARGO_PROFILE_DEV_DEBUG=none")
            .expect(script);
        let launch = text
            .rfind("\ncargo mutants")
            .or(text.rfind("    cargo mutants"));
        assert!(launch.is_some_and(|at| export < at), "{script}");
    }
}
