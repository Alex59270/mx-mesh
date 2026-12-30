//! Économie de minutes de CI (#186) : `scripts/ci-scope.sh` décide quelles tâches une pull
//! request déclenche, et `ci.yml` / `code-review.yml` appliquent cette décision.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(relative: &str) -> String {
    fs::read_to_string(repository().join(relative)).expect(relative)
}

fn scope_output(stdin: &str) -> String {
    let mut child = Command::new("bash")
        .arg("scripts/ci-scope.sh")
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .current_dir(repository())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("lancement de bash");
    child
        .stdin
        .take()
        .expect("entrée")
        .write_all(stdin.as_bytes())
        .expect("écriture");
    let output = child.wait_with_output().expect("sortie");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("UTF-8")
}

fn flag(text: &str, name: &str) -> bool {
    let wanted = format!("{name}=");
    let line = text
        .lines()
        .find(|line| line.starts_with(&wanted))
        .unwrap_or_else(|| panic!("{name} absent de {text:?}"));
    match &line[wanted.len()..] {
        "true" => true,
        "false" => false,
        other => panic!("{name} : {other}"),
    }
}

fn scope(paths: &[&str]) -> (bool, bool) {
    let text = scope_output(&paths.join("\n"));
    (flag(&text, "rust"), flag(&text, "docs_only"))
}

fn zenoh_scope(paths: &[&str]) -> bool {
    flag(&scope_output(&paths.join("\n")), "zenoh")
}

#[test]
fn zenoh_job_scope_covers_the_crate_its_dependencies_the_lockfile_and_the_ci() {
    for path in [
        "crates/mx-transport-zenoh/src/lib.rs",
        "crates/mx-transport-zenoh/Cargo.toml",
        "crates/mx-ports/src/lib.rs",
        "crates/mx-core/src/value.rs",
        "crates/mx-transport-udp/src/bucket.rs",
        "crates/mx-transport-udp/Cargo.toml",
        "Cargo.lock",
        "Cargo.toml",
        "clippy.toml",
        ".github/workflows/ci.yml",
        "scripts/ci.sh",
        "scripts/ci-scope.sh",
        "scripts/ci-zenoh.sh",
    ] {
        assert!(zenoh_scope(&[path]), "{path}");
        assert!(zenoh_scope(&[path, "docs/PLAN.md"]), "{path} en premier");
        assert!(zenoh_scope(&["docs/PLAN.md", path]), "{path} en dernier");
    }
}

#[test]
fn zenoh_job_scope_ignores_every_other_path() {
    for path in [
        "crates/mx-engine/src/lib.rs",
        "crates/mx-crypto/Cargo.toml",
        "crates/mx-transport-sim/src/lib.rs",
        "xtask/src/rules.rs",
        "fuzz/Cargo.lock",
        "tools/mx-console/Cargo.lock",
        "docs/PLAN.md",
        "scripts/attendre-ci.sh",
        ".github/workflows/code-review.yml",
    ] {
        assert!(!zenoh_scope(&[path]), "{path}");
    }
}

fn windows_scope(paths: &[&str]) -> bool {
    flag(&scope_output(&paths.join("\n")), "windows")
}

#[test]
fn windows_scope_covers_storage_files_network_and_what_builds_or_checks_them() {
    for path in [
        "crates/mx-store-redb/src/files.rs",
        "crates/mx-transport-udp/src/lib.rs",
        "crates/mx-crypto-link/src/link.rs",
        "crates/mx-crypto-link/tests/engine.rs",
        "crates/mx-transport-zenoh/Cargo.toml",
        "crates/mx-adapter-cot/tests/tls.rs",
        "crates/mx-adapter-hydris/src/lib.rs",
        "crates/matrix/src/config.rs",
        "crates/mx-node/src/main.rs",
        "crates/mx-sim/src/main.rs",
        "crates/mx-sim/tests/cli.rs",
        "tools/mx-console/src/lib.rs",
        "tools/mx-console/web/page.js",
        "xtask/src/guard_hook.rs",
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        ".config/nextest.toml",
        ".gitattributes",
        ".github/workflows/ci.yml",
        "scripts/ci.sh",
        "scripts/ci-scope.sh",
        "scripts/attendre-ci.sh",
    ] {
        assert!(windows_scope(&[path]), "{path}");
        assert!(windows_scope(&[path, "docs/PLAN.md"]), "{path} en premier");
        assert!(windows_scope(&["docs/PLAN.md", path]), "{path} en dernier");
    }
}

