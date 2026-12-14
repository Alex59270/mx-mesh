//! `xtask project-status` jugé par le binaire : calcul de la colonne du GitHub Project
//! (`À cadrer`, `Prêt`, `Bloqué`, `En cours`, `En relecture`, `Prêt à fusionner`, `Fait`)
//! et extraction des issues liées (`Closes/Fixes/Resolves #N`).

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const OLD_SHA: &str = "fedcba9876543210fedcba9876543210fedcba98";

fn run_with_file(name: &str, json: &str) -> Output {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("project-status");
    fs::create_dir_all(&dir).expect("répertoire");
    let file = dir.join(format!("{name}.json"));
    fs::write(&file, json).expect("écriture");
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["project-status", "--input"])
        .arg(&file)
        .output()
        .expect("lancement de xtask")
}

fn parse_output(output: &Output) -> Value {
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("sortie JSON valide")
}

#[test]
fn closed_issue_is_fait_regardless_of_labels_or_assignees() {
    let input = r#"{
        "kind": "issue",
        "state": "closed",
        "labels": ["blocked", "needs-triage", "ready-for-agent"],
        "assignees": ["Alex59270"]
    }"#;
    let out = parse_output(&run_with_file("issue-closed", input));
    assert_eq!(out["status"], "Fait");
    assert_eq!(out["linked_issues"], serde_json::json!([]));
}

#[test]
fn open_issue_blocked_beats_triage_assignee_and_ready() {
    let input = r#"{
        "kind": "issue",
        "state": "open",
        "labels": ["blocked", "needs-triage", "ready-for-agent"],
        "assignees": ["Alex59270"]
    }"#;
    let out = parse_output(&run_with_file("issue-blocked", input));
    assert_eq!(out["status"], "Bloqué");
}

#[test]
fn open_issue_triage_labels_map_to_a_cadrer_and_beat_assignee_and_ready() {
    for label in ["needs-triage", "needs-info", "ready-for-human"] {
        let input = format!(
            r#"{{"kind":"issue","state":"open","labels":["{label}","ready-for-agent"],"assignees":["Alex59270"]}}"#
        );
        let out = parse_output(&run_with_file(&format!("issue-{label}"), &input));
        assert_eq!(out["status"], "À cadrer", "label {label}");
    }
}

#[test]
fn open_issue_assigned_beats_ready_for_agent() {
    let input = r#"{
        "kind": "issue",
        "state": "open",
        "labels": ["ready-for-agent"],
        "assignees": ["Alex59270"]
    }"#;
    let out = parse_output(&run_with_file("issue-assigned", input));
    assert_eq!(out["status"], "En cours");
}

#[test]
fn open_issue_ready_for_agent_unassigned_is_pret() {
    let input = r#"{
        "kind": "issue",
        "state": "open",
        "labels": ["area:repo", "ready-for-agent"],
        "assignees": []
    }"#;
    let out = parse_output(&run_with_file("issue-ready", input));
    assert_eq!(out["status"], "Prêt");
}

#[test]
fn open_issue_without_triage_or_ready_label_defaults_to_en_cours() {
    let input = r#"{
        "kind": "issue",
        "state": "open",
        "labels": ["area:mesh"],
        "assignees": []
    }"#;
    let out = parse_output(&run_with_file("issue-prd-default", input));
    assert_eq!(out["status"], "En cours");
}

fn green_checks() -> Value {
    json!([
        {"name": "scope", "conclusion": "success"},
        {"name": "check (ubuntu-latest)", "conclusion": "success"},
        {"name": "mutants", "conclusion": "success"},
        {"name": "fuzz-build", "conclusion": "success"}
    ])
}

fn approval_comment(association: &str, sha: &str) -> Value {
    json!({
        "author_association": association,
        "body": format!("code-review : APPROUVÉ @{sha}\n\nDeux axes.")
    })
}

#[test]
fn closed_or_merged_pr_is_fait_even_if_draft_or_failing() {
    for (case, state, merged) in [
        ("pr-closed", "closed", false),
        ("pr-merged-flag", "open", true),
        ("pr-merged-state", "merged", true),
    ] {
        let input = json!({
            "kind": "pr",
            "state": state,
            "merged": merged,
            "is_draft": true,
            "ci_checks": [{"name": "check (ubuntu-latest)", "conclusion": "failure"}]
        });
        let out = parse_output(&run_with_file(case, &input.to_string()));
        assert_eq!(out["status"], "Fait", "{case}");
    }
}

