//! `check-docs` jugé sur son code de sortie, contre le dépôt réel et contre des
//! répertoires d'essai violant chaque règle documentaire.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn check_docs(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("check-docs")
        .args(args)
        .output()
        .expect("lancement de xtask")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn fixture(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("docs-{name}"));
    if root.exists() {
        fs::remove_dir_all(&root).expect("nettoyage du répertoire d'essai");
    }
    fs::create_dir_all(&root).expect("création du répertoire d'essai");
    for (path, content) in files {
        let full = root.join(path);
        fs::create_dir_all(full.parent().expect("parent")).expect("répertoire");
        fs::write(full, content).expect("écriture");
    }
    root
}

fn base_fixture(name: &str, extra: &[(&str, &str)]) -> PathBuf {
    let decisions = "# Décisions\n\n\
                     ## D-001 : décision initiale\n\n\
                     - **Statut** : acceptée\n\n\
                     ## D-002 : suite\n\n\
                     - **Statut** : acceptée (D-101 réservée)\n";
    let architecture = "# Architecture\n\n\
                        ### 4.1 Crates\n\n\
                        | Crate | Responsabilité | Dépendances autorisées | État |\n\
                        |---|---|---|---|\n\
                        | `mx-core` | cœur | `thiserror` | existe ; tranche 1 |\n\
                        | `mx-link` | liens | `mx-core` | prévu, tranche 11 |\n";
    let base: Vec<(&str, &str)> = vec![
        ("docs/DECISIONS.md", decisions),
        ("docs/ARCHITECTURE.md", architecture),
        ("docs/FORMAT.md", "# Format\n\n> Statut : normatif.\n"),
        ("GLOSSARY.md", "# Glossaire\n\nVoir D-001.\n"),
        (
            "UNDERSTANDING.md",
            "# Understanding\n\n> Statut : courant.\n\nSee D-001.\n",
        ),
        ("crates/mx-core/README.md", "# mx-core\n\nVoir D-001.\n"),
    ];
    let mut files = base;
    files.extend_from_slice(extra);
    fixture(name, &files)
}

fn assert_passes(root: &Path) {
    let output = check_docs(&["--root", root.to_str().expect("chemin UTF-8")]);
    assert!(output.status.success(), "{}", stderr(&output));
}

