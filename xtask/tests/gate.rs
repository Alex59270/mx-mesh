//! Porte brouillon / prêt de `xtask guard-hook` (`gh pr create`, `gh pr ready`, `gh api`),
//! jugée par le binaire dans des dépôts git temporaires préparés avec `stamp-ci`,
//! `stamp-review` et `set-tier`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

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

fn xtask_ok(dir: &Path, args: &[&str]) {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("lancement de xtask");
    assert!(
        output.status.success(),
        "{args:?} : {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Branche `work` avec un fichier de `scripts/` en plus de `main` : niveau requis `med`.
fn repo(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("gate-{name}"));
    if root.exists() {
        fs::remove_dir_all(&root).expect("nettoyage");
    }
    fs::create_dir_all(&root).expect("répertoire");
    git(&root, &["init", "-q", "-b", "main"]);
    commit_file(&root, "README.md", "base\n");
    git(&root, &["switch", "-q", "-c", "work"]);
    commit_file(&root, "scripts/a.sh", "x\n");
    root
}

fn with_ci(name: &str) -> PathBuf {
    let dir = repo(name);
    xtask_ok(&dir, &["stamp-ci"]);
    dir
}

fn with_review(name: &str) -> PathBuf {
    let dir = with_ci(name);
    review(&dir);
    dir
}

fn review(dir: &Path) {
    xtask_ok(
        dir,
        &[
            "stamp-review",
            "--author",
            "claude-sonnet-4",
            "--reviewer",
            "claude-opus-4",
            "--tier",
            "med",
        ],
    );
}

fn invoke_hook(payload: &Value) -> Value {
    invoke_hook_with_gate(payload, true)
}

fn invoke_hook_with_gate(payload: &Value, gate: bool) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
    command.env_remove("XTASK_GATE");
    if gate {
        command.env("XTASK_GATE", "1");
    }
    let mut child = command
        .arg("guard-hook")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("lancement de xtask guard-hook");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(payload.to_string().as_bytes())
        .expect("écriture stdin");
    let output = child.wait_with_output().expect("attente xtask guard-hook");
    assert_eq!(output.status.code(), Some(0));
    serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim()).expect("JSON")
}

/// Un appel par format : Gemini, Claude Code `Bash`, Claude Code `PowerShell`.
fn payloads(cmd: &str, cwd: &Path) -> Vec<(&'static str, Value)> {
    let cwd = cwd.to_str().expect("chemin UTF-8");
    let claude = |tool: &str| {
        json!({ "hook_event_name": "PreToolUse", "tool_name": tool,
                "tool_input": { "command": cmd }, "cwd": cwd })
    };
    vec![
        (
            "gemini",
            json!({ "cwd": cwd,
                    "toolCall": { "name": "run_command", "args": { "CommandLine": cmd } } }),
        ),
        ("claude-bash", claude("Bash")),
        ("claude-powershell", claude("PowerShell")),
    ]
}

fn reason_of(response: &Value) -> Option<String> {
    response["reason"]
        .as_str()
        .or_else(|| response["hookSpecificOutput"]["permissionDecisionReason"].as_str())
        .map(str::to_owned)
}

/// Refus dans les trois formats ; renvoie la raison, qui contient `next`, tient en 1 à 2
/// lignes.
fn refused(cmd: &str, cwd: &Path, next: &str) -> String {
    let mut first = String::new();
    for (format, payload) in payloads(cmd, cwd) {
        let response = invoke_hook(&payload);
        let Some(reason) = reason_of(&response) else {
            panic!("devait refuser `{cmd}` ({format}) : {response}");
        };
        assert!(
            reason.contains(next),
            "`{cmd}` ({format}) : la raison doit contenir `{next}` : {reason}"
        );
        assert!(
            (1..=2).contains(&reason.lines().count()),
            "`{cmd}` ({format}) : 1 à 2 lignes attendues : {reason}"
        );
        first = reason;
    }
    first
}

fn allowed(cmd: &str, cwd: &Path) {
    for (format, payload) in payloads(cmd, cwd) {
        let response = invoke_hook(&payload);
        assert!(
            reason_of(&response).is_none(),
            "devait autoriser `{cmd}` ({format}) : {response}"
        );
    }
}

fn quoted(dir: &Path) -> String {
    format!("\"{}\"", dir.to_str().expect("chemin UTF-8"))
}