#[test]
fn windows_scope_ignores_in_memory_crates_documents_and_the_rest() {
    for path in [
        "crates/mx-core/src/value.rs",
        "crates/mx-engine/Cargo.toml",
        "crates/mx-store-mem/src/lib.rs",
        "crates/mx-transport-sim/src/lib.rs",
        "crates/mx-sim/src/lib.rs",
        "crates/matrix/README.md",
        "tools/mx-console/README.md",
        "tools/mesure-mcu/Cargo.lock",
        "fuzz/Cargo.lock",
        "docs/PLAN.md",
        ".github/workflows/code-review.yml",
    ] {
        assert!(!windows_scope(&[path]), "{path}");
    }
}

/// Sans `--no-renames`, git ne nomme que l'arrivée d'un fichier déplacé.
#[test]
fn a_file_moved_out_of_a_concerned_crate_still_asks_for_windows() {
    let text = read(".github/workflows/ci.yml");
    let scope = job(&text, "scope");
    let command = scope
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("git ") && line.contains("--name-only"))
        .expect("commande du job scope");
    let root = std::env::temp_dir().join(format!("mx-scope-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for dir in ["crates/matrix/src", "crates/mx-core/src"] {
        fs::create_dir_all(root.join(dir)).expect("dossier");
    }
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .args([
                "-c",
                "user.name=essai",
                "-c",
                "user.email=essai@exemple.test",
            ])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&root)
            .status()
            .expect("lancement de git");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    fs::write(root.join("crates/matrix/src/files.rs"), "// essai\n").expect("fichier");
    git(&["add", "crates"]);
    git(&["commit", "-qm", "base"]);
    git(&["tag", "base"]);
    git(&[
        "mv",
        "crates/matrix/src/files.rs",
        "crates/mx-core/src/files.rs",
    ]);
    git(&["commit", "-qm", "déplacement"]);

    let output = Command::new("bash")
        .args(["-c", command])
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("BASE", "base")
        .current_dir(&root)
        .output()
        .expect("lancement de bash");
    fs::remove_dir_all(&root).expect("retrait");
    assert!(output.status.success());
    let changed = String::from_utf8(output.stdout).expect("UTF-8");
    assert!(flag(&scope_output(&changed), "windows"), "{changed}");
}

/// Un crate ajouté doit être rangé d'un côté ou de l'autre.
#[test]
fn every_crate_is_classified_for_windows() {
    let concerned = [
        "matrix",
        "mx-adapter-cot",
        "mx-adapter-hydris",
        "mx-crypto-link",
        "mx-node",
        "mx-store-redb",
        "mx-transport-udp",
        "mx-transport-zenoh",
    ];
    let elsewhere = [
        "mx-core",
        "mx-crdt",
        "mx-crypto",
        "mx-custody",
        "mx-dag",
        "mx-engine",
        "mx-fec",
        "mx-metrics",
        "mx-ports",
        "mx-registry",
        "mx-sched",
        "mx-sim",
        "mx-store-mem",
        "mx-sync",
        "mx-transport-sim",
    ];
    let mut read = 0;
    for entry in fs::read_dir(repository().join("crates")).expect("crates") {
        let name = entry.expect("entrée").file_name();
        let name = name.to_str().expect("UTF-8");
        assert!(
            concerned.contains(&name) || elsewhere.contains(&name),
            "{name} : Windows avant la fusion ou non ?"
        );
        assert_eq!(
            windows_scope(&[&format!("crates/{name}/src/lib.rs")]),
            concerned.contains(&name),
            "{name}"
        );
        read += 1;
    }
    assert_eq!(read, concerned.len() + elsewhere.len());
}

#[test]
fn documentation_only_pull_request_skips_rust_and_full_check() {
    for paths in [
        &["docs/PLAN.md"][..],
        &["README.md", "GLOSSARY.md", "docs/DECISIONS.md"],
        &["crates/mx-core/README.md"],
        &[".claude/agents/dev-tdd.md", ".claude/skills/tdd/SKILL.md"],
        &["docs/course/01-intro.md", "UNDERSTANDING.md"],
    ] {
        assert_eq!(scope(paths), (false, true), "{paths:?}");
    }
}

