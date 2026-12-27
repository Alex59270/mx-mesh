//! `mutants-full.sh`, `attendre-ci.sh` et `archiver-worktree.sh`, lancés dans des dépôts jetables
//! avec de faux `cargo` et `gh`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const FAKE_CARGO: &str = r#"#!/usr/bin/env sh
if [ "$1" = run ]; then echo mx-a mx-b; exit 0; fi
echo "$*" >> etat/appels
while [ $# -gt 0 ]; do
    case "$1" in
    --output) out="$2" ;;
    --package) name="$2" ;;
    esac
    shift
done
mkdir -p "$out/mutants.out"
: > "$out/mutants.out/missed.txt"
: > "$out/mutants.out/timeout.txt"
if [ -e "etat/panne-$name" ]; then rm "etat/panne-$name"; exit 70; fi
if [ -e "etat/modifie-$name" ]; then echo change >> README.md; fi
if [ -e "etat/survivant-$name" ]; then echo "mutant X" > "$out/mutants.out/missed.txt"; exit 2; fi
"#;

const FAKE_GH: &str = r#"#!/usr/bin/env sh
case "$2" in
view) file=etat/tete ;;
checks) file=etat/controles ;;
esac
[ -e "$file" ] || { echo "gh hors ligne" >&2; exit 1; }
cat "$file"
"#;

struct Outcome {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("lancement de git");
    assert!(
        output.status.success(),
        "git {args:?} : {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn write(dir: &Path, path: &str, content: &str) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().expect("parent")).expect("répertoire");
    fs::write(path, content).expect("écriture");
}

fn read(dir: &Path, path: &str) -> String {
    fs::read_to_string(dir.join(path)).expect(path)
}

/// Dépôt propre qui contient les trois scripts ; les faux outils et leur état y sont ignorés.
fn repo(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("outils-{name}"));
    if root.exists() {
        fs::remove_dir_all(&root).expect("nettoyage");
    }
    for script in ["mutants-full.sh", "attendre-ci.sh", "archiver-worktree.sh"] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../scripts")
            .join(script);
        let text = fs::read_to_string(source).expect(script);
        write(&root, &format!("arbre/scripts/{script}"), &text);
    }
    let tree = root.join("arbre");
    write(&tree, "README.md", "base\n");
    write(&tree, ".gitignore", "/target/\n/bin/\n/etat/\n");
    write(&tree, "bin/cargo", FAKE_CARGO);
    write(&tree, "bin/gh", FAKE_GH);
    write(&tree, "etat/appels", "");
    git(&tree, &["init", "-q", "-b", "main"]);
    git(&tree, &["add", "-A"]);
    git(&tree, &["commit", "-q", "-m", "base"]);
    tree
}