#[test]
fn create_without_draft_is_refused_through_every_wrapper_and_format() {
    let dir = with_ci("create-no-draft");
    let elsewhere = Path::new(env!("CARGO_TARGET_TMPDIR"));
    for cmd in [
        "gh pr create --title t --label risk:med".to_owned(),
        "gh -R o/r pr create --title t --label risk:med".to_owned(),
        "gh --repo=o/r pr create --title t --label risk:med".to_owned(),
        "gh pr create -R o/r --title t --label risk:med".to_owned(),
        "gh pr create --repo=o/r --title t --label risk:med".to_owned(),
        "env X=1 gh pr create --title t --label risk:med".to_owned(),
        "sh -c 'gh pr create --title t --label risk:med'".to_owned(),
        "echo hi && gh pr create --title t --label risk:med".to_owned(),
    ] {
        refused(&cmd, &dir, "--draft");
    }
    let from_elsewhere = format!(
        "cd {} && gh pr create --title t --label risk:med",
        quoted(&dir)
    );
    refused(&from_elsewhere, elsewhere, "--draft");
}

#[test]
fn env_chdir_points_the_gate_at_the_designated_repository() {
    let dir = with_ci("env-chdir");
    let elsewhere = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let target = quoted(&dir);
    for flag in [format!("-C {target}"), format!("--chdir={target}")] {
        allowed(
            &format!("env {flag} gh pr create --draft --title t --label risk:med"),
            elsewhere,
        );
        let fix = "gh pr create --draft --label risk:med";
        refused(
            &format!("env {flag} gh pr create --draft --title t --label risk:low"),
            elsewhere,
            fix,
        );
        refused(
            &format!("env {flag} gh pr create --title t --label risk:med"),
            elsewhere,
            "--draft",
        );
    }
}

// Les longues listes de commandes sont réparties en plusieurs tests : sous Windows, chaque appel
// au binaire coûte cher (il lance lui-même `git`), et nextest ne parallélise qu'entre tests.

fn accepted_labels(name: &str, labels: &[&str]) {
    let dir = with_ci(name);
    for label in labels {
        allowed(&format!("gh pr create --draft --title t {label}"), &dir);
    }
}

#[test]
fn create_accepts_the_required_risk_label_in_every_flag_form() {
    accepted_labels(
        "create-labels-flags",
        &[
            "--label risk:med",
            "-l risk:med",
            "--label=risk:med",
            "-lrisk:med",
        ],
    );
}

#[test]
fn create_accepts_the_required_risk_label_among_other_labels() {
    accepted_labels(
        "create-labels-among",
        &[
            "-l=risk:med",
            "--label \"bug,risk:med\"",
            "--label bug --label risk:med",
            "-l bug --label=risk:med,docs",
        ],
    );
}

fn refused_labels(name: &str, labels: &[&str]) {
    let dir = with_ci(name);
    let fix = "gh pr create --draft --label risk:med";
    for label in labels {
        let reason = refused(
            &format!("gh pr create --draft --title t {label}"),
            &dir,
            fix,
        );
        assert!(reason.contains("risk:med"), "{reason}");
    }
}

#[test]
fn create_refuses_a_missing_or_wrong_risk_label() {
    refused_labels(
        "create-labels-wrong",
        &[
            "",
            "--label bug",
            "--label risk:low",
            "--label risk:high",
            "--label=risk:low",
        ],
    );
}

#[test]
fn create_refuses_a_misspelled_or_misplaced_risk_label() {
    refused_labels(
        "create-labels-misspelled",
        &[
            "-l risk:high",
            "--label \"bug,risk:high\"",
            "--label Risk:Med",
            "--label risk:",
            "--title risk:med",
        ],
    );
}

#[test]
fn create_refuses_several_or_quoted_risk_labels() {
    refused_labels(
        "create-labels-several",
        &[
            "--label risk:low --label risk:med",
            "--label risk:low,risk:high",
            "--label risk:med,risk:high",
            "--label risk:med --label risk:med",
            "--body \"--label risk:med\"",
        ],
    );
}

const OPEN: &str = "gh pr create --draft --title t --label risk:med";
const RUN_CI: &str = "sh scripts/ci.sh";

#[test]
fn create_needs_the_ci_stamp() {
    let dir = repo("create-no-ci");
    refused(OPEN, &dir, RUN_CI);

    xtask_ok(&dir, &["stamp-ci"]);
    allowed(OPEN, &dir);
    let elsewhere = Path::new(env!("CARGO_TARGET_TMPDIR"));
    allowed(&format!("cd {} && {OPEN}", quoted(&dir)), elsewhere);
    allowed(&format!("sh -c 'cd {} && {OPEN}'", quoted(&dir)), elsewhere);
}