#[test]
fn draft_pr_is_en_cours_even_when_approved_and_ci_green() {
    let input = json!({
        "kind": "pr",
        "state": "open",
        "merged": false,
        "is_draft": true,
        "head_sha": HEAD,
        "comments": [approval_comment("OWNER", HEAD)],
        "ci_checks": green_checks()
    });
    let out = parse_output(&run_with_file("pr-draft", &input.to_string()));
    assert_eq!(out["status"], "En cours");
}

#[test]
fn pr_approved_with_green_ci_is_pret_a_fusionner() {
    let cases = [
        ("pr-ready-code", HEAD, green_checks()),
        (
            "pr-ready-docs-only",
            &HEAD[..7],
            json!([
                {"name": "scope", "conclusion": "success"},
                {"name": "check (ubuntu-latest)", "conclusion": "skipped"},
                {"name": "mutants", "conclusion": "skipped"},
                {"name": "fuzz-build", "conclusion": "skipped"}
            ]),
        ),
        (
            "pr-ready-non-rust",
            HEAD,
            json!([
                {"name": "scope", "conclusion": "success"},
                {"name": "check (ubuntu-latest)", "conclusion": "success"},
                {"name": "mutants", "conclusion": "skipped"},
                {"name": "fuzz-build", "conclusion": "skipped"}
            ]),
        ),
    ];
    for (case, sha, ci_checks) in cases {
        let input = json!({
            "kind": "pr",
            "state": "open",
            "is_draft": false,
            "head_sha": HEAD,
            "comments": [approval_comment("COLLABORATOR", sha)],
            "ci_checks": ci_checks
        });
        let out = parse_output(&run_with_file(case, &input.to_string()));
        assert_eq!(out["status"], "Prêt à fusionner", "{case}");
    }
}

#[test]
fn pr_with_any_failing_ci_check_is_en_cours_even_if_approved() {
    for conclusion in ["failure", "timed_out", "cancelled"] {
        let input = json!({
            "kind": "pr",
            "state": "open",
            "is_draft": false,
            "head_sha": HEAD,
            "comments": [approval_comment("OWNER", HEAD)],
            "ci_checks": [
                {"name": "scope", "conclusion": "success"},
                {"name": "check (ubuntu-latest)", "conclusion": "success"},
                {"name": "mutants", "conclusion": conclusion}
            ]
        });
        let out = parse_output(&run_with_file(
            &format!("pr-fail-{conclusion}"),
            &input.to_string(),
        ));
        assert_eq!(out["status"], "En cours", "conclusion {conclusion}");
    }
}

#[test]
fn pr_missing_green_ci_or_valid_verdict_is_en_relecture() {
    let cases = [
        ("pr-no-checks-no-review", json!([]), json!([])),
        (
            "pr-approved-empty-checks",
            json!([approval_comment("OWNER", HEAD)]),
            json!([]),
        ),
        ("pr-green-no-review", json!([]), green_checks()),
        (
            "pr-green-stale-review",
            json!([approval_comment("OWNER", OLD_SHA)]),
            green_checks(),
        ),
        (
            "pr-green-untrusted-review",
            json!([approval_comment("CONTRIBUTOR", HEAD)]),
            green_checks(),
        ),
        (
            "pr-approved-job-in-progress-empty",
            json!([approval_comment("OWNER", HEAD)]),
            json!([
                {"name": "scope", "conclusion": "success"},
                {"name": "check (ubuntu-latest)", "conclusion": ""}
            ]),
        ),
        (
            "pr-approved-job-in-progress-null",
            json!([approval_comment("OWNER", HEAD)]),
            json!([
                {"name": "scope", "conclusion": "success"},
                {"name": "check (ubuntu-latest)", "conclusion": null}
            ]),
        ),
        (
            "pr-approved-all-skipped",
            json!([approval_comment("OWNER", HEAD)]),
            json!([
                {"name": "scope", "conclusion": "skipped"},
                {"name": "check (ubuntu-latest)", "conclusion": "skipped"}
            ]),
        ),
        (
            "pr-approved-neutral-check",
            json!([approval_comment("OWNER", HEAD)]),
            json!([
                {"name": "scope", "conclusion": "success"},
                {"name": "check (ubuntu-latest)", "conclusion": "neutral"}
            ]),
        ),
    ];
    for (name, comments, ci_checks) in cases {
        let input = json!({
            "kind": "pr",
            "state": "open",
            "is_draft": false,
            "head_sha": HEAD,
            "comments": comments,
            "ci_checks": ci_checks
        });
        let out = parse_output(&run_with_file(name, &input.to_string()));
        assert_eq!(out["status"], "En relecture", "{name}");
    }
}

