//! Tests d'intégration du binaire `xtask guard-hook` (protocole JSON `PreToolUse` sur
//! `stdin`/`stdout`, code de sortie 0 systématique).

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn invoke_hook(payload: &Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_xtask"))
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
    assert_eq!(
        output.status.code(),
        Some(0),
        "guard-hook doit toujours sortir avec 0 : {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim();
    assert!(
        !trimmed.contains('\n'),
        "la sortie JSON doit tenir sur une seule ligne : {trimmed:?}"
    );
    serde_json::from_str(trimmed).expect("JSON valide attendu sur stdout")
}

fn run_command_payload(cmd: &str, cwd: &str) -> Value {
    json!({
        "cwd": cwd,
        "toolCall": {
            "name": "run_command",
            "args": { "CommandLine": cmd }
        }
    })
}

fn file_payload(tool: &str, path: &str) -> Value {
    json!({
        "cwd": ".",
        "toolCall": {
            "name": tool,
            "args": { "Path": path }
        }
    })
}

fn assert_denied(response: &Value, context: &str) {
    assert_eq!(
        response["decision"].as_str(),
        Some("deny"),
        "devait bloquer `{context}` : {response}"
    );
    assert!(
        response["reason"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty()),
        "raison attendue pour `{context}` : {response}"
    );
}

fn assert_allowed(response: &Value, context: &str) {
    assert_eq!(
        response["decision"].as_str(),
        Some("allow"),
        "devait autoriser `{context}` : {response}"
    );
}

#[test]
fn blocks_gh_merge_git_push_main_and_docs_adr() {
    for cmd in [
        "gh pr merge",
        "gh pr merge 42",
        "gh -R owner/repo pr merge 42",
        "echo ok && gh pr merge 1",
        "gh api repos/o/r/pulls/1/merge",
        "gh api -X PUT repos/o/r/merges",
        "git push origin main",
        "git push origin HEAD:refs/heads/main",
        "git push --force-with-lease origin main",
        "git push --all",
        "echo hi > docs/adr/001.md",
        "echo hi > docs/./adr/001.md",
        "echo hi > docs/x/../adr/001.md",
        "cd docs && echo hi > adr/001.md",
        r#"bash -c "git push origin main""#,
        r#"powershell -Command "gh pr merge""#,
        "mkdir -p docs/adr",
    ] {
        let response = invoke_hook(&run_command_payload(cmd, "."));
        assert_denied(&response, cmd);
    }

    for (tool, path) in [
        ("write_file", "docs/adr/001.md"),
        ("write_file", "docs/./adr/001.md"),
        ("write_file", "docs//adr/001.md"),
        ("write_file", "docs/x/../adr/001.md"),
        ("edit_file", r"C:\repo\docs\adr\001.md"),
    ] {
        let response = invoke_hook(&file_payload(tool, path));
        assert_denied(&response, &format!("{tool} {path}"));
    }
}

#[test]
fn allows_safe_commands_and_file_writes() {
    for cmd in [
        "git push origin feature-branch",
        "gh pr create --title \"fix\"",
        "git status",
    ] {
        let response = invoke_hook(&run_command_payload(cmd, "."));
        assert_allowed(&response, cmd);
    }

    let response = invoke_hook(&file_payload("write_file", "docs/DECISIONS.md"));
    assert_allowed(&response, "write_file docs/DECISIONS.md");
}

fn init_temp_git_repo(name: &str, branch: &str) -> String {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("guard-hook-{name}"));
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("nettoyage repo temporaire");
    }
    fs::create_dir_all(&dir).expect("création repo temporaire");
    let status = Command::new("git")
        .args(["init", "-q", "-b", branch])
        .current_dir(&dir)
        .status()
        .expect("lancement git init");
    assert!(status.success(), "git init a échoué");
    dir.to_str().expect("chemin UTF-8").to_owned()
}

#[test]
fn bare_git_push_depends_on_current_branch() {
    let on_main = init_temp_git_repo("on-main", "main");
    let response = invoke_hook(&run_command_payload("git push", &on_main));
    assert_denied(&response, "bare git push on main");

    let response = invoke_hook(&run_command_payload("git push origin", &on_main));
    assert_denied(&response, "git push origin on main");

    let on_feature = init_temp_git_repo("on-feature", "feat/lint");
    let response = invoke_hook(&run_command_payload("git push", &on_feature));
    assert_allowed(&response, "bare git push on feat/lint");
}