fn run(tree: &Path, script: &str, args: &[&str]) -> Outcome {
    let output = Command::new("bash")
        .current_dir(tree)
        // Sous Windows, un `PATH` donné fait chercher `bash` dans `PATH`, donc pas celui de WSL.
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("MX_ATTENTE_MAX", "0")
        .env("MX_ATTENTE_PAUSE", "0")
        .arg("-c")
        .arg(r#"chmod +x bin/*; PATH="$PWD/bin:$PATH"; export PATH; exec sh "scripts/$0" "$@""#)
        .arg(script)
        .args(args)
        .output()
        .expect("lancement de bash");
    Outcome {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

const MUTANTS: &str = "mutants-full.sh";
const OUTPUT: [&str; 2] = ["--output", "target/m"];

#[test]
fn une_mutation_coupee_reprend_sans_refaire_les_crates_finis() {
    let tree = repo("reprise");
    write(&tree, "etat/panne-mx-b", "");
    let cut = run(&tree, MUTANTS, &OUTPUT);
    assert_eq!(cut.code, Some(70), "{}", cut.stderr);
    let resumed = run(&tree, MUTANTS, &OUTPUT);
    assert_eq!(resumed.code, Some(0), "{}", resumed.stderr);
    let calls = read(&tree, "etat/appels");
    let calls: Vec<&str> = calls.lines().collect();
    assert_eq!(
        calls,
        [
            "mutants --jobs 4 --output target/m/mx-a --package mx-a",
            "mutants --jobs 4 --output target/m/mx-b --package mx-b",
            "mutants --jobs 4 --iterate --output target/m/mx-b --package mx-b",
        ]
    );
}

#[test]
fn un_survivant_fait_echouer_la_mutation_meme_relancee() {
    let tree = repo("survivant");
    write(&tree, "etat/survivant-mx-a", "");
    for _ in 0..2 {
        let outcome = run(&tree, MUTANTS, &OUTPUT);
        assert_eq!(outcome.code, Some(1), "{}", outcome.stderr);
        assert!(outcome.stdout.contains("mutant X"), "{}", outcome.stdout);
    }
    assert!(read(&tree, "etat/appels").contains("--package mx-b"));
}

#[test]
fn une_mutation_ne_reprend_pas_sur_un_autre_commit() {
    let tree = repo("commit");
    assert_eq!(run(&tree, MUTANTS, &OUTPUT).code, Some(0));
    write(&tree, "README.md", "suite\n");
    let dirty = run(&tree, MUTANTS, &OUTPUT);
    assert_eq!(dirty.code, Some(1));
    assert!(dirty.stderr.contains("arbre modifié"), "{}", dirty.stderr);
    git(&tree, &["commit", "-q", "-a", "-m", "suite"]);
    let moved = run(&tree, MUTANTS, &OUTPUT);
    assert_eq!(moved.code, Some(1));
    assert!(moved.stderr.contains("porte sur"), "{}", moved.stderr);
}

#[test]
fn un_arbre_change_pendant_un_crate_ecarte_son_resultat() {
    let tree = repo("change");
    write(&tree, "etat/modifie-mx-b", "");
    let outcome = run(&tree, MUTANTS, &OUTPUT);
    assert_eq!(outcome.code, Some(1));
    assert!(outcome.stderr.contains("mx-b"), "{}", outcome.stderr);
    assert!(tree.join("target/m/mx-a.fini").exists());
    assert!(!tree.join("target/m/mx-b.fini").exists());
    assert!(!tree.join("target/m/mx-b/mutants.out").exists());
}

#[test]
fn une_sortie_non_ignoree_dans_l_arbre_est_refusee_sans_rien_effacer() {
    let tree = repo("sortie");
    write(&tree, "crates/mx-a/lib.rs", "source\n");
    git(&tree, &["add", "-A"]);
    git(&tree, &["commit", "-q", "-m", "crate"]);
    let outcome = run(&tree, MUTANTS, &["--output", "crates"]);
    assert_eq!(outcome.code, Some(1));
    assert!(outcome.stderr.contains("--output"), "{}", outcome.stderr);
    assert_eq!(read(&tree, "etat/appels"), "");
    assert_eq!(read(&tree, "crates/mx-a/lib.rs"), "source\n");
    assert!(!tree.join("crates/commit.txt").exists());
}

#[test]
fn l_attente_de_ci_rend_un_code_par_issue() {
    let tree = repo("attente");
    let green = "pass check (ubuntu-latest)\nskipping docs-check\n";
    let cases = [
        ("abc", green, "abc", 0),
        (
            "abc",
            "pass check (ubuntu-latest)\nfail mutants (0/4)\n",
            "abc",
            1,
        ),
        ("def", green, "abc", 3),
        ("abc", "pending check (ubuntu-latest)\n", "abc", 4),
        ("abc", "pass scope\n", "abc", 4),
    ];
    for (head, checks, wanted, code) in cases {
        write(&tree, "etat/tete", head);
        write(&tree, "etat/controles", checks);
        let outcome = run(&tree, "attendre-ci.sh", &["1", wanted]);
        assert_eq!(outcome.code, Some(code), "{checks} : {}", outcome.stderr);
    }
}

#[test]
fn l_attente_de_ci_attend_le_job_zenoh_requis_et_passe_outre_quand_il_est_saute() {
    let tree = repo("zenoh");
    write(&tree, "etat/tete", "abc");
    let check = "pass check (ubuntu-latest)\n";
    let cases = [
        (format!("{check}pending zenoh-check\n"), 4),
        (format!("{check}fail zenoh-check\n"), 1),
        (format!("{check}pass zenoh-check\n"), 0),
        (format!("{check}skipping zenoh-check\n"), 0),
        // Le job Zenoh ne tient pas lieu du job `check`.
        ("pass zenoh-check\n".to_owned(), 4),
    ];
    for (checks, code) in cases {
        write(&tree, "etat/controles", &checks);
        let outcome = run(&tree, "attendre-ci.sh", &["1", "abc"]);
        assert_eq!(outcome.code, Some(code), "{checks} : {}", outcome.stderr);
    }
}

#[test]
fn l_attente_de_ci_abandonne_quand_gh_ne_repond_pas() {
    let tree = repo("panne-gh");
    let outcome = run(&tree, "attendre-ci.sh", &["1"]);
    assert_eq!(outcome.code, Some(4));
    assert!(
        outcome.stderr.contains("gh hors ligne"),
        "{}",
        outcome.stderr
    );
}

#[test]
fn l_attente_de_ci_refuse_un_numero_de_pr_invalide() {
    let tree = repo("numero");
    for args in [&[][..], &["abc"][..]] {
        let outcome = run(&tree, "attendre-ci.sh", args);
        assert_eq!(outcome.code, Some(2));
        assert!(
            outcome.stderr.contains("numéro de PR"),
            "{}",
            outcome.stderr
        );
    }
}

const ARCHIVE: &str = "archiver-worktree.sh";

#[test]
fn l_archivage_copie_les_resultats_et_laisse_l_arbre_intact() {
    let tree = repo("archive");
    write(&tree, "target/mesures/s 1/r.txt", "mesure");
    write(&tree, "target/ci.log", "journal");
    write(&tree, "target/debug/gros", "compilation");
    let outcome = run(&tree, ARCHIVE, &[".", "../archive"]);
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
    assert!(
        outcome.stdout.contains("2 élément(s)"),
        "{}",
        outcome.stdout
    );
    let archive = tree.join("../archive/arbre");
    assert_eq!(read(&archive, "mesures/s 1/r.txt"), "mesure");
    assert_eq!(read(&archive, "ci.log"), "journal");
    assert!(!archive.join("debug").exists());
    assert_eq!(read(&tree, "target/mesures/s 1/r.txt"), "mesure");
    let again = run(&tree, ARCHIVE, &[".", "../archive"]);
    assert_eq!(again.code, Some(1), "{}", again.stdout);
}

#[test]
fn l_archivage_refuse_ce_qui_perdrait_des_donnees() {
    let tree = repo("refus");
    let inside = run(&tree, ARCHIVE, &[".", "target/archive"]);
    assert_eq!(inside.code, Some(1));
    assert!(inside.stderr.contains("disparaîtrait"), "{}", inside.stderr);
    assert!(!tree.join("target/archive").exists());
    let not_a_tree = run(&tree, ARCHIVE, &["scripts", "../ailleurs"]);
    assert_eq!(not_a_tree.code, Some(2));
    write(&tree, "nouveau.txt", "non enregistré");
    let dirty = run(&tree, ARCHIVE, &[".", "../archive"]);
    assert_eq!(dirty.code, Some(1));
    assert!(dirty.stderr.contains("nouveau.txt"), "{}", dirty.stderr);
    assert!(!tree.join("../archive/arbre").exists());
}