#[test]
fn open_issue_linked_to_open_pr_inherits_pr_status() {
    let approved_pr = json!({
        "state": "open",
        "is_draft": false,
        "head_sha": HEAD,
        "comments": [approval_comment("OWNER", HEAD)],
        "ci_checks": green_checks()
    });
    let issue_with_approved = json!({
        "kind": "issue",
        "state": "open",
        "labels": ["blocked", "needs-triage", "ready-for-agent"],
        "linked_pr": approved_pr
    });
    let out = parse_output(&run_with_file(
        "issue-open-pr-ready",
        &issue_with_approved.to_string(),
    ));
    assert_eq!(out["status"], "Prêt à fusionner");

    let draft_pr = json!({
        "state": "open",
        "is_draft": true
    });
    let issue_with_draft = json!({
        "kind": "issue",
        "state": "open",
        "labels": ["ready-for-agent"],
        "linked_pr": draft_pr
    });
    let out = parse_output(&run_with_file(
        "issue-open-pr-draft",
        &issue_with_draft.to_string(),
    ));
    assert_eq!(out["status"], "En cours");

    let closed_issue_with_open_pr = json!({
        "kind": "issue",
        "state": "closed",
        "linked_pr": {
            "state": "open",
            "is_draft": false
        }
    });
    let out = parse_output(&run_with_file(
        "issue-closed-beats-open-pr",
        &closed_issue_with_open_pr.to_string(),
    ));
    assert_eq!(out["status"], "Fait");

    let open_issue_with_closed_pr = json!({
        "kind": "issue",
        "state": "open",
        "labels": ["ready-for-agent"],
        "linked_pr": {
            "state": "closed",
            "merged": false
        }
    });
    let out = parse_output(&run_with_file(
        "issue-open-closed-pr-ignored",
        &open_issue_with_closed_pr.to_string(),
    ));
    assert_eq!(out["status"], "Prêt");
}

#[test]
fn pr_extracts_case_insensitive_deduplicated_linked_issues() {
    let input = json!({
        "kind": "pr",
        "state": "open",
        "body": "Closes #185\nfixes   #12, RESOLVES #99.\n(Closes: #185) and Fixes #42\nfixes\t#12"
    });
    let out = parse_output(&run_with_file("pr-linked-issues", &input.to_string()));
    assert_eq!(out["linked_issues"], json!([12, 42, 99, 185]));

    let closed = json!({
        "kind": "pr",
        "state": "closed",
        "merged": true,
        "body": "Resolves #7"
    });
    let out = parse_output(&run_with_file("pr-closed-linked", &closed.to_string()));
    assert_eq!(out["status"], "Fait");
    assert_eq!(out["linked_issues"], json!([7]));
}

#[test]
fn non_closing_references_and_malformed_tokens_are_ignored() {
    let input = json!({
        "kind": "pr",
        "state": "open",
        "body": "discloses #1 prefixes #2 unresolves #3 See #4 Closes#5 Closes\n#6 Closes #0 Closes #7abc Closes #99999999999999999999999999 Closes # closes_extra #8 éCloses #9 Closes #10é Closes #11_2 —Closes #42—"
    });
    let out = parse_output(&run_with_file("pr-non-closing", &input.to_string()));
    assert_eq!(out["linked_issues"], json!([42]));
}

#[test]
fn reads_json_from_stdin_when_no_input_flag_is_given() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("project-status")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("lancement de xtask");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(br#"{"kind":"issue","state":"OPEN","labels":["Ready-For-Agent"]}"#)
        .expect("écriture stdin");
    let output = child.wait_with_output().expect("attente");
    let out = parse_output(&output);
    assert_eq!(out["status"], "Prêt");
}

#[test]
fn unapproved_pr_with_failing_ci_and_nullable_fields_behaves_consistently() {
    let failing = json!({
        "kind": "pr",
        "state": "OPEN",
        "merged": false,
        "is_draft": false,
        "head_sha": null,
        "body": null,
        "comments": [{"body": null, "author_association": null}],
        "ci_checks": [
            {"name": "check (ubuntu-latest)", "conclusion": "FAILURE"},
            {"name": "check (windows-latest)", "conclusion": "SUCCESS"}
        ]
    });
    let out = parse_output(&run_with_file("pr-unapproved-fail", &failing.to_string()));
    assert_eq!(out["status"], "En cours");
    assert_eq!(out["linked_issues"], json!([]));

    let no_sha = json!({
        "kind": "pr",
        "state": "open",
        "head_sha": null,
        "comments": [approval_comment("OWNER", HEAD)],
        "ci_checks": green_checks()
    });
    let out = parse_output(&run_with_file("pr-no-sha", &no_sha.to_string()));
    assert_eq!(out["status"], "En relecture");

    let null_linked = json!({
        "kind": "issue",
        "state": "open",
        "labels": ["BLOCKED"],
        "linked_pr": null
    });
    let out = parse_output(&run_with_file("issue-null-pr", &null_linked.to_string()));
    assert_eq!(out["status"], "Bloqué");

    let merged_open_pr = json!({
        "kind": "issue",
        "state": "open",
        "labels": ["ready-for-agent"],
        "linked_pr": {"state": "open", "merged": true}
    });
    let out = parse_output(&run_with_file(
        "issue-merged-pr",
        &merged_open_pr.to_string(),
    ));
    assert_eq!(out["status"], "Prêt");
}