#[test]
fn agents_hooks_json_wires_guard_hook_for_pre_tool_use() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.agents/hooks.json");
    let raw = fs::read_to_string(&path).expect("lecture de .agents/hooks.json");
    let config: Value = serde_json::from_str(&raw).expect("JSON valide dans .agents/hooks.json");
    let entries: Vec<&Value> = config
        .as_object()
        .expect("objet JSON racine attendu")
        .values()
        .filter_map(|group| group.get("PreToolUse").and_then(Value::as_array))
        .flatten()
        .collect();
    assert!(
        !entries.is_empty(),
        "aucune entrée PreToolUse dans {}",
        path.display()
    );

    let matching = entries
        .into_iter()
        .find(|entry| {
            let Some(matcher) = entry.get("matcher").and_then(Value::as_str) else {
                return false;
            };
            let tools: Vec<&str> = matcher.split('|').collect();
            ["run_command", "write_file", "edit_file"]
                .iter()
                .all(|tool| tools.contains(tool))
        })
        .expect("entrée PreToolUse couvrant run_command, write_file et edit_file");

    let commands: Vec<&str> = matching
        .get("hooks")
        .and_then(Value::as_array)
        .expect("liste hooks attendue")
        .iter()
        .filter_map(|hook| hook.get("command").and_then(Value::as_str))
        .collect();
    let expected = "cargo run -q --target-dir target/guard-hook -p xtask -- guard-hook";
    assert!(
        commands.contains(&expected),
        "commande `{expected}` absente : {commands:?}"
    );
    assert!(
        commands
            .iter()
            .all(|cmd| !cmd.contains("--manifest-path ../Cargo.toml")),
        "ne pas utiliser `--manifest-path ../Cargo.toml` : {commands:?}"
    );
    let gitignore = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.gitignore"))
        .expect("lecture de .gitignore");
    assert!(
        gitignore
            .lines()
            .any(|line| line.trim() == "/.agents/target"),
        "`.gitignore` doit ignorer `/.agents/target` pour le cache isolé du hook"
    );
}

fn claude_command_payload(tool: &str, cmd: &str, cwd: &str) -> Value {
    json!({
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": { "command": cmd },
        "cwd": cwd
    })
}

fn claude_file_payload(tool: &str, path: &str, cwd: &str) -> Value {
    json!({
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": { "file_path": path },
        "cwd": cwd
    })
}

fn assert_claude_denied(response: &Value, context: &str) {
    let output = &response["hookSpecificOutput"];
    assert_eq!(
        output["hookEventName"].as_str(),
        Some("PreToolUse"),
        "devait bloquer `{context}` : {response}"
    );
    assert_eq!(
        output["permissionDecision"].as_str(),
        Some("deny"),
        "devait bloquer `{context}` : {response}"
    );
    assert!(
        output["permissionDecisionReason"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty()),
        "raison attendue pour `{context}` : {response}"
    );
}

fn assert_claude_allowed(response: &Value, context: &str) {
    assert!(
        response.get("hookSpecificOutput").is_none() && response.get("decision").is_none(),
        "devait autoriser `{context}` : {response}"
    );
}

#[test]
fn claude_format_blocks_the_same_commands_as_gemini() {
    for tool in ["Bash", "PowerShell"] {
        for cmd in [
            "gh pr merge",
            "gh pr merge 42",
            "gh -R owner/repo pr merge 42",
            "echo ok && gh pr merge 1",
            "gh api repos/o/r/pulls/1/merge",
            "gh api -X PUT repos/o/r/merges",
            "git push origin main",
            "git push origin HEAD:refs/heads/main",
            "git push --force-with-lease origin main",
            "git push --all",
            "echo hi > docs/adr/001.md",
            "echo hi > docs/./adr/001.md",
            "echo hi > docs/x/../adr/001.md",
            "cd docs && echo hi > adr/001.md",
            r#"bash -c "git push origin main""#,
            r#"powershell -Command "gh pr merge""#,
            "mkdir -p docs/adr",
        ] {
            let response = invoke_hook(&claude_command_payload(tool, cmd, "."));
            assert_claude_denied(&response, &format!("{tool} {cmd}"));
        }
    }
}

#[test]
fn claude_format_allows_safe_commands_and_file_writes() {
    for tool in ["Bash", "PowerShell"] {
        for cmd in [
            "git push origin feature-branch",
            "gh pr create --title \"fix\"",
            "git status",
        ] {
            let response = invoke_hook(&claude_command_payload(tool, cmd, "."));
            assert_claude_allowed(&response, &format!("{tool} {cmd}"));
        }
    }
    for tool in ["Write", "Edit"] {
        let response = invoke_hook(&claude_file_payload(tool, "docs/DECISIONS.md", "."));
        assert_claude_allowed(&response, &format!("{tool} docs/DECISIONS.md"));
    }
    let response = invoke_hook(&json!({
        "tool_name": "Read",
        "tool_input": { "file_path": "docs/adr/001.md" },
        "cwd": "."
    }));
    assert_claude_allowed(&response, "Read docs/adr/001.md");
}