#[test]
fn rust_files_and_build_configuration_touch_rust() {
    for path in [
        "crates/mx-core/src/lib.rs",
        "xtask/tests/status.rs",
        "fuzz/fuzz_targets/decode_value.rs",
        "Cargo.toml",
        "Cargo.lock",
        "crates/mx-core/Cargo.toml",
        "fuzz/Cargo.lock",
        "rust-toolchain.toml",
        "clippy.toml",
        "rustfmt.toml",
        ".cargo/mutants.toml",
    ] {
        assert_eq!(scope(&[path]), (true, false), "{path}");
        assert_eq!(scope(&["docs/PLAN.md", path]), (true, false), "{path}");
    }
}

#[test]
fn other_files_run_the_full_check_without_mutants_or_fuzz() {
    for path in [
        ".github/workflows/ci.yml",
        "scripts/ci.sh",
        ".agents/hooks.json",
        ".claude/scripts/hook.sh",
        ".gitattributes",
        "fuzz/seeds/decode_envelope/batch_1",
        "LICENSE",
    ] {
        assert_eq!(scope(&[path]), (false, false), "{path}");
        assert_eq!(scope(&["docs/PLAN.md", path]), (false, false), "{path}");
    }
}

#[test]
fn documents_read_by_tests_are_code() {
    for path in ["docs/FORMAT.md", ".claude/settings.json"] {
        assert_eq!(scope(&[path]), (false, false), "{path}");
    }
}

#[test]
fn a_change_to_the_console_page_alone_runs_its_check() {
    for path in [
        "tools/mx-console/web/page.js",
        "tools/mx-console/web/style.css",
    ] {
        assert_eq!(scope(&[path]), (true, false), "{path}");
    }
    assert_eq!(scope(&["tools/mx-console/README.md"]), (false, true));
    let body = job(&read(".github/workflows/ci.yml"), "mx-console-check");
    for line in [
        "needs: scope",
        "if: github.event_name == 'pull_request' && needs.scope.outputs.rust == 'true'",
        "- run: cargo clippy --manifest-path tools/mx-console/Cargo.toml --all-targets --locked -- -D warnings",
        "- run: cargo test --manifest-path tools/mx-console/Cargo.toml --locked",
    ] {
        assert!(has_line(&body, line), "{line}");
    }
}

#[test]
fn no_changed_file_is_the_safe_default() {
    for input in ["", "\n"] {
        let text = scope_output(input);
        assert!(text.lines().any(|line| line == "rust=true"), "{text:?}");
        assert!(
            text.lines().any(|line| line == "docs_only=false"),
            "{text:?}"
        );
        assert!(text.lines().any(|line| line == "zenoh=true"), "{text:?}");
        assert!(text.lines().any(|line| line == "windows=true"), "{text:?}");
    }
}

