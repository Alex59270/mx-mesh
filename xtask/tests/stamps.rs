//! `xtask stamp-ci`, `stamp-review` et `review-pack` jugés par le binaire, dans des dépôts
//! git temporaires.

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

fn commit_file(dir: &Path, path: &str, content: &str) {
    write(dir, path, content);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "change"]);
}

fn repo(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("stamps-{name}"));
    if root.exists() {
        fs::remove_dir_all(&root).expect("nettoyage");
    }
    fs::create_dir_all(&root).expect("répertoire");
    git(&root, &["init", "-q", "-b", "main"]);
    commit_file(&root, "README.md", "base\n");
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

fn ok(dir: &Path, args: &[&str]) -> String {
    let output = xtask(dir, args);
    assert!(
        output.status.success(),
        "{args:?} : {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn status(dir: &Path) -> Vec<String> {
    let out = ok(dir, &["status"]);
    let lines: Vec<String> = out.lines().map(str::to_owned).collect();
    assert_eq!(lines.len(), 4, "{lines:?}");
    lines
}

fn stamps(dir: &Path) -> String {
    status(dir)[2].clone()
}

#[test]
fn ci_stamp_is_fresh_until_a_commit_or_a_dirty_tree() {
    let dir = repo("ci-fresh");
    commit_file(&dir, "scripts/a.sh", "x\n");
    assert_eq!(stamps(&dir), "ci : absent · relecture : absent");

    ok(&dir, &["stamp-ci"]);
    assert_eq!(stamps(&dir), "ci : à jour · relecture : absent");

    commit_file(&dir, "scripts/b.sh", "y\n");
    assert_eq!(stamps(&dir), "ci : périmé · relecture : absent");

    ok(&dir, &["stamp-ci"]);
    write(&dir, "scripts/b.sh", "z\n");
    assert_eq!(stamps(&dir), "ci : périmé · relecture : absent");
    git(&dir, &["checkout", "--", "scripts/b.sh"]);
    assert_eq!(stamps(&dir), "ci : à jour · relecture : absent");
}

#[test]
fn staged_and_untracked_files_make_the_stamp_stale() {
    let dir = repo("ci-dirty");
    ok(&dir, &["stamp-ci"]);
    write(&dir, "new.txt", "?\n");
    assert!(stamps(&dir).starts_with("ci : périmé"));
    git(&dir, &["add", "new.txt"]);
    assert!(stamps(&dir).starts_with("ci : périmé"));
    git(&dir, &["rm", "-q", "--cached", "new.txt"]);
    fs::remove_file(dir.join("new.txt")).expect("suppression");
    assert!(stamps(&dir).starts_with("ci : à jour"));
}

#[test]
fn a_stamp_taken_on_a_dirty_tree_is_never_fresh() {
    let dir = repo("ci-taken-dirty");
    write(&dir, "new.txt", "?\n");
    ok(&dir, &["stamp-ci"]);
    fs::remove_file(dir.join("new.txt")).expect("suppression");
    assert!(stamps(&dir).starts_with("ci : périmé"));
}

#[test]
fn next_line_names_the_next_command() {
    let dir = repo("next");
    commit_file(&dir, "scripts/a.sh", "x\n");
    assert!(
        status(&dir)[3].contains("scripts/ci.sh"),
        "{:?}",
        status(&dir)
    );
    ok(&dir, &["stamp-ci"]);
    assert!(
        status(&dir)[3]
            .contains("stamp-review --author <modèle> --reviewer <modèle> --tier <niveau>"),
        "{:?}",
        status(&dir)
    );
    assert!(status(&dir)[3].contains("équilibré ≠ auteur"));
}

#[test]
fn stamps_are_per_worktree_and_live_in_the_git_dir() {
    let dir = repo("worktrees");
    commit_file(&dir, "scripts/a.sh", "x\n");
    let other = dir.with_file_name("stamps-worktrees-bis");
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

    ok(&other, &["stamp-ci"]);
    assert!(stamps(&other).starts_with("ci : à jour"));
    assert!(stamps(&dir).starts_with("ci : absent"));
    assert!(status(&dir)[3].contains("scripts/ci.sh"));
}

#[test]
fn stamp_ci_outside_a_git_repository_fails() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("stamps-no-git");
    fs::create_dir_all(&dir).expect("répertoire");
    let out = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(&dir)
        .env("GIT_CEILING_DIRECTORIES", dir.parent().expect("parent"))
        .arg("stamp-ci")
        .output()
        .expect("lancement de xtask");
    assert_eq!(out.status.code(), Some(2));
}