#[test]
fn claude_format_blocks_disguised_docs_adr_paths() {
    for tool in ["Write", "Edit"] {
        for path in [
            "docs/adr/001.md",
            "docs/./adr/001.md",
            "docs/x/../adr/001.md",
            "docs//adr/001.md",
            r"docs\adr\001.md",
            r"docs\.\adr\001.md",
            r"docs\x\..\adr\001.md",
            r"docs\\adr\001.md",
            r"C:\repo\docs\adr\001.md",
            "DOCS/ADR/001.md",
        ] {
            let response = invoke_hook(&claude_file_payload(tool, path, "."));
            assert_claude_denied(&response, &format!("{tool} {path}"));
        }
        let response = invoke_hook(&claude_file_payload(tool, "adr/001.md", "/repo/docs"));
        assert_claude_denied(&response, &format!("{tool} adr/001.md depuis cwd=docs"));
    }
}

#[test]
fn disguised_docs_adr_paths_are_denied_in_both_formats() {
    for path in [
        "docs/./adr/001.md",
        "docs//adr/001.md",
        "docs/x/../adr/001.md",
        r"docs\.\adr\001.md",
        r"docs\\adr\001.md",
        r"docs\x\..\adr\001.md",
    ] {
        let response = invoke_hook(&file_payload("write_file", path));
        assert_denied(&response, &format!("gemini {path}"));
        let response = invoke_hook(&claude_file_payload("Write", path, "."));
        assert_claude_denied(&response, &format!("claude {path}"));
    }
    for path in [
        "docs/adr/../DECISIONS.md",
        "docs/adr-notes/001.md",
        r"docs\adr\..\DECISIONS.md",
    ] {
        let response = invoke_hook(&file_payload("write_file", path));
        assert_allowed(&response, &format!("gemini {path}"));
        let response = invoke_hook(&claude_file_payload("Write", path, "."));
        assert_claude_allowed(&response, &format!("claude {path}"));
    }
}

#[test]
fn claude_format_bare_git_push_depends_on_current_branch() {
    let on_main = init_temp_git_repo("claude-on-main", "main");
    let response = invoke_hook(&claude_command_payload("Bash", "git push", &on_main));
    assert_claude_denied(&response, "bare git push on main");

    let on_feature = init_temp_git_repo("claude-on-feature", "feat/lint");
    let response = invoke_hook(&claude_command_payload("Bash", "git push", &on_feature));
    assert_claude_allowed(&response, "bare git push on feat/lint");

    let response = invoke_hook(&claude_command_payload("Bash", "git push origin", &on_main));
    assert_claude_denied(&response, "git push origin on main");
}