fn assert_violation(root: &Path, expected: &[&str]) {
    let output = check_docs(&["--root", root.to_str().expect("chemin UTF-8")]);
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
fn current_repository_passes() {
    let output = check_docs(&[]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn both_ci_scripts_run_check_docs() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("racine du dépôt");
    for (script, command) in [
        ("scripts/ci.sh", "step cargo run -p xtask -- check-docs"),
        (
            "scripts/ci.ps1",
            "Invoke-Step @('run', '-p', 'xtask', '--', 'check-docs')",
        ),
    ] {
        let content = fs::read_to_string(repo.join(script)).expect("script de CI");
        assert!(
            content.lines().any(|line| line.trim() == command),
            "{script} ne lance pas `{command}`"
        );
    }
}

#[test]
fn valid_fixture_passes() {
    let root = base_fixture("valid", &[]);
    assert_passes(&root);
}

#[test]
fn rejects_invalid_cli_arguments() {
    for args in [&["--root"][..], &["--root", "a", "b"], &["--unknown"]] {
        let output = check_docs(args);
        assert_eq!(output.status.code(), Some(2), "args {args:?}");
    }
}

#[test]
fn forbids_blake3_outside_historical_archives_and_tags() {
    for (case, path, content) in [
        ("docs-upper", "docs/PLAN.md", "Hachage par BLAKE3.\n"),
        ("glossary-lower", "GLOSSARY.md", "Hachage blake3.\n"),
        ("understanding-mixed", "UNDERSTANDING.md", "Uses Blake3.\n"),
        ("root-readme", "README.md", "Voir blake3.\n"),
        ("crate-readme", "crates/mx-core/README.md", "blake3 ici.\n"),
        (
            "fake-tag",
            "docs/PLAN.md",
            "BLAKE3 <!-- historique_faux -->\n",
        ),
        ("unclosed-tag", "docs/PLAN.md", "BLAKE3 <!-- historique\n"),
    ] {
        let root = base_fixture(&format!("blake3-bad-{case}"), &[(path, content)]);
        assert_violation(&root, &["blake3", &format!("{path}:1")]);
    }
}

#[test]
fn allows_blake3_in_historical_archives_and_tagged_lines() {
    let root = base_fixture(
        "blake3-ok",
        &[
            (
                "docs/DECISIONS.md",
                "# Décisions\n\n## D-001 : hachage\n\n- BLAKE3 initial.\n\n\
                 ## D-002 : suite\n\n- D-101 réservée\n",
            ),
            ("docs/questions/01.md", "Question sur BLAKE3.\n"),
            ("docs/brief/brief-v2.md", "Brief d'origine : blake3.\n"),
            (
                "docs/PLAN.md",
                "Ancien choix BLAKE3 <!-- historique -->.\n\
                 Autre mention blake3 <!-- historique: D-001 -->.\n\
                 | Hachage | SHA-256 | `blake3` <!-- historique : D-001 --> |\n",
            ),
        ],
    );
    assert_passes(&root);
}

#[test]
fn rejects_unknown_decision_refs_in_docs_glossary_understanding_and_crate_readmes() {
    for (case, path, content, bad_id) in [
        ("docs", "docs/PLAN.md", "Voir D-999.\n", "D-999"),
        (
            "second-on-line",
            "docs/PLAN.md",
            "Voir (D-001, D-998).\n",
            "D-998",
        ),
        ("glossary", "GLOSSARY.md", "Voir D-999.\n", "D-999"),
        ("understanding", "UNDERSTANDING.md", "See D-999.\n", "D-999"),
        (
            "crate-readme",
            "crates/mx-core/README.md",
            "Décision D-999.\n",
            "D-999",
        ),
    ] {
        let root = base_fixture(&format!("dec-bad-{case}"), &[(path, content)]);
        assert_violation(&root, &[bad_id, &format!("{path}:1")]);
    }

    let root = base_fixture(
        "dec-unreserved-101",
        &[
            ("docs/DECISIONS.md", "# Décisions\n\n## D-001 : initiale\n"),
            ("docs/PLAN.md", "Voir D-101.\n"),
        ],
    );
    assert_violation(&root, &["D-101", "docs/PLAN.md:1"]);
}

#[test]
fn accepts_defined_and_reserved_decisions_and_ignores_placeholders() {
    let root = base_fixture(
        "dec-ok",
        &[(
            "docs/PLAN.md",
            "Valides : D-001, D-002, D-101.\n\
             Gabarits ignorés : D-NNN, D-xxx, ID-999, D-12, D-999a.\n",
        )],
    );
    assert_passes(&root);
}

#[test]
fn architecture_crate_marked_existe_must_have_directory() {
    let arch = "# Architecture\n\n\
                ### 4.1 Crates\n\n\
                | Crate | Responsabilité | Dépendances autorisées | État |\n\
                |---|---|---|---|\n\
                | `mx-core` | cœur | `thiserror` | existe ; tranche 1 |\n\
                | `mx-ghost` | fantôme | `mx-core` | existe ; tranche 1 |\n";
    let root = base_fixture("arch-missing-dir", &[("docs/ARCHITECTURE.md", arch)]);
    assert_violation(&root, &["mx-ghost", "crates/mx-ghost"]);
}

#[test]
fn crate_directory_missing_from_architecture_table_fails() {
    let root = base_fixture(
        "arch-unlisted-dir",
        &[(
            "crates/mx-extra/Cargo.toml",
            "[package]\nname = \"mx-extra\"\n",
        )],
    );
    assert_violation(&root, &["crates/mx-extra", "ARCHITECTURE.md"]);
}

#[test]
fn architecture_rejects_planned_crate_with_directory_unknown_status_and_missing_section() {
    let root = base_fixture(
        "arch-planned-exists",
        &[(
            "crates/mx-link/Cargo.toml",
            "[package]\nname = \"mx-link\"\n",
        )],
    );
    assert_violation(&root, &["mx-link", "prévu"]);

    let bad_status = "# Architecture\n\n\
                      ### 4.1 Crates\n\n\
                      | Crate | Responsabilité | Dépendances autorisées | État |\n\
                      |---|---|---|---|\n\
                      | `mx-core` | cœur | `thiserror` | minimal en tranche 3 |\n";
    let root = base_fixture("arch-bad-status", &[("docs/ARCHITECTURE.md", bad_status)]);
    assert_violation(&root, &["mx-core", "existe", "prévu"]);

    let no_section = "# Architecture\n\nPas de section 4.1.\n";
    let root = base_fixture("arch-no-section", &[("docs/ARCHITECTURE.md", no_section)]);
    assert_violation(&root, &["4.1"]);
}

#[test]
fn forbids_statut_header_outside_format_and_understanding() {
    for (case, path, content) in [
        ("plan", "docs/PLAN.md", "> Statut : en cours.\n"),
        ("bold", "docs/PLAN.md", "> **Statut** : brouillon.\n"),
        ("glossary", "GLOSSARY.md", "> statut: actif.\n"),
        (
            "crate-readme",
            "crates/mx-core/README.md",
            "> Statut : gelé.\n",
        ),
    ] {
        let root = base_fixture(&format!("statut-bad-{case}"), &[(path, content)]);
        assert_violation(&root, &["Statut", &format!("{path}:1")]);
    }
}

#[test]
fn allows_statut_header_in_format_understanding_fences_and_bullets() {
    let root = base_fixture(
        "statut-ok",
        &[(
            "docs/PLAN.md",
            "> Décisions consignées. Statut vérifié ailleurs.\n\n\
             ```markdown\n\
             > Statut : exemple dans un bloc de code\n\
             ```\n",
        )],
    );
    assert_passes(&root);
}

#[test]
fn forbids_prose_lines_wider_than_100_chars_in_docs() {
    let too_long = format!("{}\n", "a".repeat(101));
    let root = base_fixture("width-bad", &[("docs/PLAN.md", &too_long)]);
    assert_violation(&root, &["docs/PLAN.md:1", "101", "100"]);

    let exact_unicode = format!(
        "{}\n{} <!-- historique: D-001 -->\n",
        "é".repeat(100),
        "a".repeat(100)
    );
    let root = base_fixture("width-exact", &[("docs/PLAN.md", &exact_unicode)]);
    assert_passes(&root);
}

#[test]
fn exempts_tables_code_blocks_headings_comments_links_and_subdirectories_from_width() {
    let long = "x".repeat(140);
    let plan = format!(
        "# {long}\n\n\
         | Colonne | {long} |\n\
         |---|---|\n\
         | val | {long} |\n\n\
         ```text\n\
         {long}\n\
         ```\n\n\
         ~~~\n\
         {long}\n\
         ~~~\n\n\
         <!-- {long} -->\n\n\
         Voir https://example.invalid/{long} pour le détail.\n\
         Voir [la référence]({long}.md) pour le détail.\n"
    );
    let sub_prose = format!("{long}\n");
    let root = base_fixture(
        "width-exempt",
        &[
            ("docs/PLAN.md", &plan),
            ("docs/course/01.md", &sub_prose),
            ("docs/brief/brief.md", &sub_prose),
            ("docs/questions/01.md", &sub_prose),
            ("docs/agents/guide.md", &sub_prose),
            ("docs/recherche/note.md", &sub_prose),
        ],
    );
    assert_passes(&root);
}

const REVIEWER_OK: &str = "Termine par `git -C <arbre relu> status --porcelain`.\n";

#[test]
fn reviewer_agents_must_check_status_with_git_c_and_require_the_tree() {
    for case in ["standards", "spec"] {
        let path = format!(".claude/agents/relecteur-{case}.md");
        let bad = base_fixture(
            &format!("reviewer-bad-{case}"),
            &[(path.as_str(), "Termine par `git status --porcelain`.\n")],
        );
        assert_violation(&bad, &["relecteur", &path, "git -C"]);
        let good = base_fixture(
            &format!("reviewer-ok-{case}"),
            &[(path.as_str(), REVIEWER_OK)],
        );
        assert_passes(&good);
    }
}