#[test]
fn create_refuses_a_ci_stamp_made_stale_by_a_commit() {
    let dir = with_ci("create-stale-commit");
    allowed(OPEN, &dir);

    commit_file(&dir, "scripts/b.sh", "y\n");
    refused(OPEN, &dir, RUN_CI);
    let elsewhere = Path::new(env!("CARGO_TARGET_TMPDIR"));
    refused(&format!("cd {} && {OPEN}", quoted(&dir)), elsewhere, RUN_CI);
}

#[test]
fn create_refuses_a_ci_stamp_made_stale_by_the_working_tree() {
    let dir = with_ci("create-stale-ci");
    write(&dir, "scripts/a.sh", "changed\n");
    refused(OPEN, &dir, RUN_CI);
    git(&dir, &["checkout", "--", "scripts/a.sh"]);
    allowed(OPEN, &dir);

    write(&dir, "scripts/new.sh", "untracked\n");
    refused(OPEN, &dir, RUN_CI);
}

#[test]
fn create_follows_a_tier_raised_by_set_tier() {
    let dir = with_ci("create-raised");
    xtask_ok(&dir, &["set-tier", "high"]);
    let reason = refused(OPEN, &dir, "gh pr create --draft --label risk:high");
    assert!(reason.contains("high"), "{reason}");
    allowed("gh pr create --draft --label risk:high", &dir);
}

#[test]
fn create_from_another_head_is_refused() {
    let dir = with_ci("create-head");
    for head in [
        "--head other",
        "-H other",
        "--head=other",
        "-Hother",
        "--head owner:other",
        "--head work",
    ] {
        refused(&format!("{OPEN} {head}"), &dir, "--head");
    }
}

const READY: &str = "gh pr ready";
const STAMP_REVIEW: &str = "stamp-review --author <modèle> --reviewer <modèle> --tier med";

fn refused_without_review(name: &str, commands: &[&str]) {
    let dir = with_ci(name);
    for cmd in commands {
        refused(cmd, &dir, STAMP_REVIEW);
    }
}

#[test]
fn ready_needs_the_review_stamp_with_every_repo_flag_and_format() {
    refused_without_review(
        "ready-absent-flags",
        &[
            READY,
            "gh -R o/r pr ready",
            "gh --repo=o/r pr ready",
            "gh pr ready -R o/r",
            "gh pr ready --repo=o/r",
        ],
    );
}

#[test]
fn ready_needs_the_review_stamp_through_every_wrapper_and_format() {
    refused_without_review(
        "ready-absent-wrappers",
        &[
            "env X=1 gh pr ready",
            "sh -c 'gh pr ready'",
            "echo hi && gh pr ready",
        ],
    );
    let dir = with_ci("ready-absent-cd");
    let elsewhere = Path::new(env!("CARGO_TARGET_TMPDIR"));
    refused(
        &format!("cd {} && {READY}", quoted(&dir)),
        elsewhere,
        STAMP_REVIEW,
    );
}

#[test]
fn ready_is_allowed_with_the_review_stamp_through_every_wrapper_and_format() {
    let dir = with_review("ready-present");
    for cmd in [READY, "gh -R o/r pr ready", "env X=1 gh pr ready"] {
        allowed(cmd, &dir);
    }
    let elsewhere = Path::new(env!("CARGO_TARGET_TMPDIR"));
    allowed(&format!("cd {} && {READY}", quoted(&dir)), elsewhere);
}

#[test]
fn ready_refuses_a_review_stamp_made_stale_by_a_commit() {
    let dir = with_review("ready-stale-commit");
    allowed(READY, &dir);

    commit_file(&dir, "scripts/b.sh", "y\n");
    refused(READY, &dir, RUN_CI);
    xtask_ok(&dir, &["stamp-ci"]);
    refused(READY, &dir, STAMP_REVIEW);

    review(&dir);
    allowed(READY, &dir);
}

#[test]
fn ready_refuses_a_review_stamp_made_stale_by_the_working_tree() {
    let dir = with_review("ready-stale-tree");
    write(&dir, "scripts/a.sh", "changed\n");
    refused(READY, &dir, RUN_CI);
    git(&dir, &["checkout", "--", "scripts/a.sh"]);
    allowed(READY, &dir);

    write(&dir, "scripts/new.sh", "untracked\n");
    refused(READY, &dir, RUN_CI);
    fs::remove_file(dir.join("scripts/new.sh")).expect("suppression");
    allowed(READY, &dir);
}

#[test]
fn ready_refuses_a_review_stamp_of_a_lower_tier_than_set_tier() {
    let dir = with_review("ready-stale-tier");
    xtask_ok(&dir, &["set-tier", "high"]);
    let reason = refused(READY, &dir, "stamp-review --author <modèle>");
    assert!(reason.contains("--tier high"), "{reason}");
}