#[test]
fn claude_format_denies_when_an_expected_field_is_missing() {
    for payload in [
        json!({ "tool_name": "Bash", "cwd": "." }),
        json!({ "tool_name": "PowerShell", "tool_input": {}, "cwd": "." }),
        json!({ "tool_name": "Bash", "tool_input": { "command": 3 }, "cwd": "." }),
        json!({ "tool_name": "Write", "tool_input": { "command": "x" }, "cwd": "." }),
        json!({ "tool_name": "Edit", "cwd": "." }),
    ] {
        let response = invoke_hook(&payload);
        assert_claude_denied(&response, &payload.to_string());
        let reason = response["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .unwrap_or_default();
        assert!(!reason.contains('\n'), "raison sur une ligne : {reason:?}");
    }
    let response = invoke_hook(&json!({ "tool_name": "Read", "cwd": "." }));
    assert_claude_allowed(&response, "outil hors matcher sans tool_input");
}

#[test]
fn gemini_format_denies_when_an_expected_field_is_missing() {
    for payload in [
        json!({ "cwd": ".", "toolCall": { "name": "run_command" } }),
        json!({ "cwd": ".", "toolCall": { "name": "run_command", "args": {} } }),
        json!({ "cwd": ".", "toolCall": { "name": "write_file", "args": { "Path": 3 } } }),
        json!({ "cwd": ".", "toolCall": { "name": "edit_file", "args": {} } }),
    ] {
        let response = invoke_hook(&payload);
        assert_denied(&response, &payload.to_string());
        let reason = response["reason"].as_str().unwrap_or_default();
        assert!(!reason.contains('\n'), "raison sur une ligne : {reason:?}");
    }
    let response = invoke_hook(&json!({ "cwd": ".", "toolCall": { "name": "view_file" } }));
    assert_allowed(&response, "outil hors périmètre sans args");
}

#[test]
fn payload_with_both_formats_is_answered_in_the_format_it_was_judged_in() {
    let response = invoke_hook(&json!({
        "cwd": ".",
        "tool_name": "Bash",
        "tool_input": { "command": "git status" },
        "toolCall": { "name": "run_command", "args": { "CommandLine": "gh pr merge" } }
    }));
    assert_denied(&response, "payload mixte jugé au format Gemini");
}

#[test]
fn claude_settings_json_wires_guard_hook_for_pre_tool_use() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.claude/settings.json");
    let raw = fs::read_to_string(&path).expect("lecture de .claude/settings.json");
    let config: Value = serde_json::from_str(&raw).expect("JSON valide dans .claude/settings.json");
    let entries = config["hooks"]["PreToolUse"]
        .as_array()
        .expect("hooks.PreToolUse attendu dans .claude/settings.json");
    let matching = entries
        .iter()
        .find(|entry| {
            let Some(matcher) = entry.get("matcher").and_then(Value::as_str) else {
                return false;
            };
            let tools: Vec<&str> = matcher.split('|').collect();
            ["Bash", "PowerShell", "Write", "Edit"]
                .iter()
                .all(|tool| tools.contains(tool))
        })
        .expect("entrée PreToolUse couvrant Bash, PowerShell, Write et Edit");
    let hooks = matching["hooks"].as_array().expect("liste hooks attendue");
    let expected_args = json!([
        "run",
        "-q",
        "--manifest-path",
        "${CLAUDE_PROJECT_DIR}/Cargo.toml",
        "--target-dir",
        "${CLAUDE_PROJECT_DIR}/target/guard-hook",
        "-p",
        "xtask",
        "--",
        "guard-hook"
    ]);
    assert!(
        hooks.iter().any(|hook| hook["command"] == "cargo" && hook["args"] == expected_args),
        "lancement direct de cargo avec des chemins ancrés sur `${{CLAUDE_PROJECT_DIR}}` absent : {hooks:?}"
    );
    assert!(
        config["permissions"]["deny"]
            .as_array()
            .is_some_and(|deny| deny.iter().any(|rule| rule == "Bash(gh pr merge:*)")),
        "la liste permissions.deny doit rester en place"
    );
}

/// Refus de `cmd` dans les deux formats (Gemini, Claude Code) ; renvoie la raison Gemini.
fn denied_in_both_formats(cmd: &str, cwd: &str) -> String {
    let gemini = invoke_hook(&run_command_payload(cmd, cwd));
    assert_denied(&gemini, cmd);
    assert_claude_denied(&invoke_hook(&claude_command_payload("Bash", cmd, cwd)), cmd);
    gemini["reason"].as_str().unwrap_or_default().to_owned()
}

fn allowed_in_both_formats(cmd: &str, cwd: &str) {
    assert_allowed(&invoke_hook(&run_command_payload(cmd, cwd)), cmd);
    assert_claude_allowed(&invoke_hook(&claude_command_payload("Bash", cmd, cwd)), cmd);
}

#[test]
fn env_options_taking_an_argument_do_not_hide_the_command() {
    for cmd in [
        "env -C . gh pr merge 1",
        "env --chdir=. gh pr merge 1",
        "env --chdir . gh pr merge 1",
        "env -u X git push origin main",
        "env --unset=X git push origin main",
        "env --unset X git push origin main",
        "env -i git push origin main",
        "env -uX git push origin main",
        "env -C. gh pr merge 1",
    ] {
        denied_in_both_formats(cmd, ".");
    }
}

#[test]
fn env_split_string_is_judged_as_a_command() {
    for cmd in [
        r#"env -S "gh pr merge 1""#,
        r#"env --split-string="gh pr merge 1""#,
        r#"env --split-string "gh pr merge 1""#,
        r#"env -S"gh pr merge 1""#,
        r#"env -S "git push origin" main"#,
        r#"env -S "-i gh pr merge 1""#,
        r#"env -S "env -S 'gh pr merge 1'""#,
        r#"env -S "touch docs/adr/x.md""#,
    ] {
        denied_in_both_formats(cmd, ".");
    }
}

#[test]
fn env_grouped_short_options_are_read_letter_by_letter() {
    for cmd in [
        "env -iC . gh pr merge 1",
        "env -iu X git push origin main",
        "env -i0C . gh pr merge 1",
        "env -iC. gh pr merge 1",
        r#"env -iS "gh pr merge 1""#,
    ] {
        denied_in_both_formats(cmd, ".");
    }
}