fn review(dir: &Path, author: &str, reviewer: &str, tier: &str) -> Output {
    xtask(
        dir,
        &[
            "stamp-review",
            "--author",
            author,
            "--reviewer",
            reviewer,
            "--tier",
            tier,
        ],
    )
}

fn refused(dir: &Path, author: &str, reviewer: &str, tier: &str) -> String {
    let output = review(dir, author, reviewer, tier);
    assert_eq!(output.status.code(), Some(1), "{author} {reviewer} {tier}");
    let text = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(text.trim_end().lines().count(), 1, "{text:?}");
    text
}

fn accepted(dir: &Path, author: &str, reviewer: &str, tier: &str) {
    let output = review(dir, author, reviewer, tier);
    assert!(
        output.status.success(),
        "{author} {reviewer} {tier} : {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn git_dir(dir: &Path) -> PathBuf {
    let output = Command::new("git")
        .current_dir(dir)
        .args(["rev-parse", "--absolute-git-dir"])
        .output()
        .expect("lancement de git");
    PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
}

fn stamp_text(dir: &Path) -> String {
    fs::read_to_string(git_dir(dir).join("review-stamp.json")).expect("tampon de relecture")
}

#[test]
fn review_stamp_records_sha_author_reviewer_and_tier() {
    let dir = repo("review-content");
    commit_file(&dir, "scripts/a.sh", "x\n");
    accepted(&dir, "sonnet", "opus", "med");
    let stamp: serde_json::Value = serde_json::from_str(&stamp_text(&dir)).expect("json");
    let head = Command::new("git")
        .current_dir(&dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("lancement de git");
    assert_eq!(
        stamp["sha"].as_str(),
        Some(String::from_utf8_lossy(&head.stdout).trim())
    );
    assert_eq!(stamp["author"], "sonnet");
    assert_eq!(stamp["reviewer"], "opus");
    assert_eq!(stamp["tier"], "med");
}

#[test]
fn review_stamp_goes_through_absent_fresh_and_stale() {
    let dir = repo("review-fresh");
    commit_file(&dir, "scripts/a.sh", "x\n");
    ok(&dir, &["stamp-ci"]);
    assert_eq!(stamps(&dir), "ci : à jour · relecture : absent");
    accepted(&dir, "sonnet", "opus", "med");
    assert_eq!(stamps(&dir), "ci : à jour · relecture : à jour");
    assert!(
        status(&dir)[3].contains("gh pr ready"),
        "{:?}",
        status(&dir)
    );

    write(&dir, "scripts/a.sh", "dirty\n");
    assert_eq!(stamps(&dir), "ci : périmé · relecture : périmé");
    git(&dir, &["checkout", "--", "scripts/a.sh"]);
    assert_eq!(stamps(&dir), "ci : à jour · relecture : à jour");

    commit_file(&dir, "scripts/b.sh", "y\n");
    assert_eq!(stamps(&dir), "ci : périmé · relecture : périmé");
}

#[test]
fn review_stamp_is_stale_when_the_tier_is_raised_afterwards() {
    let dir = repo("review-raised");
    commit_file(&dir, "scripts/a.sh", "x\n");
    ok(&dir, &["stamp-ci"]);
    accepted(&dir, "sonnet", "opus", "med");
    ok(&dir, &["set-tier", "high"]);
    assert_eq!(stamps(&dir), "ci : à jour · relecture : périmé");
}

#[test]
fn same_model_is_refused_in_med_and_high_and_accepted_in_low() {
    let dir = repo("same-model");
    commit_file(&dir, "scripts/a.sh", "x\n");
    refused(&dir, "sonnet", "sonnet", "med");
    refused(&dir, "sonnet", "sonnet", "high");

    let dir = repo("same-model-low");
    commit_file(&dir, "docs/PLAN.md", "plan\n");
    accepted(&dir, "sonnet", "sonnet", "low");
}

#[test]
fn model_identifiers_are_normalised_before_comparison() {
    let dir = repo("normalise");
    commit_file(&dir, "scripts/a.sh", "x\n");
    for (author, reviewer) in [
        ("claude-sonnet-5-5", "sonnet"),
        ("Sonnet", "CLAUDE-SONNET-4-6"),
        ("claude-3-5-sonnet-20241022", "sonnet"),
        ("anthropic/claude-sonnet-5", "Claude Sonnet 5.5"),
        ("gemini-2.5-pro", "gemini-pro"),
    ] {
        refused(&dir, author, reviewer, "med");
    }
    for (author, reviewer) in [
        ("claude-sonnet-5-5", "claude-opus-5"),
        ("sonnet", "opus"),
        ("gemini-2.5-pro", "gemini-2.5-flash"),
        ("claude-sonnet-5-5", "gemini-2.5-pro"),
    ] {
        accepted(&dir, author, reviewer, "med");
    }
}

#[test]
fn identifiers_sharing_a_model_token_are_the_same_model() {
    let dir = repo("overlap");
    commit_file(&dir, "scripts/a.sh", "x\n");
    for (author, reviewer) in [
        ("claude-sonnet-5-5[1m]", "sonnet"),
        ("claude-sonnet-5-thinking", "sonnet"),
        ("us.anthropic.claude-sonnet-4-5-v1:0", "sonnet"),
        ("xai-grok-4", "grok-4"),
        ("models/gemini-2.5-pro", "gemini-2.5-pro"),
        ("gemini-2.5-pro", "gpt-5-pro"),
        ("claude-opus4", "opus"),
        ("sonnet45", "claude-sonnet-4-5"),
        ("gpt4o", "gpt-4o"),
    ] {
        refused(&dir, author, reviewer, "med");
        refused(&dir, author, reviewer, "high");
    }
    for (author, reviewer) in [
        ("sonnet", "opus"),
        ("claude-sonnet-5-5", "claude-opus-5-5"),
        ("gemini-2.5-pro", "claude-opus-5-5"),
        ("jp.claude-sonnet-4", "au.claude-opus-4"),
        ("jp.claude-sonnet-4", "ca.claude-opus-4"),
        ("apne1.claude-sonnet-4", "apne1.claude-opus-4"),
        ("jp.claude-sonnet-4", "jp.claude-opus-4"),
    ] {
        accepted(&dir, author, reviewer, "med");
    }
}

#[test]
fn a_vague_identifier_is_refused_in_med_and_high() {
    let dir = repo("vague");
    commit_file(&dir, "scripts/a.sh", "x\n");
    for (author, reviewer) in [("claude", "opus"), ("sonnet", "claude-5"), ("", "opus")] {
        let text = refused(&dir, author, reviewer, "med");
        assert!(
            text.contains("identifiant de modèle trop vague, précise-le"),
            "{text}"
        );
    }
    let dir = repo("vague-low");
    commit_file(&dir, "docs/PLAN.md", "plan\n");
    accepted(&dir, "claude", "opus", "low");
}

#[test]
fn a_tier_below_the_required_one_is_refused() {
    let dir = repo("tier-below");
    commit_file(&dir, "crates/mx-core/src/lib.rs", "//\n");
    let text = refused(&dir, "sonnet", "opus", "med");
    assert!(text.contains("high"), "{text}");
    assert!(!git_dir(&dir).join("review-stamp.json").exists());
    refused(&dir, "sonnet", "opus", "low");
    accepted(&dir, "sonnet", "opus", "high");

    let dir = repo("tier-below-med");
    commit_file(&dir, "scripts/a.sh", "x\n");
    refused(&dir, "sonnet", "opus", "low");
    ok(&dir, &["set-tier", "high"]);
    refused(&dir, "sonnet", "opus", "med");
}

#[test]
fn a_refused_stamp_leaves_the_previous_one_in_place() {
    let dir = repo("refusal-keeps");
    commit_file(&dir, "scripts/a.sh", "x\n");
    accepted(&dir, "sonnet", "opus", "med");
    refused(&dir, "sonnet", "sonnet", "med");
    assert!(stamp_text(&dir).contains("opus"));
}

#[test]
fn stamp_review_rejects_bad_usage() {
    let dir = repo("review-usage");
    for args in [
        &["stamp-review"][..],
        &["stamp-review", "--author", "a", "--reviewer", "b"],
        &[
            "stamp-review",
            "--author",
            "a",
            "--reviewer",
            "b",
            "--tier",
            "x",
        ],
        &[
            "stamp-review",
            "--author",
            "a",
            "--author",
            "a",
            "--tier",
            "low",
        ],
        &[
            "stamp-review",
            "--author",
            "a",
            "--reviewer",
            "b",
            "--tier",
            "low",
            "--x",
        ],
    ] {
        assert_eq!(xtask(&dir, args).status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn review_pack_prints_status_level_then_the_diff_without_cargo_lock() {
    let dir = repo("pack");
    commit_file(&dir, "scripts/a.sh", "alpha\n");
    commit_file(&dir, "Cargo.lock", "lockfile-content\n");
    commit_file(&dir, "sub/Cargo.lock", "nested-lock\n");
    let out = ok(&dir, &["review-pack"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "branche : work");
    assert!(lines[1].starts_with("niveau : med"), "{out}");
    assert!(lines[2].starts_with("ci : "), "{out}");
    assert!(lines[3].starts_with("suite : "), "{out}");
    assert!(
        out.contains("diff --git a/scripts/a.sh b/scripts/a.sh"),
        "{out}"
    );
    assert!(out.contains("+alpha"), "{out}");
    assert!(!out.contains("lockfile-content"), "{out}");
    assert!(!out.contains("nested-lock"), "{out}");
}

#[test]
fn review_pack_diff_is_against_the_base_branch_only() {
    let dir = repo("pack-base");
    commit_file(&dir, "docs/PLAN.md", "plan\n");
    write(&dir, "scripts/dirty.sh", "uncommitted\n");
    let out = ok(&dir, &["review-pack"]);
    assert!(out.contains("+plan"), "{out}");
    assert!(!out.contains("README"), "{out}");
    assert!(!out.contains("uncommitted"), "{out}");
}

#[test]
fn ci_scripts_stamp_only_after_the_last_step() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for (script, stamp, last_step, done) in [
        (
            "scripts/ci.sh",
            "step cargo run -p xtask -- stamp-ci",
            "step cargo doc",
            "CI locale : OK",
        ),
        (
            "scripts/ci.ps1",
            "'run', '-p', 'xtask', '--', 'stamp-ci'",
            "Invoke-Step @('doc'",
            "CI locale : OK",
        ),
    ] {
        let text = fs::read_to_string(root.join(script)).expect("script");
        let at = |needle: &str| {
            text.find(needle)
                .unwrap_or_else(|| panic!("{script} : {needle}"))
        };
        assert!(at(last_step) < at(stamp), "{script}");
        assert!(at(stamp) < at(done), "{script}");
        assert_eq!(text.matches("stamp-ci").count(), 1, "{script}");
    }
}
