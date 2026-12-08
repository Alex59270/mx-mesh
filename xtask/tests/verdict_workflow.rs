//! Forme du workflow `code-review` : déclencheurs, permissions et absence de code de PR.

use std::fs;
use std::path::Path;

fn workflow() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows/code-review.yml");
    fs::read_to_string(path).expect("workflow code-review")
}

fn has_line(text: &str, wanted: &str) -> bool {
    text.lines().any(|line| line.trim() == wanted)
}

#[test]
fn reruns_on_comments_and_on_pushes() {
    let text = workflow();
    assert!(has_line(&text, "issue_comment:"));
    assert!(has_line(&text, "pull_request:"));
    assert!(has_line(&text, "types: [opened, synchronize, reopened]"));
    assert!(has_line(&text, "types: [created, edited, deleted]"));
}

#[test]
fn no_path_filter_so_docs_only_prs_follow_the_rule() {
    let text = workflow();
    assert!(!text.contains("paths:") && !text.contains("paths-ignore:"));
}

#[test]
fn token_is_minimal_and_pr_code_is_never_executed() {
    let text = workflow();
    assert!(!text.contains("pull_request_target"));
    for permission in ["contents: read", "pull-requests: read", "statuses: write"] {
        assert!(has_line(&text, permission), "{permission}");
    }
    assert!(!text.contains("write-all") && !text.contains("contents: write"));
    assert!(text.contains("ref: ${{ github.event.repository.default_branch }}"));
    assert!(!text.contains("github.event.pull_request.head.ref"));
    assert!(!text.contains("${{ github.event.comment.body }}"));
}

#[test]
fn status_context_is_code_review_and_runs_main_xtask() {
    let text = workflow();
    assert!(text.contains("context=code-review"));
    assert!(text.contains("-p xtask -- check-review"));
}

#[test]
fn only_the_commit_status_carries_the_code_review_context() {
    let text = workflow();
    let job_names: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("    name:"))
        .map(|line| line.trim().trim_start_matches("name:").trim())
        .collect();
    assert!(!job_names.is_empty(), "le job a un nom");
    assert!(!job_names.contains(&"code-review"), "{job_names:?}");
}

fn verdict_script() -> String {
    let text = workflow();
    let mut lines = text
        .lines()
        .skip_while(|line| !line.contains("name: Verdict code-review"));
    lines
        .by_ref()
        .find(|line| line.trim() == "run: |")
        .expect("étape de verdict");
    lines
        .take_while(|line| line.starts_with("          ") || line.trim().is_empty())
        .map(|line| line.get(10..).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

struct Run {
    code: Option<i32>,
    gh_calls: String,
}

fn run_verdict(case: &str, event: &str, from_fork: &str, xtask_code: i32) -> Run {
    use std::process::Command;
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("verdict-{case}"));
    let _ = fs::remove_dir_all(&dir);
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).expect("répertoire");
    let log = dir.join("gh.log");
    let write = |name: &str, body: &str| {
        let path = bin.join(name);
        fs::write(&path, body).expect("écriture");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("droits");
        }
    };
    write(
        "gh",
        "#!/bin/sh\necho \"$@\" >> \"$GH_LOG\"\ncase \"$*\" in *comments*) echo '[]';; esac\n",
    );
    write("cargo", "#!/bin/sh\nexit \"$XTASK_CODE\"\n");
    fs::write(dir.join("script.sh"), verdict_script()).expect("script");
    let path = format!(
        "{}{}{}",
        bin.display(),
        if cfg!(windows) { ";" } else { ":" },
        std::env::var("PATH").unwrap_or_default()
    );
    let status = Command::new("bash")
        .arg("script.sh")
        .current_dir(&dir)
        .env("PATH", path)
        .env("GH_LOG", &log)
        .env("XTASK_CODE", xtask_code.to_string())
        .env("EVENT", event)
        .env("FROM_FORK", from_fork)
        .env("REPO", "o/r")
        .env("PR", "7")
        .env("PR_HEAD", "abcdef1")
        .status()
        .expect("lancement de bash");
    Run {
        code: status.code(),
        gh_calls: fs::read_to_string(&log).unwrap_or_default(),
    }
}

#[test]
fn missing_verdict_on_pull_request_exits_zero_and_only_non_fork_writes_failure_status() {
    for (case, from_fork, writes_status) in [("pr", "false", true), ("pr-fork", "true", false)] {
        let run = run_verdict(case, "pull_request", from_fork, 1);
        assert_eq!(run.code, Some(0), "{}", run.gh_calls);
        assert_eq!(
            run.gh_calls.contains("state=failure"),
            writes_status,
            "{}",
            run.gh_calls
        );
    }
}

#[test]
fn missing_verdict_on_comment_exits_zero_and_fails_the_status() {
    let run = run_verdict("comment", "issue_comment", "false", 1);
    assert_eq!(run.code, Some(0));
    assert!(run.gh_calls.contains("state=failure"), "{}", run.gh_calls);
}

#[test]
fn approved_verdict_writes_success_and_unreadable_input_still_fails_the_job() {
    let run = run_verdict("approved", "pull_request", "false", 0);
    assert_eq!(run.code, Some(0));
    assert!(run.gh_calls.contains("state=success"), "{}", run.gh_calls);
    let run = run_verdict("unreadable", "pull_request", "false", 2);
    assert_eq!(run.code, Some(2));
    assert!(run.gh_calls.contains("state=error"), "{}", run.gh_calls);
}