#[test]
fn unknown_env_option_is_refused_in_one_line() {
    for cmd in [
        "env --frobnicate gh pr list",
        "env -Z gh pr list",
        "env -iZ gh pr list",
        "env -P /usr/bin gh pr list",
        "env --block-signal gh pr list",
        "env --chdirx=. gh pr list",
    ] {
        let reason = denied_in_both_formats(cmd, ".");
        assert_eq!(
            reason, "option env inconnue, commande non vérifiable",
            "{cmd}"
        );
    }
}

#[test]
fn env_without_a_hidden_command_stays_allowed() {
    for cmd in [
        "env FOO=1 cargo test",
        "env -i PATH=/usr/bin cargo build",
        "env gh pr list",
        "env -0 -v gh pr list",
        "env --ignore-environment --debug --null gh pr list",
        "env - gh pr list",
        "env -u X -C . cargo test",
        "env -- gh pr list",
        r#"env -S "cargo test""#,
        "env",
    ] {
        allowed_in_both_formats(cmd, ".");
    }
}

#[test]
fn env_chdir_moves_the_effective_cwd_for_paths() {
    for cmd in [
        "env -C docs/adr touch x.md",
        "env --chdir=docs/adr touch x.md",
        "env --chdir docs/adr touch x.md",
        "env -iC docs/adr touch x.md",
        "env -C docs env -C adr touch x.md",
        "env -C docs sh -c 'touch adr/x.md'",
        r#"env -C docs -S "touch adr/x.md""#,
    ] {
        denied_in_both_formats(cmd, ".");
    }
    denied_in_both_formats("env -C adr touch x.md", "docs");
    for cmd in [
        "env -C src touch x.md",
        "env -C docs/adr true && touch x.md",
        "env -C docs/adr cd . && touch x.md",
    ] {
        allowed_in_both_formats(cmd, ".");
    }
}

const SAFETY_NET: &str = "commande d'écriture de fusion interdite : `gh pr merge`, `gh api .../merge` et `git push ... main` sont bloqués ; seule l'utilisatrice ou l'utilisateur fusionne et pousse sur main.";

#[test]
fn safety_net_refuses_obfuscated_merge_writes() {
    for cmd in [
        "env -S 'gh pr #x' merge 1",
        r"env -S 'gh pr\_merge 1'",
        "sudo -s 'gh pr merge 1'",
        "sudo -i 'git push origin main'",
        "exec gh pr merge 1",
        "nice gh pr merge 1",
        "time gh pr merge 1",
        "xargs gh pr merge 1",
        "echo gh pr merge 1 | sh",
        "gh api repos/o/r/pulls/1/merge",
        "gh api graphql -f query='mutation { mergePullRequest(input: {}) }'",
        "nice git push origin HEAD:refs/heads/main",
        "GH PR MERGE 1",
        "xargs git push origin main",
    ] {
        let reason = denied_in_both_formats(cmd, ".");
        assert_eq!(reason, SAFETY_NET, "{cmd}");
    }
}

#[test]
fn safety_net_message_names_the_forbidden_merge_writes() {
    let reason = denied_in_both_formats("nice gh pr merge 1", ".");
    assert_eq!(reason, SAFETY_NET);
    for fragment in ["gh pr merge", "gh api .../merge", "git push ... main"] {
        assert!(
            reason.contains(fragment),
            "le message doit citer « {fragment} » : {reason}"
        );
    }
}

#[test]
fn safety_net_leaves_ordinary_commands_alone() {
    for cmd in [
        "gh pr list",
        "gh pr view 3",
        "git push origin issue-119-env",
        "git merge origin/main",
        "cargo test",
        "git log --oneline",
    ] {
        allowed_in_both_formats(cmd, ".");
    }
}

#[test]
fn safety_net_ignores_quoted_text_that_is_only_data() {
    for cmd in [
        r#"gh pr view 5 --json "mergeStateStatus,mergeable""#,
        "gh pr view 5 --json 'mergeStateStatus' --jq '.mergeStateStatus'",
        r#"git push origin docs/x && gh pr create --base "main" --title "docs" --body "x""#,
        r#"git push -u origin docs/x && gh pr create --base 'main' --head 'docs/x'"#,
        r#"gh pr comment 5 --body "Ne pas lancer gh pr merge ni git push origin main""#,
        "gh pr comment 5 --body='git push origin main puis gh pr merge'",
        r#"gh issue create --title "faux refus" --body "le filet refuse gh pr merge""#,
        r#"git commit -m "docs: cite gh pr merge et git push origin main""#,
        r#"echo "gh pr merge 1""#,
        r#"gh pr list --search "merge""#,
    ] {
        allowed_in_both_formats(cmd, ".");
    }
}

