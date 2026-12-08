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
