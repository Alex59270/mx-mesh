//! `xtask status` et `xtask set-tier` jugés par le binaire, dans des dépôts git temporaires.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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

fn lines(count: usize) -> String {
    "x\n".repeat(count)
}

fn commit_all(dir: &Path, message: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
}

/// Dépôt avec `main` (un commit) puis une branche `work` sans changement.
fn repo(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("status-{name}"));
    if root.exists() {
        fs::remove_dir_all(&root).expect("nettoyage");
    }
    fs::create_dir_all(&root).expect("répertoire");
    git(&root, &["init", "-q", "-b", "main"]);
    write(&root, "README.md", "base\n");
    commit_all(&root, "base");
    git(&root, &["switch", "-q", "-c", "work"]);
    root
}

fn xtask(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("lancement de xtask")
}

fn status(dir: &Path) -> Vec<String> {
    let output = xtask(dir, &["status"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

fn assert_level(dir: &Path, level: &str) {
    let out = status(dir);
    assert_eq!(out.len(), 4, "{out:?}");
    assert!(
        out[1].starts_with(&format!("niveau : {level}")),
        "{level} attendu : {out:?}"
    );
}

fn commit_file(dir: &Path, path: &str, content: &str) {
    write(dir, path, content);
    commit_all(dir, "change");
}

fn state_file(dir: &Path) -> PathBuf {
    let output = Command::new("git")
        .current_dir(dir)
        .args(["rev-parse", "--absolute-git-dir"])
        .output()
        .expect("lancement de git");
    PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()).join("workflow-state.json")
}

#[test]
fn status_prints_four_lines_with_branch_level_and_trigger() {
    let dir = repo("four-lines");
    commit_file(&dir, "crates/mx-core/src/lib.rs", "//\n");
    let out = status(&dir);
    assert_eq!(out.len(), 4, "{out:?}");
    assert!(out[0].contains("work"), "{out:?}");
    assert!(out[1].starts_with("niveau : high"), "{out:?}");
    assert!(out[1].contains("crates/mx-core/src/lib.rs"), "{out:?}");
    assert!(out[2].contains("ci : absent"), "{out:?}");
    assert!(out[2].contains("relecture : absent"), "{out:?}");
    assert!(out[3].contains("fort ≠ auteur"), "{out:?}");
}

#[test]
fn unknown_file_is_med() {
    let dir = repo("unknown");
    commit_file(&dir, "mystere.xyz", "?\n");
    assert_level(&dir, "med");
}

#[test]
fn non_core_crate_and_xtask_are_med() {
    let dir = repo("non-core");
    commit_file(&dir, "crates/mx-sim/src/lib.rs", "//\n");
    commit_file(&dir, "xtask/src/main.rs", "//\n");
    assert_level(&dir, "med");
}

#[test]
fn docs_only_is_low_but_decisions_and_architecture_are_high() {
    let dir = repo("docs");
    commit_file(&dir, "docs/PLAN.md", "plan\n");
    assert_level(&dir, "low");
    commit_file(&dir, "docs/DECISIONS.md", "d\n");
    assert_level(&dir, "high");

    let dir = repo("docs-arch");
    commit_file(&dir, "docs/ARCHITECTURE.md", "a\n");
    assert_level(&dir, "high");
}

#[test]
fn sensitive_files_are_high() {
    for (i, path) in [
        "Cargo.toml",
        ".agents/hooks.json",
        ".claude/settings.json",
        ".github/workflows/ci.yml",
        "rust-toolchain.toml",
        "clippy.toml",
        "deny.toml",
    ]
    .iter()
    .enumerate()
    {
        let dir = repo(&format!("sensitive-{i}"));
        commit_file(&dir, path, "x\n");
        assert_level(&dir, "high");
    }
}

#[test]
fn highest_file_decides() {
    let dir = repo("mixed");
    commit_file(&dir, "docs/PLAN.md", "plan\n");
    commit_file(&dir, "scripts/a.sh", "x\n");
    assert_level(&dir, "med");
}

#[test]
fn more_than_400_lines_is_high_and_400_is_not() {
    let dir = repo("size");
    commit_file(&dir, "scripts/a.sh", &lines(400));
    assert_level(&dir, "med");
    commit_file(&dir, "scripts/b.sh", &lines(1));
    assert_level(&dir, "high");
}

#[test]
fn deletions_count_toward_the_size() {
    let dir = repo("size-deletions");
    write(&dir, "scripts/a.sh", &lines(300));
    commit_all(&dir, "on main");
    git(&dir, &["branch", "-f", "main", "HEAD"]);
    write(&dir, "scripts/a.sh", &lines(1));
    write(&dir, "scripts/b.sh", &lines(101));
    commit_all(&dir, "swap");
    assert_level(&dir, "med");
    write(&dir, "scripts/c.sh", &lines(1));
    commit_all(&dir, "one more");
    assert_level(&dir, "high");
}

#[test]
fn lockfile_and_binaries_do_not_count_toward_the_size() {
    let dir = repo("size-exempt");
    write(&dir, "Cargo.lock", &lines(900));
    fs::write(dir.join("blob.bin"), vec![0_u8; 5000]).expect("binaire");
    commit_all(&dir, "exempt");
    assert_level(&dir, "med");
}

#[test]
fn uncommitted_changes_staged_and_unstaged_count() {
    let dir = repo("dirty");
    commit_file(&dir, "docs/PLAN.md", "plan\n");
    assert_level(&dir, "low");

    write(&dir, "README.md", "modifié\n");
    assert_level(&dir, "med");
    git(&dir, &["checkout", "--", "README.md"]);
    assert_level(&dir, "low");

    write(&dir, "scripts/staged.sh", "x\n");
    git(&dir, &["add", "scripts/staged.sh"]);
    assert_level(&dir, "med");
}

#[test]
fn triggers_are_truncated() {
    let dir = repo("truncate");
    for i in 0..8 {
        write(&dir, &format!("scripts/s{i}.sh"), "x\n");
    }
    commit_all(&dir, "many");
    let out = status(&dir);
    assert!(out[1].contains('+'), "{out:?}");
    assert!(out[1].chars().count() < 120, "{out:?}");
}

#[test]
fn set_tier_raises_and_is_stored_in_the_git_dir_for_the_branch() {
    let dir = repo("raise");
    commit_file(&dir, "scripts/a.sh", "x\n");
    let out = xtask(&dir, &["set-tier", "high"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_level(&dir, "high");
    let state = fs::read_to_string(state_file(&dir)).expect("workflow-state.json");
    assert!(state.contains("high") && state.contains("work"), "{state}");

    git(&dir, &["switch", "-q", "-c", "autre"]);
    assert_level(&dir, "med");
    git(&dir, &["switch", "-q", "work"]);
    assert_level(&dir, "high");
}

#[test]
fn set_tier_equal_to_computed_is_accepted() {
    let dir = repo("equal");
    commit_file(&dir, "scripts/a.sh", "x\n");
    assert!(xtask(&dir, &["set-tier", "med"]).status.success());
}

#[test]
fn set_tier_refuses_to_go_below_the_computed_level() {
    let dir = repo("lower");
    commit_file(&dir, "crates/mx-core/src/lib.rs", "//\n");
    for level in ["low", "med"] {
        let out = xtask(&dir, &["set-tier", level]);
        assert_eq!(out.status.code(), Some(1));
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(err.trim().lines().count(), 1, "{err}");
        assert!(err.contains("high"), "{err}");
    }
    assert!(!state_file(&dir).exists());
    assert_level(&dir, "high");
}

#[test]
fn set_tier_refuses_to_go_below_the_computed_level_after_a_raise() {
    let dir = repo("lower-raised");
    commit_file(&dir, "scripts/a.sh", "x\n");
    assert!(xtask(&dir, &["set-tier", "high"]).status.success());
    assert_eq!(xtask(&dir, &["set-tier", "low"]).status.code(), Some(1));
    assert_level(&dir, "high");
    assert!(xtask(&dir, &["set-tier", "med"]).status.success());
    assert_level(&dir, "med");
}

#[test]
fn set_tier_rejects_unknown_level() {
    let dir = repo("bad-level");
    assert_eq!(xtask(&dir, &["set-tier", "extreme"]).status.code(), Some(2));
    assert_eq!(xtask(&dir, &["set-tier"]).status.code(), Some(2));
}

#[test]
fn worktrees_have_separate_states() {
    let dir = repo("worktrees");
    commit_file(&dir, "scripts/a.sh", "x\n");
    let other = dir.with_file_name("status-worktrees-bis");
    if other.exists() {
        fs::remove_dir_all(&other).expect("nettoyage");
    }
    git(
        &dir,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "second",
            other.to_str().expect("utf-8"),
        ],
    );
    assert!(other.join(".git").is_file());

    assert!(xtask(&other, &["set-tier", "high"]).status.success());
    assert_level(&other, "high");
    assert!(state_file(&other).exists());
    assert_ne!(state_file(&other), state_file(&dir));
    assert!(!state_file(&dir).exists());
    assert_level(&dir, "med");
}

#[test]
fn base_is_origin_main_when_the_local_main_is_behind() {
    let dir = repo("origin-base");
    let remote = dir.with_file_name("status-origin-base-remote.git");
    if remote.exists() {
        fs::remove_dir_all(&remote).expect("nettoyage");
    }
    fs::create_dir_all(&remote).expect("répertoire");
    git(&remote, &["init", "-q", "--bare", "-b", "main"]);
    git(
        &dir,
        &["remote", "add", "origin", remote.to_str().expect("utf-8")],
    );
    git(&dir, &["switch", "-q", "-c", "ahead", "main"]);
    commit_file(&dir, "crates/mx-core/src/lib.rs", "//\n");
    git(&dir, &["push", "-q", "origin", "ahead:main"]);
    git(&dir, &["fetch", "-q", "origin"]);
    git(&dir, &["switch", "-q", "work"]);
    git(&dir, &["reset", "-q", "--hard", "origin/main"]);
    commit_file(&dir, "docs/PLAN.md", "plan\n");
    assert_level(&dir, "low");
}

#[test]
fn untracked_sensitive_file_raises_the_level() {
    let dir = repo("untracked");
    commit_file(&dir, "docs/PLAN.md", "plan\n");
    write(&dir, "crates/mx-core/src/new.rs", "//\n");
    assert_level(&dir, "high");
}

#[test]
fn outside_a_git_repository_status_fails() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("status-no-git");
    fs::create_dir_all(&dir).expect("répertoire");
    let out = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(&dir)
        .env("GIT_CEILING_DIRECTORIES", dir.parent().expect("parent"))
        .arg("status")
        .output()
        .expect("lancement de xtask");
    assert_eq!(out.status.code(), Some(2));
}