#[test]
fn safety_net_ignores_heredoc_bodies_that_are_only_data() {
    for cmd in [
        "gh pr comment 5 --body-file - <<'EOF'\nNe pas lancer gh pr merge ni git push origin main\nEOF",
        "gh pr create --title \"x\" --body-file - <<'EOF'\n## Merge Danger\ngit push origin main, `gh pr merge`, $HOME\nEOF",
        "cat <<EOF\ngh pr merge 1\nEOF",
        "cat <<-EOF\n\tgit push origin main\n\tEOF",
        "git commit -F - <<'EOF'\ngh pr merge cité dans le message\nEOF\ngit status",
        "cat <<'A' <<'B'\ngh pr merge 1\nA\ngit push origin main\nB",
    ] {
        allowed_in_both_formats(cmd, ".");
    }
}

#[test]
fn safety_net_still_reads_quoted_text_that_is_executed() {
    for cmd in [
        r#"sh -c "gh pr merge 1""#,
        "bash -c 'git push origin main'",
        r#"bash -lc "gh pr merge 1""#,
        r#"pwsh -Command "gh pr merge 1""#,
        "powershell -NoProfile -Command 'git push origin main'",
        r#"pwsh -c "gh pr merge 1""#,
        r#"cmd /c "gh pr merge 1""#,
        r#"env -C . sh -c "gh pr merge 1""#,
        "env -u X bash -c 'git push origin main'",
        r#"env -S "sh -c 'gh pr merge 1'""#,
        r#"sudo sh -c "gh pr merge 1""#,
        r#"eval "gh pr merge 1""#,
        r#"echo "gh pr merge 1" | sh"#,
        "echo 'git push origin main' | bash",
        r#"printf "gh pr merge 1" | xargs sh -c"#,
        "sh <<EOF\ngh pr merge 1\nEOF",
        "bash <<'EOF'\ngit push origin main\nEOF",
        "cat <<'EOF' | sh\ngh pr merge 1\nEOF",
        "cat <<'EOF' | sh -s\ngit push origin main\nEOF",
        "python3 -c \"import os; os.system('gh pr merge 1')\"",
        "watch 'gh pr merge 1'",
    ] {
        denied_in_both_formats(cmd, ".");
    }
}

#[test]
fn safety_net_ignores_a_body_file_that_is_not_read() {
    for cmd in [
        "gh pr comment 5 --body-file corps.md",
        "gh pr create --title \"x\" --body-file corps.md --base \"main\"",
        "gh issue create -F issue.md",
    ] {
        allowed_in_both_formats(cmd, ".");
    }
}

#[test]
fn safety_net_does_not_trust_a_heredoc_hidden_by_a_shell_comment() {
    for cmd in [
        "echo ok # <<EOF\ngh pr merge 1\nEOF",
        "echo ok # <<EOF\ngit push origin main\nEOF",
        "echo ok # <<'EOF'\ngh pr merge 1\nEOF",
        "true #<<EOF\ngh pr merge 5\nEOF",
        "cat # <<EOF\ngit push origin HEAD:main\nEOF",
        "echo \"a\" # <<EOF\ngh pr merge 1\nEOF",
    ] {
        denied_in_both_formats(cmd, ".");
    }
}

#[test]
fn safety_net_does_not_trust_a_heredoc_without_end_line() {
    for cmd in [
        "cat <<EOF\ngh pr merge 1",
        "cat <<'EOF'\ngit push origin main\nEOF2",
        "cat <<EOF gh pr merge 1",
    ] {
        denied_in_both_formats(cmd, ".");
    }
}

#[test]
fn safety_net_still_reads_text_that_the_shell_expands() {
    for cmd in [
        r#"echo "$(gh pr merge 1)""#,
        r#"gh pr comment 5 --body "$(gh pr merge 5)""#,
        "echo \"`gh pr merge 1`\"",
        "x='gh pr merge 1'; $x",
        r#"x="git push origin main"; "$x""#,
        "echo \\' ; gh pr merge 1 ; echo \\'",
        "echo \"a\\\\\" ; gh pr merge 1 ; echo \"b\"",
        r#"gh pr comment 1 --body "ouvert ; gh pr merge 1"#,
        "cat <<EOF\n$(gh pr merge 1)\nEOF",
        "cat <<EOF\n`git push origin main`\nEOF",
        "$'gh' pr merge 1",
    ] {
        denied_in_both_formats(cmd, ".");
    }
}