fn rust_sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("répertoire").flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != "target" && name != ".git" {
                rust_sources(&path, found);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

fn included_files(source: &Path) -> Vec<PathBuf> {
    let text = fs::read_to_string(source).expect("source");
    let mut files = Vec::new();
    for marker in ["include_str!(\"", "include_bytes!(\""] {
        for part in text.split(marker).skip(1) {
            let Some((relative, _)) = part.split_once('"') else {
                continue;
            };
            let mut resolved = source.parent().expect("parent").to_path_buf();
            for component in Path::new(relative).components() {
                match component {
                    std::path::Component::ParentDir => {
                        resolved.pop();
                    }
                    std::path::Component::Normal(name) => resolved.push(name),
                    _ => {}
                }
            }
            if resolved.is_file() {
                files.push(resolved);
            }
        }
    }
    files
}

#[test]
fn every_file_included_by_rust_code_counts_as_code() {
    let root = repository().canonicalize().expect("racine");
    let mut sources = Vec::new();
    rust_sources(&root, &mut sources);
    let mut checked = 0;
    for source in sources {
        for file in included_files(&source) {
            let relative = file
                .canonicalize()
                .expect("fichier")
                .strip_prefix(&root)
                .expect("dans le dépôt")
                .to_string_lossy()
                .replace('\\', "/");
            let (_, docs_only) = scope(&[&relative]);
            assert!(!docs_only, "{relative} est lu par {}", source.display());
            checked += 1;
        }
    }
    assert!(checked >= 2, "au moins docs/FORMAT.md, lu deux fois");
}

fn has_line(text: &str, wanted: &str) -> bool {
    text.lines().any(|line| line.trim() == wanted)
}

fn job(text: &str, name: &str) -> String {
    let header = format!("  {name}:");
    let mut lines = text.lines().skip_while(|line| *line != header);
    assert!(lines.next().is_some(), "job {name}");
    lines
        .take_while(|line| !line.starts_with("  ") || line.starts_with("   "))
        .collect::<Vec<_>>()
        .join(
            "
",
        )
}

#[test]
fn ci_cancels_stale_pull_request_runs_but_never_a_push_to_main() {
    let text = read(".github/workflows/ci.yml");
    assert!(has_line(
        &text,
        "group: ci-${{ github.event.pull_request.number || github.run_id }}"
    ));
    assert!(has_line(
        &text,
        "cancel-in-progress: ${{ github.event_name == 'pull_request' }}"
    ));
}

const WINDOWS_MATRIX: &str = "os: ${{ fromJSON((github.event_name == 'push' || needs.scope.outputs.windows == 'true') && '[\"ubuntu-latest\",\"windows-latest\"]' || '[\"ubuntu-latest\"]') }}";

/// Sur `main`, `zenoh-check-windows` teste déjà l'adaptateur : la jambe Windows de `zenoh-check`
/// ne sert qu'aux pull requests.
const ZENOH_MATRIX: &str = "os: ${{ fromJSON((github.event_name == 'pull_request' && needs.scope.outputs.windows == 'true') && '[\"ubuntu-latest\",\"windows-latest\"]' || '[\"ubuntu-latest\"]') }}";

/// `check` exclut `mx-transport-zenoh` : son job a sa propre jambe Windows.
#[test]
fn windows_runs_on_push_and_on_concerned_pull_requests() {
    let text = read(".github/workflows/ci.yml");
    assert!(has_line(
        &job(&text, "scope"),
        "windows: ${{ steps.scope.outputs.windows }}"
    ));
    for (name, matrix) in [("check", WINDOWS_MATRIX), ("zenoh-check", ZENOH_MATRIX)] {
        let body = job(&text, name);
        assert!(has_line(&body, matrix), "{name}");
        assert!(has_line(&body, "runs-on: ${{ matrix.os }}"), "{name}");
        assert!(has_line(&body, "shell: bash"), "{name}");
    }
    assert!(has_line(&job(&text, "zenoh-check"), "timeout-minutes: 45"));
}

#[test]
fn check_runs_on_every_push_and_on_pull_requests_that_are_not_documentation_only() {
    let text = read(".github/workflows/ci.yml");
    let check = job(&text, "check");
    assert!(has_line(
        &check,
        "if: github.event_name == 'push' || needs.scope.outputs.docs_only != 'true'"
    ));
    assert!(has_line(&check, "needs: scope"));
    assert!(check.contains("sh scripts/ci.sh"));
}

#[test]
fn docs_only_pull_requests_run_check_docs_and_check_hygiene() {
    let text = read(".github/workflows/ci.yml");
    let docs = job(&text, "docs-check");
    assert!(has_line(&docs, "needs: scope"), "{docs}");
    assert!(
        has_line(
            &docs,
            "if: github.event_name == 'pull_request' && needs.scope.outputs.docs_only == 'true'"
        ),
        "{docs}"
    );
    assert!(docs.contains("cargo run -p xtask -- check-docs"), "{docs}");
    assert!(
        docs.contains("cargo run -p xtask -- check-hygiene"),
        "{docs}"
    );
    assert!(!docs.contains("scripts/ci.sh"), "{docs}");
    assert!(!docs.contains("continue-on-error"), "{docs}");
    assert!(!docs.contains("|| true"), "{docs}");
}

#[test]
fn mutants_and_fuzz_build_need_a_pull_request_touching_rust() {
    let text = read(".github/workflows/ci.yml");
    for name in ["mutants", "fuzz-build"] {
        let body = job(&text, name);
        assert!(
            has_line(
                &body,
                "if: github.event_name == 'pull_request' && needs.scope.outputs.rust == 'true'"
            ),
            "{name}"
        );
        assert!(has_line(&body, "needs: scope"), "{name}");
    }
}

#[test]
fn scope_job_diffs_pull_requests_and_stays_empty_on_push() {
    let text = read(".github/workflows/ci.yml");
    let scope = job(&text, "scope");
    assert!(scope
        .contains("git -c core.quotepath=false diff --no-renames --name-only \"$BASE...HEAD\""));
    assert!(scope.contains("sh scripts/ci-scope.sh >> \"$GITHUB_OUTPUT\""));
    assert!(scope.contains("if [ \"$EVENT\" = pull_request ]; then"));
    assert!(!scope.contains("run: ${{") && !scope.contains("${{ github.base_ref }}\"\n"));
}

#[test]
fn rust_cache_is_pinned_to_a_commit_and_present_where_it_compiles() {
    for (file, cached) in [
        (
            ".github/workflows/ci.yml",
            &[
                "check",
                "docs-check",
                "fuzz-build",
                "zenoh-check",
                "zenoh-check-windows",
            ][..],
        ),
        (".github/workflows/code-review.yml", &["verdict"]),
    ] {
        let text = read(file);
        for line in text.lines().filter(|l| l.contains("Swatinem/rust-cache")) {
            let (_, tail) = line.split_once("rust-cache@").expect("version");
            let sha = tail.split_whitespace().next().expect("sha");
            assert!(
                sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit()),
                "{file} : {line}"
            );
        }
        for name in cached {
            assert!(
                job(&text, name).contains("Swatinem/rust-cache@"),
                "{file} : {name}"
            );
        }
    }
}

