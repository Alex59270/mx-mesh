//! `version.yml` et ses scripts : ce qui fabrique les paquets sur une étiquette, sans rien publier.
//! Les scripts sont lancés dans des dépôts jetables, avec un faux `gh`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(relative: &str) -> String {
    fs::read_to_string(repository().join(relative)).expect(relative)
}

/// Le fichier sans ses lignes de commentaire.
fn workflow() -> String {
    read(".github/workflows/version.yml")
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .map(|line| format!("{line}\n"))
        .collect()
}

/// Noms des travaux, dans l'ordre.
fn jobs() -> Vec<String> {
    workflow()
        .split_once("\njobs:\n")
        .expect("jobs")
        .1
        .lines()
        .filter_map(|line| line.strip_prefix("  ")?.strip_suffix(':'))
        .filter(|name| !name.starts_with(' '))
        .map(str::to_owned)
        .collect()
}

fn job(name: &str) -> String {
    let text = workflow();
    let header = format!("  {name}:");
    let mut lines = text.lines().skip_while(|line| *line != header);
    assert!(lines.next().is_some(), "job {name}");
    lines
        .take_while(|line| line.is_empty() || line.starts_with("   "))
        .map(|line| format!("{line}\n"))
        .collect()
}

/// Les étapes d'un travail, chacune en un bloc.
fn steps(body: &str) -> Vec<String> {
    body.split_once("    steps:\n")
        .expect("étapes")
        .1
        .split("      - ")
        .filter(|step| !step.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

fn has_line(text: &str, wanted: &str) -> bool {
    text.lines().any(|line| line.trim() == wanted)
}

const ON_TAG: &str = "github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')";

#[test]
fn le_declenchement_est_une_etiquette_de_version_ou_une_pr_qui_touche_la_fabrication() {
    let text = workflow();
    let on = text
        .split_once("\non:\n")
        .expect("on")
        .1
        .split_once("\npermissions:\n")
        .expect("permissions")
        .0;
    assert!(
        on.starts_with("  push:\n    tags: ['v[0-9]*']\n  pull_request:\n    paths:\n"),
        "{on}"
    );
    for path in [
        ".github/workflows/version.yml",
        "scripts/paquet.sh",
        "scripts/verifier-paquet.sh",
        "scripts/compiler-paquet.sh",
        "scripts/commit-des-sources.sh",
        "scripts/version-du-depot.sh",
        "scripts/verifier-version.sh",
        "scripts/verifier-etiquette.sh",
        "scripts/verifier-glibc.sh",
        "scripts/essayer-linux.sh",
        "scripts/brouillon-version.sh",
        "xtask/src/licences.rs",
    ] {
        assert!(has_line(on, &format!("- {path}")), "{path}");
        assert!(repository().join(path).is_file(), "{path}");
    }
    for other in [
        "branches:",
        "workflow_dispatch",
        "schedule:",
        "release:",
        "pull_request_target",
    ] {
        assert!(!text.contains(other), "{other}");
    }
}

#[test]
fn le_brouillon_n_existe_que_sur_etiquette_et_rien_ne_publie() {
    assert_eq!(jobs(), ["paquet", "brouillon"]);
    let draft = job("brouillon");
    assert!(has_line(&draft, &format!("if: {ON_TAG}")), "{draft}");
    assert!(has_line(&draft, "needs: paquet"), "{draft}");
    let everything = workflow() + &read("scripts/brouillon-version.sh");
    for publishing in [
        "--draft=false",
        "release edit",
        "release upload",
        "/releases/",
    ] {
        assert!(!everything.contains(publishing), "{publishing}");
    }
    assert!(!workflow().contains("gh release"));
}

#[test]
fn seul_le_brouillon_peut_ecrire_et_il_ne_lance_que_son_script() {
    let text = workflow();
    assert!(
        text.contains("\npermissions:\n  contents: read\n"),
        "{text}"
    );
    assert_eq!(text.matches("write").count(), 1, "{text}");
    let draft = job("brouillon");
    assert!(
        draft.contains("    permissions:\n      contents: write\n"),
        "{draft}"
    );
    assert!(!job("paquet").contains("permissions:"));
    assert!(!text.contains("secrets."));
    let commands: Vec<&str> = draft
        .lines()
        .filter_map(|line| line.trim().trim_start_matches("- ").strip_prefix("run:"))
        .map(str::trim)
        .collect();
    assert_eq!(
        commands,
        ["sh scripts/brouillon-version.sh \"$GITHUB_REF_NAME\" paquets"]
    );
}

#[test]
fn une_pr_ne_depose_aucun_fichier() {
    let uploads: Vec<String> = jobs()
        .iter()
        .flat_map(|name| steps(&job(name)))
        .filter(|step| step.contains("upload-artifact@"))
        .collect();
    assert_eq!(uploads.len(), 1);
    for step in uploads {
        assert!(has_line(&step, &format!("if: {ON_TAG}")), "{step}");
        assert!(has_line(&step, "retention-days: 1"), "{step}");
        assert!(has_line(&step, "if-no-files-found: error"), "{step}");
    }
}

#[test]
fn les_actions_sont_officielles_et_fixees_les_durees_bornees_et_rien_n_est_garde() {
    let text = workflow();
    let mut used = 0;
    for line in text.lines().filter(|line| line.contains("uses:")) {
        let action = line.split_once("uses:").expect("uses").1.trim();
        let (name, rest) = action.split_once('@').expect("version");
        assert!(name.starts_with("actions/"), "{line}");
        let (sha, comment) = rest.split_once(" # ").expect("commentaire de version");
        assert!(
            sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
            "{line}"
        );
        assert!(comment.starts_with('v'), "{line}");
        used += 1;
    }
    assert!(used >= 4, "{used}");
    for name in jobs() {
        let body = job(&name);
        let bounded = body
            .lines()
            .any(|line| line.starts_with("    timeout-minutes: "));
        assert!(bounded, "{name}");
    }
    assert!(!text.to_lowercase().contains("cache"));
    assert!(!text.contains("continue-on-error"));
    assert!(!text.contains("|| true"));
}

#[test]
fn chaque_architecture_compile_sur_sa_machine_puis_controle_le_paquet() {
    let body = job("paquet");
    assert!(
        body.contains("- runner: ubuntu-24.04\n            target: x86_64-unknown-linux-gnu\n"),
        "{body}"
    );
    assert!(
        body.contains(
            "- runner: ubuntu-24.04-arm\n            target: aarch64-unknown-linux-gnu\n"
        ),
        "{body}"
    );
    assert!(has_line(&body, "runs-on: ${{ matrix.runner }}"));
    assert!(!body.contains("qemu") && !body.contains("--platform"));
    let mut rest = body.as_str();
    for command in [
        "sh scripts/verifier-etiquette.sh \"$GITHUB_REF_NAME\"",
        "echo \"MX_COMMIT=$(git rev-parse HEAD)\" >> \"$GITHUB_ENV\"",
        "sh scripts/compiler-paquet.sh \"$RUNNER_TEMP/compile\"",
        "sh scripts/paquet.sh \"$RUNNER_TEMP/compile/mx-node\" \"$TARGET\"",
        "sh scripts/verifier-paquet.sh \"$paquet\" /compilation /usr/local/cargo",
        "sh scripts/verifier-version.sh \"$paquet\"",
        "sh scripts/verifier-glibc.sh",
        "sh scripts/essayer-linux.sh",
        "getconf PAGESIZE",
    ] {
        rest = rest
            .split_once(command)
            .unwrap_or_else(|| panic!("{command} absent ou hors d'ordre"))
            .1;
    }
    let tag_check = steps(&body)
        .into_iter()
        .find(|step| step.contains("verifier-etiquette.sh"))
        .expect("étape");
    assert!(
        has_line(&tag_check, &format!("if: {ON_TAG}")),
        "{tag_check}"
    );
    assert!(has_line(&body, "fetch-depth: 0"));
}

const FAKE_GH: &str = r#"#!/usr/bin/env sh
echo "$*" >> etat/appels
case "$1" in
    api) cat etat/versions; exit "$(cat etat/code-api)" ;;
    release)
        while [ $# -gt 0 ]; do
            [ "$1" != --notes-file ] || cp "$2" etat/notes
            shift
        done ;;
esac
"#;

struct Outcome {
    code: Option<i32>,
    stderr: String,
}

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().expect("parent")).expect("répertoire");
    fs::write(path, content).expect("écriture");
}