#[test]
fn ready_refuses_the_same_model_from_med_up() {
    let dir = with_review("ready-same-model");
    let stamp = |author: &str, reviewer: &str, tier: &str| {
        let sha = Command::new("git")
            .current_dir(&dir)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("git rev-parse");
        let sha = String::from_utf8_lossy(&sha.stdout).trim().to_owned();
        let body = json!({ "sha": sha, "clean": true, "author": author,
                           "reviewer": reviewer, "tier": tier });
        fs::write(dir.join(".git/review-stamp.json"), body.to_string()).expect("tampon");
    };
    stamp("claude-sonnet-4", "claude-opus-4", "med");
    allowed(READY, &dir);
    stamp("claude-opus-4", "claude-opus-4-1", "med");
    refused(READY, &dir, "reviewer");
    stamp("claude-opus-4", "claude-opus-4", "high");
    refused(READY, &dir, "reviewer");
    stamp("", "claude-opus-4", "med");
    refused(READY, &dir, "reviewer");
}

#[test]
fn ready_accepts_the_same_model_in_low() {
    let low = repo("ready-low");
    commit_file(&low, "docs/x.md", "doc\n");
    git(&low, &["rm", "-q", "scripts/a.sh"]);
    git(&low, &["commit", "-q", "-m", "docs seulement"]);
    xtask_ok(&low, &["stamp-ci"]);
    xtask_ok(
        &low,
        &[
            "stamp-review",
            "--author",
            "claude-opus-4",
            "--reviewer",
            "claude-opus-4",
            "--tier",
            "low",
        ],
    );
    allowed(READY, &low);
}

#[test]
fn ready_back_to_draft_is_always_allowed() {
    let dir = repo("ready-undo");
    for cmd in [
        "gh pr ready --undo",
        "gh pr ready --undo=true",
        "gh -R o/r pr ready --undo",
        "gh pr ready 123 --undo",
        "sh -c 'gh pr ready --undo'",
    ] {
        allowed(cmd, &dir);
    }
    refused("gh pr ready --undo=false", &dir, "scripts/ci.sh");
}

#[test]
fn ready_with_an_explicit_target_is_refused() {
    let dir = with_review("ready-target");
    for target in [
        "123",
        "work",
        "other-branch",
        "https://github.com/o/r/pull/9",
        "-R o/r 123",
        "123 -R o/r",
        "--repo=o/r 123",
        "--undo=false 123",
    ] {
        let cmd = format!("gh pr ready {target}");
        let reason = refused(&cmd, &dir, "`gh pr ready` sans argument");
        assert!(reason.contains("worktree"), "{reason}");
    }
}

const CREATE_VIA_CLI: &str = "gh pr create --draft --label risk:med";

fn refused_rest(name: &str, commands: &[&str]) {
    let dir = repo(name);
    for cmd in commands {
        refused(cmd, &dir, CREATE_VIA_CLI);
    }
}

#[test]
fn api_cannot_create_a_pull_request_by_rest_with_a_method() {
    refused_rest(
        "api-rest-method",
        &[
            "gh api repos/o/r/pulls -X POST -f title=t",
            "gh api repos/o/r/pulls --method POST",
            "gh api repos/o/r/pulls --method=POST",
            "gh api repos/o/r/pulls -XPOST",
            "gh api -X post repos/o/r/pulls",
            "gh api repos/o/r/pulls -X GET -X POST",
        ],
    );
}

#[test]
fn api_cannot_create_a_pull_request_by_rest_with_fields() {
    refused_rest(
        "api-rest-fields",
        &[
            "gh api /repos/{owner}/{repo}/pulls -f title=t -f head=x -f base=main",
            "gh api repos/o/r/pulls -F draft=false",
            "gh api repos/o/r/pulls -fhead=x",
            "gh api repos/o/r/pulls --field head=x",
            "gh api repos/o/r/pulls --raw-field=head=x",
            "gh api repos/o/r/pulls --input body.json",
        ],
    );
}

#[test]
fn api_cannot_create_a_pull_request_by_rest_through_url_forms_and_wrappers() {
    refused_rest(
        "api-rest-wrappers",
        &[
            "gh api repos/o/r/pulls/ -X POST",
            "gh api repos/o/r/pulls?per_page=1 -f head=x",
            "gh api https://api.github.com/repos/o/r/pulls -X POST",
            "env X=1 gh api repos/o/r/pulls -f head=x",
            "sh -c 'gh api repos/o/r/pulls -f head=x'",
            "echo hi && gh api repos/o/r/pulls -f head=x",
        ],
    );
}