const VERDICT_PREFIX: &str = "startsWith(github.event.comment.body, 'code-review :')";
const VERDICT_BEFORE_EDIT: &str = "startsWith(github.event.changes.body.from, 'code-review :')";

#[test]
fn verdict_job_runs_on_pull_request_events_and_on_verdict_comments_only() {
    let text = read(".github/workflows/code-review.yml");
    let body = job(&text, "verdict");
    assert!(body.contains("github.event_name == 'pull_request'"));
    assert!(body.contains("github.event.issue.pull_request"));
    assert!(body.contains(VERDICT_PREFIX));
    assert!(
        body.contains(VERDICT_BEFORE_EDIT),
        "un verdict édité en autre chose doit relancer le statut"
    );
    assert!(!text.contains("run: ${{ github.event.comment.body"));
}

#[test]
fn ignored_comments_never_cancel_a_verdict_run() {
    let text = read(".github/workflows/code-review.yml");
    let group = text
        .lines()
        .find(|line| line.trim().starts_with("group:"))
        .expect("groupe");
    assert!(group.contains(VERDICT_PREFIX), "{group}");
    assert!(group.contains(VERDICT_BEFORE_EDIT), "{group}");
    assert!(
        group.contains("format('-ignored-{0}', github.run_id)"),
        "{group}"
    );
}

#[test]
fn pull_request_and_verdict_comment_runs_do_not_cancel_each_other() {
    let text = read(".github/workflows/code-review.yml");
    let group = text
        .lines()
        .find(|line| line.trim().starts_with("group:"))
        .expect("groupe");
    assert!(
        group.contains("${{ github.event_name }}"),
        "pull_request et issue_comment ne doivent pas partager le même groupe : {group}"
    );
    assert!(
        group.contains("${{ github.event.pull_request.number || github.event.issue.number }}"),
        "deux runs du même événement sur la même PR doivent partager un groupe : {group}"
    );
    assert!(has_line(&text, "cancel-in-progress: true"));
}

#[test]
fn scope_checkout_fetches_the_full_history_for_the_base_diff() {
    let text = read(".github/workflows/ci.yml");
    let scope = job(&text, "scope");
    assert!(has_line(&scope, "fetch-depth: 0"), "{scope}");
    assert!(!scope.contains("&& 0 ||"), "0 est faux dans une expression");
}

fn ci_commands(script: &str) -> Vec<String> {
    read(script)
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if let Some(command) = line.strip_prefix("step ") {
                return Some(command.to_owned());
            }
            let arguments = line.strip_prefix("Invoke-Step @(")?.strip_suffix(')')?;
            let mut command = String::from("cargo");
            for argument in arguments.split('\'').skip(1).step_by(2) {
                command.push(' ');
                command.push_str(argument);
            }
            Some(command)
        })
        .collect()
}

