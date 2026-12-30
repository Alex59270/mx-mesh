//! Mutation (#207, #260) : `mutants-diff.sh` et `mutants-full.sh` tirent la liste des crates de
//! `xtask mutated-packages`, qui lit les listes de `xtask/src/rules.rs` (D-111). La campagne
//! complète mute `CORE` et `MUTATION_EXTRA` ; le diff d'une PR (`--diff`) ajoute
//! `MUTATION_DIFF_ONLY`.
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
        .map(str::to_owned)
        .collect()
}

fn mutated_of_rules() -> Vec<String> {
    let mut names = names_of("const CORE");
    names.extend(names_of("const MUTATION_EXTRA"));
    names
}

fn mutated_packages() -> Vec<String> {
    packages_of(&["mutated-packages"])
}

fn packages_of(args: &[&str]) -> Vec<String> {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(args)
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
fn la_sortie_sans_option_reste_la_liste_de_la_campagne_complete() {
    let listed = mutated_packages();
    assert_eq!(listed, mutated_of_rules());
    assert!(!listed.iter().any(|name| name == "mx-node"), "{listed:?}");
}

#[test]
fn la_liste_du_diff_est_la_liste_complete_plus_mx_node() {
    let mut expected = mutated_packages();
    expected.push("mx-node".to_owned());
    assert_eq!(packages_of(&["mutated-packages", "--diff"]), expected);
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
fn matrix_est_mute_sans_entrer_dans_le_core() {
    assert!(mutated_packages().iter().any(|name| name == "matrix"));
    assert!(!names_of("const CORE").iter().any(|name| name == "matrix"));
}

#[test]
fn les_deux_scripts_lisent_la_liste_partagee_sans_la_recopier() {
    for script in ["scripts/mutants-diff.sh", "scripts/mutants-full.sh"] {
        let text = read(script);
        assert!(text.contains("mutated-packages"), "{script}");
        for name in mutated_of_rules() {
            let quoted = format!("\"{name}\"");
            assert!(!text.contains(&quoted), "{script} recopie {name}");
        }
        assert!(!text.contains("\"mx-"), "{script} recopie un crate");
    }
}

#[test]
fn la_campagne_complete_ne_mute_pas_mx_node() {
    let (ok, stdout, stderr) = run("scripts/mutants-full.sh", &["--dry-run"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("--package mx-core"), "{stdout}");
    assert!(!stdout.contains("mx-node"), "{stdout}");
}

#[test]
fn les_listes_de_mutation_ne_se_recoupent_pas() {
    let diff_only = names_of("const MUTATION_DIFF_ONLY");
    assert!(!diff_only.is_empty());
    let mut names = mutated_of_rules();
    names.extend(diff_only);
    let count = names.len();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), count, "{names:?}");
}

#[test]
fn chaque_nom_de_la_liste_du_diff_est_un_crate_du_workspace() {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--no-deps", "--format-version", "1", "--locked"])
        .current_dir(repository())
        .output()
        .expect("cargo metadata");
    assert!(output.status.success());
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    let members: Vec<&str> = metadata["packages"]
        .as_array()
        .expect("packages")
        .iter()
        .filter_map(|package| package["name"].as_str())
        .collect();
    let listed = packages_of(&["mutated-packages", "--diff"]);
    assert!(!listed.is_empty());
    for name in listed {
        assert!(members.contains(&name.as_str()), "{name} : {members:?}");
    }
}

#[test]
fn les_scripts_ne_recopient_pas_la_liste_du_diff() {
    for script in ["scripts/mutants-diff.sh", "scripts/mutants-full.sh"] {
        let text = read(script);
        for name in names_of("const MUTATION_DIFF_ONLY") {
            assert!(!text.contains(&name), "{script} recopie {name}");
        }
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

fn git(directory: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=essai",
            "-c",
            "user.email=essai@exemple.test",
        ])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(directory)
        .status()
        .expect("lancement de git");
    assert!(status.success(), "git {args:?}");
}

/// `mutants-diff.sh` dans un dépôt d'essai dont le dernier commit change `changed`, avec un faux
/// `cargo` : `mutants --list` y écrit `listed` puis sort avec `list_status`.
fn diff_run(
    name: &str,
    changed: &str,
    listed: &str,
    list_status: u8,
    shard: Option<&str>,
) -> (bool, String, String) {
    let root = std::env::temp_dir().join(format!("mx-mutants-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let fake = root.join("faux");
    fs::create_dir_all(&fake).expect("dossier");
    fs::create_dir_all(root.join("scripts")).expect("dossier");
    let script = root.join("scripts/mutants-diff.sh");
    fs::copy(repository().join("scripts/mutants-diff.sh"), script).expect("copie");
    let cargo = format!(
        "#!/usr/bin/env sh\n\
         case \"$*\" in\n\
         *\"mutated-packages --diff\"*) echo mx-core; echo mx-node ;;\n\
         *mutated-packages*) echo mx-core ;;\n\
         *--list*) printf '%s\\n' \"$*\" >>appels; printf '{listed}'; exit {list_status} ;;\n\
         *) echo \"MUTATION $*\" ;;\n\
         esac\n"
    );
    fs::write(fake.join("cargo"), cargo).expect("faux cargo");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(fake.join("cargo"), fs::Permissions::from_mode(0o755)).expect("droits");
    }
    git(&root, &["init", "-q"]);
    git(&root, &["add", "scripts"]);
    git(&root, &["commit", "-qm", "base"]);
    git(&root, &["tag", "base"]);
    fs::write(root.join(changed), "// essai\n").expect("changement");
    git(&root, &["add", changed]);
    git(&root, &["commit", "-qm", "changement"]);

    let path = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(fake).chain(std::env::split_paths(&path)))
        .expect("PATH");
    let output = Command::new("bash")
        .args(["scripts/mutants-diff.sh", "base"])
        .args(shard)
        .env("PATH", path)
        .current_dir(&root)
        .output()
        .expect("lancement de bash");
    let calls = fs::read_to_string(root.join("appels")).unwrap_or_default();
    fs::remove_dir_all(&root).expect("retrait");
    let stdout = String::from_utf8(output.stdout).expect("UTF-8");
    (output.status.success(), stdout, calls)
}

const NOTHING_TRIED: &str = "aucun mutant essayé alors que 1 fichier(s) Rust changent";
const MUTANT: &str = "src/lib.rs:1:1: replace f with ()";

#[test]
fn a_rust_change_without_any_mutant_is_announced_as_a_warning() {
    for (name, shard) in [("seul", None), ("premiere", Some("0/8"))] {
        let (ok, stdout, calls) = diff_run(name, "a.rs", "", 0, shard);
        assert!(ok, "{stdout}");
        let warning = format!("::warning title=mutants::{NOTHING_TRIED}");
        assert!(stdout.contains(&warning), "{shard:?} : {stdout}");
        assert!(stdout.contains("MUTATION"), "{stdout}");
        assert!(calls.contains("--in-diff"), "{calls}");
        assert!(calls.contains("--package mx-core"), "{calls}");
        assert!(!calls.contains("--shard"), "{calls}");
    }
}

#[test]
fn mutants_diff_passe_mx_node_a_cargo() {
    let (ok, stdout, calls) = diff_run("mx-node", "a.rs", MUTANT, 0, None);
    assert!(ok, "{stdout}");
    let launched = stdout.lines().find(|line| line.starts_with("MUTATION"));
    assert!(
        launched.is_some_and(|line| line.contains("--package mx-node")),
        "{stdout}"
    );
    assert!(calls.contains("--package mx-node"), "{calls}");
}

#[test]
fn le_message_sans_mutant_cite_la_liste_du_diff() {
    let (ok, stdout, _) = diff_run("message", "a.rs", "", 0, None);
    assert!(ok, "{stdout}");
    assert!(
        stdout.contains("(crates mutés : mx-core mx-node)"),
        "{stdout}"
    );
}

/// Une seule annotation pour les huit parts, mais chaque journal le dit.
#[test]
fn the_other_shards_say_it_without_a_second_warning() {
    let (ok, stdout, _) = diff_run("autre", "a.rs", "", 0, Some("3/8"));
    assert!(ok, "{stdout}");
    assert!(stdout.contains(NOTHING_TRIED), "{stdout}");
    assert!(!stdout.contains("::warning"), "{stdout}");
}

#[test]
fn nothing_is_announced_when_a_mutant_exists_or_no_rust_file_changes() {
    for (name, changed, listed) in [("mutant", "a.rs", MUTANT), ("sans-rust", "a.toml", "")] {
        let (ok, stdout, _) = diff_run(name, changed, listed, 0, Some("0/8"));
        assert!(ok, "{stdout}");
        assert!(!stdout.contains("aucun mutant"), "{name} : {stdout}");
        assert!(stdout.contains("MUTATION"), "{stdout}");
    }
}

#[test]
fn a_listing_that_fails_fails_the_job() {
    let (ok, stdout, _) = diff_run("panne", "a.rs", "", 1, Some("0/8"));
    assert!(!ok, "{stdout}");
    assert!(!stdout.contains("MUTATION"), "{stdout}");
}