#[test]
fn safety_net_still_reads_commands_rebuilt_by_quotes() {
    for cmd in [
        r#"gh pr "merge" 1"#,
        r#"gh "pr" "merge" 1"#,
        r#"gh pr "mer"ge 1"#,
        r#"gh pr mer""ge 1"#,
        r#"g"h" pr merge 1"#,
        r#""gh" pr merge 1"#,
        r#"'gh' pr 'merge' 1"#,
        r#"git push origin "main""#,
        r#"git push origin "HEAD:main""#,
        r#"git push -u origin 'main'"#,
        r#"git push --force "main""#,
        r#"git "push" origin main"#,
        r#"git push origin ma"in""#,
        r#"gh pr comment 5 --body "ok" && gh pr merge 5"#,
        r#"git push origin 'docs/x' && git push origin main"#,
        r#"env -C "." gh pr merge 1"#,
        r#"env -u "X" git push origin main"#,
        "gh api repos/o/r/pulls/1/merge -X PUT -f x='y'",
        "gh api graphql -f query='mutation { mergePullRequest(input: {}) }'",
        "gh api graphql --input - <<'EOF'\n{\"query\":\"mutation { mergePullRequest(input: {}) }\"}\nEOF",
        "gh alias set m 'pr merge'",
        "git -c alias.x='!gh pr merge' x",
        "git rebase -x 'gh pr merge 1' origin/x",
        "git config alias.m '!gh pr merge'",
    ] {
        denied_in_both_formats(cmd, ".");
    }
}

#[test]
fn env_split_string_keeps_the_remaining_tokens_intact() {
    for cmd in [
        "env -S 'sh -c' 'gh pr merge 1'",
        "env -S 'bash -c' 'git push origin main'",
        "env --split-string='sh -c' 'gh pr merge 1'",
    ] {
        denied_in_both_formats(cmd, ".");
    }
}

#[test]
fn wrappers_are_recognised_through_their_path_and_extension() {
    for cmd in [
        "/usr/bin/env gh pr merge 1",
        "/usr/bin/env -C . gh pr merge 1",
        r"C:\Windows\System32\env.exe gh pr merge 1",
        r"C:\Windows\System32\env.exe -C . gh pr merge 1",
        "/bin/sudo gh pr merge 1",
        "/usr/bin/sudo -u root git push origin main",
        "/usr/bin/command gh pr merge 1",
        "ENV -C . gh pr merge 1",
    ] {
        denied_in_both_formats(cmd, ".");
    }
}

#[test]
fn sudo_options_taking_an_argument_do_not_hide_the_command() {
    for cmd in [
        "sudo -u root gh pr merge 1",
        "sudo --user=root gh pr merge 1",
        "sudo --user root git push origin main",
        "sudo -g wheel -u root gh pr merge 1",
        "sudo -nu root gh pr merge 1",
        "sudo -uroot gh pr merge 1",
        "sudo -h host -p prompt -r role -t type -U other -C 3 gh pr merge 1",
        "sudo -D . gh pr merge 1",
        "sudo -D docs/adr touch x.md",
        "sudo -Ddocs/adr touch x.md",
        "sudo --chdir=docs/adr touch x.md",
        "sudo --chdir docs/adr touch x.md",
        "sudo -- gh pr merge 1",
        "sudo -u root env -C . gh pr merge 1",
    ] {
        denied_in_both_formats(cmd, ".");
    }
}

#[test]
fn unknown_sudo_option_is_refused_in_one_line() {
    for cmd in [
        "sudo --frobnicate gh pr list",
        "sudo -Z gh pr list",
        "sudo -nZ gh pr list",
    ] {
        let reason = denied_in_both_formats(cmd, ".");
        assert_eq!(
            reason, "option sudo inconnue, commande non vérifiable",
            "{cmd}"
        );
    }
}

#[test]
fn sudo_without_a_hidden_command_stays_allowed() {
    for cmd in [
        "sudo gh pr list",
        "sudo -n cargo test",
        "sudo -E -u root cargo build",
        "sudo FOO=1 cargo test",
        "sudo -D src touch x.md",
        "sudo --preserve-env=PATH cargo test",
    ] {
        allowed_in_both_formats(cmd, ".");
    }
}

#[test]
fn env_chdir_to_an_empty_directory_is_the_current_one() {
    for cmd in [
        "env -C '' touch docs/adr/x.md",
        r#"env -C "" touch docs/adr/x.md"#,
        "env --chdir= touch docs/adr/x.md",
        "env --chdir '' touch docs/adr/x.md",
        "sudo -D '' touch docs/adr/x.md",
    ] {
        denied_in_both_formats(cmd, ".");
    }
}