fn no_default_features_crates(commands: &[String]) -> Vec<String> {
    let mut crates = Vec::new();
    for command in commands.iter().filter(|command| {
        command.starts_with("cargo check") && command.contains(" --no-default-features")
    }) {
        let tokens: Vec<&str> = command.split_whitespace().collect();
        for pair in tokens.windows(2) {
            if pair[0] == "-p" {
                crates.push(pair[1].to_owned());
            }
        }
    }
    crates
}

#[test]
fn local_ci_scripts_check_the_same_crates_and_locked_out_of_workspace_manifests() {
    let sh = ci_commands("scripts/ci.sh");
    let ps1 = ci_commands("scripts/ci.ps1");

    let sh_no_std = no_default_features_crates(&sh);
    let ps1_no_std = no_default_features_crates(&ps1);
    assert_eq!(
        sh_no_std, ps1_no_std,
        "scripts/ci.sh et scripts/ci.ps1 doivent vérifier les mêmes crates --no-default-features"
    );
    assert!(
        sh_no_std.iter().any(|name| name == "mx-crdt"),
        "mx-crdt absent de la vérification --no-default-features : {sh_no_std:?}"
    );

    for command in [
        "cargo check --manifest-path tools/mesure-alloc/Cargo.toml --locked",
        "cargo test --manifest-path tools/mesure-alloc/Cargo.toml --locked",
        "cargo fmt --manifest-path tools/mx-console/Cargo.toml --check",
        "cargo clippy --manifest-path tools/mx-console/Cargo.toml --all-targets --locked -- -D warnings",
        "cargo test --manifest-path tools/mx-console/Cargo.toml --locked",
        "cargo check --manifest-path fuzz/Cargo.toml --bins --locked",
    ] {
        for (script, commands) in [("scripts/ci.sh", &sh), ("scripts/ci.ps1", &ps1)] {
            assert!(
                commands.iter().any(|candidate| candidate == command),
                "{script} ne lance pas `{command}`"
            );
        }
    }
}

#[test]
fn mutants_shards_cover_every_part_once_and_are_dealt_round_robin() {
    let text = read(".github/workflows/ci.yml");
    let body = job(&text, "mutants");
    let shards: Vec<&str> = body
        .lines()
        .find_map(|line| line.trim().strip_prefix("shard: ["))
        .and_then(|list| list.strip_suffix(']'))
        .expect("liste des parts")
        .split(',')
        .map(|shard| shard.trim().trim_matches('"'))
        .collect();
    let expected: Vec<String> = (0..shards.len())
        .map(|part| format!("{part}/{}", shards.len()))
        .collect();
    assert_eq!(shards, expected);
    assert!(read("scripts/mutants-diff.sh").contains("--shard \"$shard\" --sharding round-robin"));
}

#[test]
fn local_ci_scripts_run_every_test_with_or_without_nextest() {
    for script in ["scripts/ci.sh", "scripts/ci.ps1"] {
        let commands = ci_commands(script);
        for command in [
            "cargo nextest run --workspace --exclude mx-transport-zenoh --all-features --no-fail-fast",
            "cargo test --workspace --exclude mx-transport-zenoh --all-features --doc",
            "cargo test --workspace --exclude mx-transport-zenoh --all-features",
        ] {
            assert!(
                commands.iter().any(|candidate| candidate == command),
                "{script} ne lance pas `{command}`"
            );
        }
    }
    let text = read(".github/workflows/ci.yml");
    assert!(job(&text, "check").contains("tool: cargo-nextest@"));
}

#[test]
fn zenoh_job_runs_on_every_push_and_on_pull_requests_in_its_scope() {
    let text = read(".github/workflows/ci.yml");
    assert!(has_line(
        &job(&text, "scope"),
        "zenoh: ${{ steps.scope.outputs.zenoh }}"
    ));
    let body = job(&text, "zenoh-check");
    for line in [
        "needs: scope",
        "if: github.event_name == 'push' || needs.scope.outputs.zenoh == 'true'",
        "- run: sh scripts/ci-zenoh.sh",
        "shared-key: zenoh",
    ] {
        assert!(has_line(&body, line), "{line}");
    }
    assert!(!body.contains("continue-on-error"), "{body}");
    assert!(!body.contains("|| true"), "{body}");
}