#[test]
fn invalid_json_unknown_values_and_bad_args_exit_with_code_two() {
    let bad_inputs = [
        ("syntax", "{not json"),
        ("top-array", "[]"),
        ("missing-kind", r#"{"state":"open"}"#),
        ("unknown-kind", r#"{"kind":"discussion","state":"open"}"#),
        ("missing-state", r#"{"kind":"issue"}"#),
        ("bad-issue-state", r#"{"kind":"issue","state":"merged"}"#),
        ("bad-pr-state", r#"{"kind":"pr","state":"draft"}"#),
        (
            "bad-labels-type",
            r#"{"kind":"issue","state":"open","labels":"blocked"}"#,
        ),
        (
            "bad-label-elem",
            r#"{"kind":"issue","state":"open","labels":[1]}"#,
        ),
        (
            "bad-assignees-type",
            r#"{"kind":"issue","state":"open","assignees":"me"}"#,
        ),
        (
            "bad-assignee-elem",
            r#"{"kind":"issue","state":"open","assignees":[false]}"#,
        ),
        (
            "bad-linked-pr-type",
            r#"{"kind":"issue","state":"open","linked_pr":"x"}"#,
        ),
        (
            "bad-linked-pr-state",
            r#"{"kind":"issue","state":"open","linked_pr":{"state":"?"}}"#,
        ),
        (
            "bad-merged",
            r#"{"kind":"pr","state":"open","merged":"yes"}"#,
        ),
        ("bad-draft", r#"{"kind":"pr","state":"open","is_draft":1}"#),
        (
            "bad-head-type",
            r#"{"kind":"pr","state":"open","head_sha":123}"#,
        ),
        (
            "bad-head-empty",
            r#"{"kind":"pr","state":"open","head_sha":""}"#,
        ),
        (
            "bad-head-short",
            r#"{"kind":"pr","state":"open","head_sha":"123456"}"#,
        ),
        (
            "bad-head-nonhex",
            r#"{"kind":"pr","state":"open","head_sha":"zzzzzzz"}"#,
        ),
        ("bad-body-type", r#"{"kind":"pr","state":"open","body":42}"#),
        (
            "bad-comments-type",
            r#"{"kind":"pr","state":"open","comments":{}}"#,
        ),
        (
            "bad-comment-elem",
            r#"{"kind":"pr","state":"open","comments":["x"]}"#,
        ),
        (
            "bad-comment-body",
            r#"{"kind":"pr","state":"open","comments":[{"body":1}]}"#,
        ),
        (
            "bad-comment-assoc",
            r#"{"kind":"pr","state":"open","comments":[{"author_association":1}]}"#,
        ),
        (
            "bad-checks-type",
            r#"{"kind":"pr","state":"open","ci_checks":{}}"#,
        ),
        (
            "bad-check-elem",
            r#"{"kind":"pr","state":"open","ci_checks":["x"]}"#,
        ),
        (
            "bad-check-name",
            r#"{"kind":"pr","state":"open","ci_checks":[{}]}"#,
        ),
        (
            "bad-check-conclusion",
            r#"{"kind":"pr","state":"open","ci_checks":[{"name":"ci","conclusion":1}]}"#,
        ),
    ];
    for (name, body) in bad_inputs {
        let output = run_with_file(&format!("err-{name}"), body);
        assert_eq!(output.status.code(), Some(2), "case {name}");
    }

    for args in [
        &["project-status", "--unknown"][..],
        &["project-status", "--input"][..],
        &["project-status", "--input", "a.json", "--extra"][..],
        &["project-status", "--input", "fichier-introuvable-185.json"][..],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .args(args)
            .output()
            .expect("lancement de xtask");
        assert_eq!(output.status.code(), Some(2), "args {args:?}");
    }
}