#[test]
fn api_reads_and_other_endpoints_are_allowed() {
    let dir = repo("api-rest-allowed");
    for cmd in [
        "gh api repos/o/r/pulls",
        "gh api repos/o/r/pulls -X GET -f state=open",
        "gh api repos/o/r/pulls/1",
        "gh api repos/o/r/pulls/1/comments -f body=x",
        "gh api repos/o/r/issues/1/comments -f body=\"pulls\"",
        "gh api repos/o/r/issues -X POST -f title=pulls",
    ] {
        allowed(cmd, &dir);
    }
}

#[test]
fn api_cannot_create_or_ready_a_pull_request_by_graphql() {
    let dir = repo("api-graphql");
    for cmd in [
        "gh api graphql -f query='mutation { createPullRequest(input: {}) { id } }'",
        "gh api graphql -F query='mutation { markPullRequestReadyForReview(input: {}) { id } }'",
        "gh api graphql --raw-field=query='mutation{createPullRequest(input:{}){id}}'",
        "gh api graphql -f query='mutation { CREATEPULLREQUEST(input: {}) { id } }'",
        "gh api /graphql -f query='mutation{createPullRequest(input:{}){id}}'",
    ] {
        refused(cmd, &dir, CREATE_VIA_CLI);
    }
    for cmd in [
        "gh api graphql -f query='{ viewer { login } }'",
        "gh api graphql -f query='query { repository(owner:\"o\", name:\"r\") { pullRequests(first:1) { nodes { id } } } }'",
    ] {
        allowed(cmd, &dir);
    }
}

#[test]
fn api_graphql_reads_the_query_from_a_file_or_refuses() {
    let dir = repo("api-graphql-file");
    write(
        &dir,
        "q.graphql",
        "mutation { createPullRequest(input: {}) { id } }",
    );
    write(
        &dir,
        "r.json",
        "{\"query\":\"mutation{markPullRequestReadyForReview(input:{})}\"}",
    );
    write(&dir, "ok.graphql", "{ viewer { login } }");
    for cmd in [
        "gh api graphql -F query=@q.graphql",
        "gh api graphql --input r.json",
        "gh api graphql -F query=@missing.graphql",
        "gh api graphql -F query=@-",
    ] {
        refused(cmd, &dir, CREATE_VIA_CLI);
    }
    allowed("gh api graphql -F query=@ok.graphql", &dir);
}

#[test]
fn the_gate_refuses_when_the_repository_cannot_be_read() {
    let nowhere = Path::new(env!("CARGO_TARGET_TMPDIR")).join("gate-no-such-dir");
    for cmd in [OPEN, READY] {
        refused(cmd, &nowhere, "cargo run -p xtask -- status");
    }
}

#[test]
fn without_xtask_gate_the_pr_commands_are_allowed_but_the_bans_stay() {
    let dir = repo("gate-off");
    for cmd in [
        "gh pr create --title t",
        "gh pr ready",
        "gh pr ready 123",
        "gh api repos/o/r/pulls -X POST -f title=t",
        "gh api graphql -f query='mutation { createPullRequest(input: {}) { id } }'",
    ] {
        for (format, payload) in payloads(cmd, &dir) {
            let response = invoke_hook_with_gate(&payload, false);
            assert!(
                reason_of(&response).is_none(),
                "devait autoriser `{cmd}` ({format}) sans XTASK_GATE : {response}"
            );
        }
    }
    for cmd in [
        "gh pr merge 1",
        "git push origin main",
        "echo x > docs/adr/001.md",
    ] {
        for (format, payload) in payloads(cmd, &dir) {
            let response = invoke_hook_with_gate(&payload, false);
            assert!(
                reason_of(&response).is_some(),
                "devait refuser `{cmd}` ({format}) sans XTASK_GATE : {response}"
            );
        }
    }
}

#[test]
fn draft_is_read_as_a_boolean_flag() {
    let dir = with_ci("draft-forms");
    for cmd in [
        "gh pr create --title t --label risk:med --draft",
        "gh pr create --title t --label risk:med -d",
        "gh pr create --title t --label risk:med --draft=true",
        "gh pr create --draft=false --draft --title t --label risk:med",
        "gh pr create -dt title --label risk:med",
    ] {
        allowed(cmd, &dir);
    }
    for cmd in [
        "gh pr create --title t --label risk:med --draft=false",
        "gh pr create --title t --label risk:med --draft --draft=false",
        "gh pr create --title t --label risk:med --draft=0",
        "gh pr create --title \"--draft\" --label risk:med",
    ] {
        refused(cmd, &dir, "--draft");
    }
}