#[test]
fn zenoh_is_also_compiled_and_tested_on_windows_on_push_to_main_only() {
    let text = read(".github/workflows/ci.yml");
    assert!(text.contains("on:\n  push:\n    branches: [main]\n"));
    let body = job(&text, "zenoh-check-windows");
    for line in [
        "if: github.event_name == 'push'",
        "runs-on: windows-latest",
        "timeout-minutes: 45",
        "- run: cargo test --locked -p mx-transport-zenoh --all-features",
    ] {
        assert!(has_line(&body, line), "{line}");
    }
    assert!(!body.contains("continue-on-error"), "{body}");
    assert!(!body.contains("|| true"), "{body}");
}

#[test]
fn zenoh_script_runs_clippy_tests_and_documentation_of_the_crate() {
    assert_eq!(
        ci_commands("scripts/ci-zenoh.sh"),
        [
            "cargo clippy -p mx-transport-zenoh --all-targets --all-features -- -D warnings",
            "cargo test -p mx-transport-zenoh --all-features",
            "cargo doc -p mx-transport-zenoh --no-deps --all-features",
        ]
    );
    let script = read("scripts/ci-zenoh.sh");
    assert!(has_line(&script, "set -eu"));
    assert!(has_line(&script, "export RUSTDOCFLAGS=\"-D warnings\""));
}

#[test]
fn local_ci_scripts_cover_the_whole_workspace_except_the_zenoh_adapter() {
    for script in ["scripts/ci.sh", "scripts/ci.ps1"] {
        let commands = ci_commands(script);
        let mut covered = Vec::new();
        for command in commands.iter().filter(|c| c.contains(" --workspace")) {
            assert_eq!(
                command.matches("--exclude").count(),
                1,
                "{script} : {command}"
            );
            assert!(
                command.contains(" --workspace --exclude mx-transport-zenoh "),
                "{script} : {command}"
            );
            covered.push(command.split(' ').nth(1).expect("sous-commande"));
        }
        assert_eq!(
            covered,
            ["clippy", "nextest", "test", "test", "doc"],
            "{script}"
        );
        assert!(
            !commands
                .iter()
                .any(|c| c.contains("mx-transport-zenoh")
                    && !c.contains("--exclude mx-transport-zenoh")),
            "{script}"
        );
    }
}

/// `--exclude` n'empêche pas de compiler un crate dont un autre dépend.
#[test]
fn no_other_manifest_brings_the_zenoh_adapter_back_into_the_build() {
    let mut manifests = vec![
        // La racine : un alias `[workspace.dependencies]` ramènerait le crate sans le nommer.
        repository().join("Cargo.toml"),
        repository().join("xtask/Cargo.toml"),
        repository().join("fuzz/Cargo.toml"),
    ];
    for dir in ["crates", "tools"] {
        for entry in fs::read_dir(repository().join(dir)).expect(dir).flatten() {
            let manifest = entry.path().join("Cargo.toml");
            if manifest.is_file() && entry.file_name() != "mx-transport-zenoh" {
                manifests.push(manifest);
            }
        }
    }
    assert!(manifests.len() > 20, "{manifests:?}");
    for manifest in manifests {
        let text = fs::read_to_string(&manifest).expect("manifeste");
        assert!(
            !text
                .lines()
                .any(|line| !line.trim_start().starts_with('#') && line.contains("zenoh")),
            "{}",
            manifest.display()
        );
    }
}

#[test]
fn mutation_and_the_other_ci_jobs_never_compile_the_zenoh_adapter() {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("mutated-packages")
        .current_dir(repository())
        .output()
        .expect("xtask");
    assert!(output.status.success());
    let packages = String::from_utf8(output.stdout).expect("UTF-8");
    assert!(packages.contains("mx-core"), "{packages}");
    assert!(!packages.contains("zenoh"), "{packages}");
    for file in [
        ".github/workflows/ci.yml",
        "scripts/mutants-diff.sh",
        "scripts/mutants-full.sh",
    ] {
        assert!(!read(file).contains("--workspace"), "{file}");
    }
}

#[test]
fn mutation_on_the_diff_never_compiles_the_zenoh_adapter() {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["mutated-packages", "--diff"])
        .current_dir(repository())
        .output()
        .expect("xtask");
    assert!(output.status.success());
    let packages = String::from_utf8(output.stdout).expect("UTF-8");
    assert!(packages.contains("mx-core"), "{packages}");
    assert!(!packages.contains("zenoh"), "{packages}");
}
