//! Forme et comportement du workflow `project-sync` : déclencheurs, permissions minimales,
//! résolution GraphQL dynamique, garde fork et sortie 0 sans `PROJECT_TOKEN`.

use std::fs;
use std::path::Path;
use std::process::Command;

fn workflow() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows/project-sync.yml");
    fs::read_to_string(path).expect("workflow project-sync")
}

fn has_line(text: &str, wanted: &str) -> bool {
    text.lines().any(|line| line.trim() == wanted)
}

#[test]
fn declares_all_required_triggers_and_event_types() {
    let text = workflow();
    assert!(has_line(&text, "issues:"));
    assert!(has_line(
        &text,
        "types: [opened, edited, closed, reopened, labeled, unlabeled, assigned, unassigned]"
    ));
    assert!(has_line(&text, "pull_request:"));
    assert!(has_line(
        &text,
        "types: [opened, edited, closed, reopened, converted_to_draft, ready_for_review, synchronize]"
    ));
    assert!(has_line(&text, "issue_comment:"));
    assert!(has_line(&text, "types: [created, edited, deleted]"));
    assert!(has_line(&text, "workflow_run:"));
    assert!(has_line(&text, "workflows: [ci]"));
    assert!(has_line(&text, "types: [completed]"));
    assert!(has_line(&text, "workflow_dispatch:"));
}

#[test]
fn token_is_minimal_and_untrusted_pr_code_or_bodies_are_never_executed() {
    let text = workflow();
    assert!(!text.contains("pull_request_target"));
    for permission in [
        "contents: read",
        "issues: read",
        "pull-requests: read",
        "actions: read",
    ] {
        assert!(has_line(&text, permission), "{permission}");
    }
    assert!(!text.contains("write-all") && !text.contains("contents: write"));
    assert!(text.contains("ref: ${{ github.event.repository.default_branch }}"));
    assert!(!text.contains("github.event.pull_request.head.ref"));
    assert!(!text.contains("${{ github.event.comment.body }}"));
    assert!(!text.contains("${{ github.event.issue.body }}"));
    assert!(!text.contains("${{ github.event.pull_request.body }}"));
}

#[test]
fn resolves_project_dynamically_via_graphql_and_calls_xtask_project_status() {
    let text = workflow();
    assert!(text.contains("PROJECT_OWNER: Alex59270"));
    assert!(text.contains("PROJECT_NUMBER: \"1\""));
    assert!(text.contains("PROJECT_FIELD: Status"));
    assert!(text.contains("projectV2(number: $number)"));
    assert!(text.contains("addProjectV2ItemById"));
    assert!(text.contains("updateProjectV2ItemFieldValue"));
    assert!(text.contains("-p xtask -- project-status"));
    assert!(
        !text.contains("PVT_"),
        "aucun ID opaque de projet codé en dur"
    );
    assert!(
        !text.contains("PVTSSF_"),
        "aucun ID opaque de champ codé en dur"
    );
}

fn sync_script() -> String {
    let text = workflow();
    let mut lines = text
        .lines()
        .skip_while(|line| !line.contains("name: Synchroniser le statut"));
    lines
        .by_ref()
        .find(|line| line.trim() == "run: |")
        .expect("étape de synchronisation");
    lines
        .take_while(|line| line.starts_with("          ") || line.trim().is_empty())
        .map(|line| line.get(10..).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

fn bash_program() -> &'static str {
    #[cfg(windows)]
    {
        let git_bash = r"C:\Program Files\Git\bin\bash.exe";
        if Path::new(git_bash).exists() {
            return git_bash;
        }
    }
    "bash"
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    gh_calls: String,
}

fn run_sync(case: &str, event: &str, from_fork: &str, project_token: &str) -> Run {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("project-sync-{case}"));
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
    write("gh", "#!/bin/sh\necho \"$@\" >> \"$GH_LOG\"\nexit 99\n");
    write("cargo", "#!/bin/sh\nexit 99\n");
    fs::write(dir.join("script.sh"), sync_script()).expect("script");
    let path = format!(
        "{}{}{}",
        bin.display(),
        if cfg!(windows) { ";" } else { ":" },
        std::env::var("PATH").unwrap_or_default()
    );
    let output = Command::new(bash_program())
        .arg("script.sh")
        .current_dir(&dir)
        .env("PATH", path)
        .env("GH_LOG", &log)
        .env("GITHUB_TOKEN", "ghs_test")
        .env("PROJECT_TOKEN", project_token)
        .env("PROJECT_OWNER", "Alex59270")
        .env("PROJECT_NUMBER", "1")
        .env("PROJECT_FIELD", "Status")
        .env("REPO", "Alex59270/mx-mesh")
        .env("EVENT", event)
        .env("ISSUE_NUMBER", "185")
        .env("PR_NUMBER", "190")
        .env(
            "WORKFLOW_RUN_SHA",
            "0123456789abcdef0123456789abcdef01234567",
        )
        .env("DISPATCH_NUMBER", "")
        .env("FROM_FORK", from_fork)
        .output()
        .expect("lancement de bash");
    Run {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        gh_calls: fs::read_to_string(&log).unwrap_or_default(),
    }
}

#[test]
fn missing_project_token_exits_zero_with_explicit_message_and_no_api_call() {
    let run = run_sync("no-token", "pull_request", "false", "");
    assert_eq!(run.code, Some(0), "stderr: {}", run.stderr);
    assert!(
        run.stdout.contains("PROJECT_TOKEN"),
        "stdout: {}",
        run.stdout
    );
    assert!(run.gh_calls.is_empty(), "gh_calls: {}", run.gh_calls);
}

#[test]
fn fork_pr_and_fork_workflow_run_exit_zero_without_api_calls() {
    for (case, event) in [
        ("fork-pr", "pull_request"),
        ("fork-workflow-run", "workflow_run"),
    ] {
        let run = run_sync(case, event, "true", "ghp_secret");
        assert_eq!(run.code, Some(0), "{case} stderr: {}", run.stderr);
        assert!(run.stdout.contains("fork"), "{case} stdout: {}", run.stdout);
        assert!(run.gh_calls.is_empty(), "{case} gh_calls: {}", run.gh_calls);
    }
}

#[test]
fn sync_script_has_valid_bash_syntax() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("project-sync-syntax");
    fs::create_dir_all(&dir).expect("répertoire");
    let script = dir.join("script.sh");
    fs::write(&script, sync_script()).expect("écriture");
    let output = Command::new(bash_program())
        .args(["-n"])
        .arg(&script)
        .output()
        .expect("lancement de bash -n");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