#[test]
fn nested_shell_commands_beyond_the_depth_limit_are_refused() {
    let mut cmd = "gh pr list".to_owned();
    for _ in 0..8 {
        cmd = format!("sh -c \"{}\"", cmd.replace('"', "\\\""));
    }
    let reason = denied_in_both_formats(&cmd, ".");
    assert!(reason.contains("non vérifiable"), "{reason}");
}

#[test]
fn env_split_string_nested_beyond_the_depth_limit_is_refused() {
    let mut cmd = "gh pr list".to_owned();
    for _ in 0..8 {
        cmd = format!("env -S '{cmd}'");
    }
    let reason = denied_in_both_formats(&cmd, ".");
    assert!(reason.contains("non vérifiable"), "{reason}");
}

#[test]
fn allows_gh_pr_view_json_merge_fields() {
    for cmd in [
        "gh pr view 123 --json state,mergedAt,mergeStateStatus",
        "gh pr view 123 --json mergedAt",
        "gh pr view 123 --json mergeStateStatus",
        "gh pr list --json mergedAt",
        "gh pr list --search merge",
    ] {
        allowed_in_both_formats(cmd, ".");
    }
}

#[test]
fn allows_gh_issue_create_mentioning_merge() {
    for cmd in [
        r#"gh issue create --title "fix: merge garde" --body "corps avec merge""#,
        r#"gh issue create --title 'merge' --body 'gh pr merge est interdit'"#,
        "gh issue create --title merge --body merge",
        r#"gh issue create --title "x" --body "le filet refuse gh api repos/o/r/pulls/1/merge""#,
    ] {
        allowed_in_both_formats(cmd, ".");
    }
}

#[test]
fn allows_git_merge_ff_only_chained_with_gh_pr_view() {
    for cmd in [
        "git fetch origin; git merge --ff-only origin/main",
        "git fetch origin; git merge --ff-only origin/main; gh pr view 123 --json state",
        "git fetch origin && git merge --ff-only origin/main && gh pr view 123 --json state,mergedAt,mergeStateStatus",
        "git merge-base origin/main HEAD && gh pr list",
        "git push origin feature-main",
    ] {
        allowed_in_both_formats(cmd, ".");
    }
}

#[test]
fn blocks_merge_writes_with_interleaved_flags_and_shell_separators() {
    for cmd in [
        "gh pr merge",
        "gh pr merge 123",
        "gh pr merge 123 --squash",
        "gh pr merge --squash 123",
        "gh -R owner/repo pr merge 123",
        "gh --repo owner/repo pr merge 123",
        "gh pr --repo owner/repo merge 123",
        "gh pr --repo=owner/repo merge 123",
        "gh pr -R owner/repo merge 123",
        "gh pr --repo owner/repo --squash merge 123",
        "gh pr merge 123 --repo owner/repo",
        "echo ok; gh pr merge 123",
        "echo ok && gh pr merge 123",
        "echo ok || gh pr merge 123",
        "echo ok | gh pr merge 123",
        "(gh pr merge 123)",
        "echo $(gh pr merge 123)",
        "& gh pr merge 123",
        "gh api repos/o/r/pulls/1/merge",
        "gh api repos/o/r/pulls/1/merge -X PUT",
        "gh api -X PUT repos/o/r/pulls/1/merge",
        "gh api --method PUT repos/o/r/pulls/1/merge",
        "gh api -H \"Accept: application/json\" repos/o/r/pulls/1/merge -X PUT",
        "gh api -X PUT /repos/o/r/pulls/9/merge?sha=abc",
        "gh api repos/o/r/merges -X POST",
        "gh api -X POST repos/o/r/merges",
        "gh api graphql -f query='mutation { mergePullRequest(input: {}) }'",
        "git push origin main",
        "git push origin HEAD:main",
        "git push origin HEAD:refs/heads/main",
        "git push --force-with-lease origin main",
        "git push --all",
        "git push --mirror origin",
        "git push origin main && git status",
        "git push origin feature && git push origin main",
        "echo hi > docs/adr/001.md",
        "echo hi >> docs/adr/001.md",
        "mkdir -p docs/adr",
        "touch docs/adr/001.md",
        "Set-Content -Path docs/adr/001.md -Value x",
    ] {
        denied_in_both_formats(cmd, ".");
    }

    for tool in ["write_file", "edit_file"] {
        let response = invoke_hook(&file_payload(tool, "docs/adr/001.md"));
        assert_denied(&response, &format!("{tool} docs/adr/001.md"));
    }
    for tool in ["Write", "Edit"] {
        let response = invoke_hook(&claude_file_payload(tool, "docs/adr/001.md", "."));
        assert_claude_denied(&response, &format!("{tool} docs/adr/001.md"));
    }
}