fn bash(root: &Path, command: &str, args: &[&str]) -> Outcome {
    let output = Command::new("bash")
        .current_dir(root)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("MX_COMMIT")
        .env_remove("GITHUB_SHA")
        .arg("-c")
        .arg(command)
        .args(args)
        .output()
        .expect("lancement de bash");
    Outcome {
        code: output.status.code(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn succeed(root: &Path, command: &str) {
    let outcome = bash(root, command, &[]);
    assert_eq!(outcome.code, Some(0), "{command} : {}", outcome.stderr);
}

/// Arbre jetable en version 9.8.7, avec les scripts réels.
fn tree(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("version-{name}"));
    if root.exists() {
        fs::remove_dir_all(&root).expect("nettoyage");
    }
    for script in [
        "brouillon-version.sh",
        "commit-des-sources.sh",
        "paquet.sh",
        "verifier-etiquette.sh",
        "verifier-version.sh",
        "version-du-depot.sh",
    ] {
        write(
            &root,
            &format!("scripts/{script}"),
            &read(&format!("scripts/{script}")),
        );
    }
    write(
        &root,
        "Cargo.toml",
        "[workspace]\n\n[workspace.package]\nversion = \"9.8.7\"\n",
    );
    write(&root, "LICENSE", "licence\n");
    write(
        &root,
        ".gitignore",
        "/etat/\n/paquets/\n/sortie/\n/tiers.txt\n/mx-node\n",
    );
    root
}

const COMMIT: &str =
    "git -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false commit -q";

#[test]
fn l_etiquette_doit_dire_la_version_et_etre_dans_main() {
    let root = tree("etiquette");
    succeed(
        &root,
        &format!("git init -q && git add -A && {COMMIT} -m base"),
    );
    succeed(&root, "git update-ref refs/remotes/origin/main HEAD");
    let check = r#"sh scripts/verifier-etiquette.sh "$0""#;
    let accepted = bash(&root, check, &["v9.8.7"]);
    assert_eq!(accepted.code, Some(0), "{}", accepted.stderr);
    for tag in ["v9.8.6", "v9.8.7-alpha.1", "9.8.7", "v9.8"] {
        let refused = bash(&root, check, &[tag]);
        assert_eq!(refused.code, Some(1), "{tag}");
        assert!(
            refused.stderr.contains("9.8.7"),
            "{tag} : {}",
            refused.stderr
        );
    }
    // Un commit qui n'est que sur une branche.
    succeed(&root, &format!("{COMMIT} --allow-empty -m hors"));
    let outside = bash(&root, check, &["v9.8.7"]);
    assert_eq!(outside.code, Some(1), "{}", outside.stderr);
    assert!(outside.stderr.contains("main"), "{}", outside.stderr);
}

/// Les deux paquets tels que le travail du brouillon les reçoit.
fn draft_tree(name: &str) -> PathBuf {
    let root = tree(name);
    write(&root, "bin/gh", FAKE_GH);
    write(&root, "etat/appels", "");
    write(&root, "etat/versions", "v9.8.6\nv9.8.70\n");
    write(&root, "etat/code-api", "0");
    for (folder, target) in [
        ("x86_64", "x86_64-unknown-linux-gnu"),
        ("aarch64", "aarch64-unknown-linux-gnu"),
    ] {
        let file = format!("mx-node-9.8.7-{target}.tar.gz");
        write(&root, &format!("paquets/{folder}/{file}"), target);
        succeed(
            &root,
            &format!("cd paquets/{folder} && sha256sum {file} >SHA256SUMS"),
        );
    }
    succeed(&root, "chmod +x bin/gh");
    root
}

fn draft(root: &Path) -> Outcome {
    bash(
        root,
        r#"PATH="$PWD/bin:$PATH"; export PATH; sh scripts/brouillon-version.sh v9.8.7 paquets"#,
        &[],
    )
}

fn calls(root: &Path) -> String {
    fs::read_to_string(root.join("etat/appels")).expect("appels")
}

#[test]
fn le_brouillon_depose_les_deux_paquets_et_leurs_sommes() {
    let root = draft_tree("brouillon");
    let outcome = draft(&root);
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
    let calls = calls(&root);
    let created = calls
        .lines()
        .find(|line| line.starts_with("release "))
        .expect("création");
    assert!(
        created.starts_with(
            "release create v9.8.7 --draft --prerelease --verify-tag --title mx-node 9.8.7 --notes-file "
        ),
        "{created}"
    );
    for asset in [
        "mx-node-9.8.7-x86_64-unknown-linux-gnu.tar.gz",
        "mx-node-9.8.7-aarch64-unknown-linux-gnu.tar.gz",
        "/SHA256SUMS",
    ] {
        assert!(created.contains(asset), "{asset} : {created}");
    }
    let notes = fs::read_to_string(root.join("etat/notes")).expect("notes");
    for said in [
        "version d'essai",
        "sha256sum -c",
        "La somme vérifie le téléchargement.",
        "Pas essayé sur Raspberry Pi.",
        "peut ne pas être relu",
    ] {
        assert!(notes.contains(said), "{said} : {notes}");
    }
}

fn no_draft(root: &Path, named: &str) {
    let outcome = draft(root);
    assert_eq!(outcome.code, Some(1), "{named} : {}", outcome.stderr);
    assert!(
        outcome.stderr.contains(named),
        "{named} : {}",
        outcome.stderr
    );
    assert!(!calls(root).contains("release create"), "{}", calls(root));
}

#[test]
fn une_version_qui_existe_deja_meme_en_brouillon_fait_refuser() {
    let root = draft_tree("existe");
    write(&root, "etat/versions", "v9.8.6\nv9.8.7\n");
    no_draft(&root, "existe déjà");
    assert!(calls(&root).contains("api --paginate repos/{owner}/{repo}/releases"));
}

#[test]
fn une_liste_des_versions_illisible_fait_refuser() {
    let root = draft_tree("liste");
    write(&root, "etat/code-api", "1");
    no_draft(&root, "liste des versions");
}

#[test]
fn un_paquet_absent_ou_abime_fait_refuser() {
    let root = draft_tree("abime");
    write(
        &root,
        "paquets/aarch64/mx-node-9.8.7-aarch64-unknown-linux-gnu.tar.gz",
        "autre",
    );
    no_draft(&root, "aarch64");
    let root = draft_tree("absent");
    fs::remove_dir_all(root.join("paquets/aarch64")).expect("retrait");
    no_draft(&root, "aarch64");
}

#[test]
fn le_programme_livre_doit_dire_le_commit_du_lisezmoi() {
    let root = tree("commit");
    write(&root, "tiers.txt", "tiers\n");
    succeed(
        &root,
        &format!("git init -q && git add -A && {COMMIT} -m base"),
    );
    let program = |commit: &str, version: &str| {
        write(
            &root,
            "mx-node",
            &format!("#!/bin/sh\necho \"mx-node {version} (commit {commit})\"\n"),
        );
        succeed(
            &root,
            "sh scripts/paquet.sh mx-node x86_64-unknown-linux-gnu tiers.txt sortie",
        );
        bash(
            &root,
            "sh scripts/verifier-version.sh sortie/mx-node-9.8.7-x86_64-unknown-linux-gnu.tar.gz",
            &[],
        )
    };
    let head = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .env_remove("GIT_DIR")
        .current_dir(&root)
        .output()
        .expect("git");
    let head = String::from_utf8(head.stdout).expect("UTF-8");
    let short = &head[..12];
    let accepted = program(short, "9.8.7");
    assert_eq!(accepted.code, Some(0), "{}", accepted.stderr);
    for (commit, version) in [
        ("0123456789ab", "9.8.7"),
        (short, "9.8.6"),
        ("inconnu", "9.8.7"),
    ] {
        let refused = program(commit, version);
        assert_eq!(refused.code, Some(1), "{commit} {version}");
        assert!(refused.stderr.contains(short), "{}", refused.stderr);
    }
}
