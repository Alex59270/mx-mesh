//! Garde-fou `PreToolUse` d'Antigravity (`.agents/hooks.json`) et de Claude Code
//! (`.claude/settings.json`) :
//! bloque `gh pr merge`, `gh api .../merge(s)`, `git push` vers `main`, toute écriture
//! sous `docs/adr/`, et applique la porte brouillon / prêt de `gate`. Répond toujours en JSON
//! sur une seule ligne avec le code de sortie 0.

use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, ExitCode};

use serde_json::{json, Value};

use crate::gate;

mod quoting;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Decision {
    Allow,
    Deny(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Gemini,
    ClaudeCode,
}

impl Decision {
    fn to_json(&self, format: Format) -> String {
        match (self, format) {
            (Self::Allow, Format::Gemini) => r#"{"decision":"allow"}"#.to_owned(),
            (Self::Deny(reason), Format::Gemini) => {
                json!({ "decision": "deny", "reason": reason }).to_string()
            }
            (Self::Allow, Format::ClaudeCode) => "{}".to_owned(),
            (Self::Deny(reason), Format::ClaudeCode) => json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason
                }
            })
            .to_string(),
        }
    }
}

/// Point d'entrée de `xtask guard-hook` : lit la charge utile JSON sur `stdin` et écrit la
/// décision JSON sur `stdout` en sortant toujours avec `ExitCode::SUCCESS`. Reste volontairement
/// fail-open sur `stdin`/JSON illisible pour ne pas bloquer le harnais si le schéma évolue.
pub(crate) fn run() -> ExitCode {
    let mut input = String::new();
    if io::stdin().read_to_string(&mut input).is_err() {
        println!("{}", Decision::Allow.to_json(Format::Gemini));
        return ExitCode::SUCCESS;
    }
    let (format, decision) = match serde_json::from_str::<Value>(&input) {
        Ok(payload) => evaluate_with_format(&payload, git_current_branch),
        Err(_) => (Format::Gemini, Decision::Allow),
    };
    println!("{}", decision.to_json(format));
    ExitCode::SUCCESS
}

/// Évalue une charge utile `PreToolUse` sans effet de bord ; `current_branch` n'est appelé
/// que si un `git push` cible implicitement la branche courante.
#[cfg(test)]
pub(crate) fn evaluate_decision(
    payload: &Value,
    current_branch: impl Fn(&str) -> Option<String>,
) -> Decision {
    evaluate_with_format(payload, current_branch).1
}

fn evaluate_with_format(
    payload: &Value,
    current_branch: impl Fn(&str) -> Option<String>,
) -> (Format, Decision) {
    let (format, parsed) = parse_call(payload);
    let decision = match parsed {
        Err(reason) => Decision::Deny(reason),
        Ok(None) => Decision::Allow,
        Ok(Some(Call::Write(path))) => {
            if path_targets_docs_adr(payload_cwd(payload), path) {
                Decision::Deny(WRITE_TO_ADR_DENIED.to_owned())
            } else {
                Decision::Allow
            }
        }
        Ok(Some(Call::Shell(command_line))) => {
            let reading = quoting::read(command_line);
            if mentions_forbidden_command(&reading.net_text) {
                Decision::Deny(SAFETY_NET_DENIED.to_owned())
            } else {
                evaluate_command(
                    &reading.analysis_text,
                    payload_cwd(payload),
                    &current_branch,
                )
            }
        }
    };
    (format, decision)
}

const SAFETY_NET_DENIED: &str = "commande d'écriture de fusion interdite : `gh pr merge`, `gh api .../merge` et `git push ... main` sont bloqués ; seule l'utilisatrice ou l'utilisateur fusionne et pousse sur main.";

const GH_API_VALUE_FLAGS: [&str; 19] = [
    "-X",
    "--method",
    "-H",
    "--header",
    "-f",
    "--raw-field",
    "-F",
    "--field",
    "-q",
    "--jq",
    "-t",
    "--template",
    "--input",
    "--cache",
    "--hostname",
    "-R",
    "--repo",
    "-p",
    "--preview",
];

/// Filet par segments et jetons, indépendant de l'analyse structurée : refuse une commande
/// qui écrit une fusion (`gh pr merge`, `gh api .../merge(s)`, mutation GraphQL
/// `mergePullRequest`, `git push` vers `main`), y compris cachée dans un wrapper, un alias ou
/// une chaîne exécutée. Les lectures (`gh pr view --json mergedAt`, `gh issue create --title
/// "merge"`) et `git merge` ne sont pas des écritures de fusion et passent.
///
/// Le texte reçu est celui de `quoting::read` : sans chaînes entre guillemets ni corps de
/// heredoc tant qu'ils sont des données (`--body "…"`, `-m '…'`, `cat <<'EOF'`), la ligne
/// entière sinon. Le texte cité reste donc analysé dès qu'il peut être exécuté : programme
/// hors de la liste des commandes de données (`sh -c "…"`, `pwsh -Command "…"`, `env … sh -c`,
/// `eval`, `xargs`), `gh api` ou `gh alias`, `git` à option d'exécution, expansion (`$`,
/// accent grave, antislash), guillemet non fermé. Le contenu des fichiers de `--body-file` ou
/// `-F` n'est jamais lu. Limite connue : un heredoc écrit dans un fichier (`cat > x.sh <<'EOF'`)
/// puis exécuté par une autre commande n'est pas vu, comme une écriture par l'outil d'écriture.
fn mentions_forbidden_command(command_line: &str) -> bool {
    let mut has_gh_api_graphql = false;
    for segment in split_shell_segments(command_line) {
        let words = flattened_words(&segment);
        for (start, word) in words.iter().enumerate() {
            let rest = words.get(start + 1..).unwrap_or_default();
            if is_program_word(word, "gh") {
                if gh_mentions_merge(rest) {
                    return true;
                }
                if gh_mentions_graphql(rest) {
                    has_gh_api_graphql = true;
                }
            } else if is_program_word(word, "git") && git_mentions_push_main(rest) {
                return true;
            }
        }
    }
    has_gh_api_graphql
        && command_line
            .to_ascii_lowercase()
            .contains("mergepullrequest")
}

/// Éclate chaque jeton d'un segment en mots, en retirant la ponctuation shell qui peut
/// séparer une commande cachée dans un argument cité. Un `#` coupe le reste du jeton
/// (commentaire d'une chaîne `env -S`) et `\_` sépare comme l'interprète `env -S`.
fn flattened_words(tokens: &[String]) -> Vec<String> {
    let mut words = Vec::new();
    for token in tokens {
        let chars: Vec<char> = token.chars().collect();
        let mut current = String::new();
        let mut i = 0;
        while let Some(&ch) = chars.get(i) {
            if ch == '#' {
                break;
            }
            if ch == '\\' {
                flush_word(&mut current, &mut words);
                i += if chars.get(i + 1) == Some(&'_') { 2 } else { 1 };
                continue;
            }
            if is_word_char(ch) {
                current.push(ch);
            } else {
                flush_word(&mut current, &mut words);
            }
            i += 1;
        }
        flush_word(&mut current, &mut words);
    }
    words
}

fn flush_word(current: &mut String, words: &mut Vec<String>) {
    if !current.is_empty() {
        words.push(std::mem::take(current));
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric()
        || matches!(
            ch,
            '_' | '-' | '/' | '.' | ':' | '=' | '+' | '@' | '%' | '~'
        )
}

fn is_program_word(word: &str, expected: &str) -> bool {
    let candidate = if is_env_assignment(word) {
        word.split_once('=').map_or(word, |(_, value)| value)
    } else {
        word
    };
    executable_name(candidate) == expected
}

fn gh_subcommand(args: &[String]) -> Option<(String, &[String])> {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let arg = arg.as_str();
        if matches!(arg, "-R" | "--repo" | "--hostname") {
            i += 2;
            continue;
        }
        if arg.starts_with('-') {
            i += 1;
            continue;
        }
        return Some((
            arg.to_ascii_lowercase(),
            args.get(i + 1..).unwrap_or_default(),
        ));
    }
    None
}

fn gh_mentions_merge(args: &[String]) -> bool {
    let Some((subcommand, rest)) = gh_subcommand(args) else {
        return false;
    };
    match subcommand.as_str() {
        "pr" => pr_mentions_merge(rest),
        "api" => api_mentions_merge(rest),
        "alias" => rest.iter().enumerate().any(|(start, _)| {
            rest.get(start..).is_some_and(|suffix| {
                let Some((sub, sub_rest)) = gh_subcommand(suffix) else {
                    return false;
                };
                match sub.as_str() {
                    "pr" => pr_mentions_merge(sub_rest),
                    "api" => api_mentions_merge(sub_rest),
                    _ => false,
                }
            })
        }),
        _ => false,
    }
}

fn gh_mentions_graphql(args: &[String]) -> bool {
    let Some((subcommand, rest)) = gh_subcommand(args) else {
        return false;
    };
    subcommand == "api"
        && rest
            .iter()
            .any(|word| word.trim_matches('/').eq_ignore_ascii_case("graphql"))
}

fn pr_mentions_merge(args: &[String]) -> bool {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let arg = arg.as_str();
        if matches!(arg, "-R" | "--repo" | "--hostname") {
            i += 2;
            continue;
        }
        if arg.starts_with('-') {
            i += 1;
            continue;
        }
        return arg.eq_ignore_ascii_case("merge");
    }
    false
}

fn api_mentions_merge(args: &[String]) -> bool {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let arg = arg.as_str();
        if GH_API_VALUE_FLAGS.contains(&arg) {
            i += 2;
            continue;
        }
        if arg.starts_with('-') {
            i += 1;
            continue;
        }
        let lowered = arg.to_ascii_lowercase();
        if gh_api_targets_merge(arg) || lowered.contains("mergepullrequest") {
            return true;
        }
        i += 1;
    }
    false
}

fn git_mentions_push_main(args: &[String]) -> bool {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let arg = arg.as_str();
        if matches!(
            arg,
            "-C" | "-c"
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--super-prefix"
                | "--config-env"
        ) {
            i += 2;
            continue;
        }
        if arg.starts_with('-') {
            i += 1;
            continue;
        }
        if !arg.eq_ignore_ascii_case("push") {
            return false;
        }
        return push_args_mention_main(args.get(i + 1..).unwrap_or_default());
    }
    false
}

fn push_args_mention_main(args: &[String]) -> bool {
    let mut positionals: Vec<&str> = Vec::new();
    let mut end_of_flags = false;
    let mut i = 0;
    while let Some(arg) = args.get(i).map(String::as_str) {
        if !end_of_flags {
            if arg == "--" {
                end_of_flags = true;
                i += 1;
                continue;
            }
            if matches!(arg, "--all" | "--branches" | "--mirror") {
                return true;
            }
            if arg == "--repo" {
                i += 2;
                continue;
            }
            if matches!(arg, "-o" | "--push-option" | "--receive-pack" | "--exec") {
                i += 2;
                continue;
            }
            if arg.starts_with('-') {
                i += 1;
                continue;
            }
        }
        positionals.push(arg);
        i += 1;
    }
    positionals
        .iter()
        .any(|spec| refspec_targets_main_literally(spec))
}

fn refspec_targets_main_literally(spec: &str) -> bool {
    let spec = spec.strip_prefix('+').unwrap_or(spec);
    match spec.split_once(':') {
        Some((_, destination)) => destination == "main" || destination == "refs/heads/main",
        None => spec == "main" || spec == "refs/heads/main",
    }
}

const WRITE_TO_ADR_DENIED: &str =
    "écriture interdite sous `docs/adr/` : les décisions vont dans `docs/DECISIONS.md`";

enum Call<'a> {
    Write(&'a str),
    Shell(&'a str),
}

type Parsed<'a> = Result<Option<Call<'a>>, String>;

/// Détecte le format (Gemini `toolCall`, sinon Claude Code `tool_name`) et réduit l'appel à une
/// écriture de fichier ou à une ligne de commande. `Ok(None)` : outil hors périmètre. `Err` :
/// outil du périmètre dont un champ attendu manque, refusé dans le doute.
fn parse_call(payload: &Value) -> (Format, Parsed<'_>) {
    if let Some(tool_call) = payload.get("toolCall") {
        return (Format::Gemini, parse_gemini(tool_call));
    }
    let Some(tool) = payload.get("tool_name").and_then(Value::as_str) else {
        return (Format::Gemini, Ok(None));
    };
    let input = payload.get("tool_input");
    let parsed = match tool {
        "Write" | "Edit" => required(
            tool,
            input,
            "tool_input.file_path",
            "file_path",
            Call::Write,
        ),
        "Bash" | "PowerShell" => {
            required(tool, input, "tool_input.command", "command", Call::Shell)
        }
        _ => Ok(None),
    };
    (Format::ClaudeCode, parsed)
}

fn parse_gemini(tool_call: &Value) -> Parsed<'_> {
    let args = tool_call.get("args");
    match tool_call.get("name").and_then(Value::as_str) {
        Some(tool @ ("write_file" | "edit_file")) => {
            required(tool, args, "args.Path", "Path", Call::Write)
        }
        Some(tool @ "run_command") => {
            required(tool, args, "args.CommandLine", "CommandLine", Call::Shell)
        }
        _ => Ok(None),
    }
}

fn required<'a>(
    tool: &str,
    container: Option<&'a Value>,
    label: &str,
    field: &str,
    make: fn(&'a str) -> Call<'a>,
) -> Parsed<'a> {
    container
        .and_then(|value| value.get(field))
        .and_then(Value::as_str)
        .map(|value| Some(make(value)))
        .ok_or_else(|| {
            format!("appel `{tool}` illisible : champ `{label}` absent, refusé dans le doute")
        })
}

fn payload_cwd(payload: &Value) -> &str {
    if let Some(cwd) = payload
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return cwd;
    }
    if let Some(paths) = payload.get("workspacePaths").and_then(Value::as_array) {
        if let Some(first) = paths
            .iter()
            .filter_map(Value::as_str)
            .find(|s| !s.trim().is_empty())
        {
            return first;
        }
    }
    "."
}

const MAX_SUBSHELL_DEPTH: usize = 4;

const SUBSHELL_TOO_DEEP: &str = "shell imbriqué trop profondément, commande non vérifiable";

const ENV_SPLIT_TOO_DEEP: &str = "`env -S` imbriqué trop profondément, commande non vérifiable";

fn evaluate_command(
    command_line: &str,
    cwd: &str,
    current_branch: &impl Fn(&str) -> Option<String>,
) -> Decision {
    evaluate_command_with_depth(command_line, cwd, current_branch, 0)
}

fn evaluate_command_with_depth(
    command_line: &str,
    cwd: &str,
    current_branch: &impl Fn(&str) -> Option<String>,
    depth: usize,
) -> Decision {
    let mut effective_cwd = cwd.to_owned();
    for segment in split_shell_segments(command_line) {
        if let Some(reason) = check_redirection_to_adr(&segment, &effective_cwd) {
            return Decision::Deny(reason);
        }
        let Stripped {
            tokens,
            cwd: command_cwd,
        } = match strip_leading_wrappers(&segment, &effective_cwd) {
            Ok(stripped) => stripped,
            Err(reason) => return Decision::Deny(reason),
        };
        let Some((program, rest)) = tokens.split_first() else {
            continue;
        };
        let exe = executable_name(program);
        if is_cd_command(&exe) {
            if let Some(dir) = cd_target(rest) {
                effective_cwd = resolve_cwd(&effective_cwd, dir);
            }
            continue;
        }
        if let Some(inner) = extract_subshell_command(&exe, rest) {
            if depth >= MAX_SUBSHELL_DEPTH {
                return Decision::Deny(SUBSHELL_TOO_DEEP.to_owned());
            }
            if let Decision::Deny(reason) =
                evaluate_command_with_depth(&inner, &command_cwd, current_branch, depth + 1)
            {
                return Decision::Deny(reason);
            }
            continue;
        }
        if exe == "gh" {
            if let Some(reason) = check_gh(rest, &command_cwd) {
                return Decision::Deny(reason);
            }
        } else if exe == "git" {
            if let Some(reason) = check_git(rest, &command_cwd, current_branch) {
                return Decision::Deny(reason);
            }
        } else if is_write_command(&exe) {
            if let Some(reason) = check_write_to_adr(rest, &command_cwd) {
                return Decision::Deny(reason);
            }
        }
    }
    Decision::Allow
}

fn is_cd_command(exe: &str) -> bool {
    matches!(exe, "cd" | "chdir" | "set-location" | "sl" | "pushd")
}

fn cd_target(args: &[String]) -> Option<&str> {
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            return args.get(i + 1).map(String::as_str);
        }
        if arg.eq_ignore_ascii_case("-path") || arg.eq_ignore_ascii_case("-literalpath") {
            return args.get(i + 1).map(String::as_str);
        }
        if arg == "-" {
            return None;
        }
        if arg.starts_with('-') {
            i += 1;
            continue;
        }
        return Some(arg);
    }
    None
}

fn extract_subshell_command(exe: &str, args: &[String]) -> Option<String> {
    match exe {
        "sh" | "bash" | "zsh" | "dash" | "ash" | "ksh" => {
            let mut i = 0;
            while i < args.len() {
                let arg = args[i].as_str();
                if arg == "--" {
                    return None;
                }
                if arg == "-o" || arg == "+o" {
                    i += 2;
                    continue;
                }
                if arg == "-c"
                    || (arg.starts_with('-')
                        && !arg.starts_with("--")
                        && arg[1..].bytes().all(|b| b.is_ascii_alphabetic())
                        && arg[1..].contains('c'))
                {
                    return args.get(i + 1).cloned();
                }
                i += 1;
            }
            None
        }
        "cmd" => {
            for (i, arg) in args.iter().enumerate() {
                if arg.eq_ignore_ascii_case("/c") || arg.eq_ignore_ascii_case("/k") {
                    let rest = &args[i + 1..];
                    return (!rest.is_empty()).then(|| rest.join(" "));
                }
            }
            None
        }
        "powershell" | "pwsh" => {
            for (i, arg) in args.iter().enumerate() {
                if arg.eq_ignore_ascii_case("-c")
                    || arg.eq_ignore_ascii_case("-command")
                    || arg.eq_ignore_ascii_case("/c")
                    || arg.eq_ignore_ascii_case("/command")
                {
                    let rest = &args[i + 1..];
                    return (!rest.is_empty()).then(|| rest.join(" "));
                }
            }
            None
        }
        _ => None,
    }
}

/// Découpe une ligne shell en segments séparés par `;`, `&&`, `||`, `|`, `&`, `(`, `)`, `` ` ``
/// et retours à la ligne, tout en respectant les guillemets simples et doubles et en isolant
/// les opérateurs de redirection `>` / `>>`.
fn split_shell_segments(input: &str) -> Vec<Vec<String>> {
    let mut segments: Vec<Vec<String>> = Vec::new();
    let mut current_segment: Vec<String> = Vec::new();
    let mut current_token = String::new();
    let mut in_single = false;
    let mut in_double = false;

    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    // Un jeton entre guillemets reste un jeton même vide (`-C ''`).
    let quoted = std::cell::Cell::new(false);
    let flush_token = |token: &mut String, segment: &mut Vec<String>| {
        if quoted.replace(false) || !token.is_empty() {
            segment.push(std::mem::take(token));
        }
    };
    let flush_segment =
        |token: &mut String, segment: &mut Vec<String>, segments: &mut Vec<Vec<String>>| {
            flush_token(token, segment);
            if !segment.is_empty() {
                segments.push(std::mem::take(segment));
            }
        };

    while i < chars.len() {
        let ch = chars[i];
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                current_token.push(ch);
            }
            i += 1;
            continue;
        }
        if in_double {
            if ch == '\\' && chars.get(i + 1) == Some(&'"') {
                current_token.push('"');
                i += 2;
                continue;
            }
            if ch == '"' {
                in_double = false;
            } else {
                current_token.push(ch);
            }
            i += 1;
            continue;
        }
        match ch {
            '\'' => {
                in_single = true;
                quoted.set(true);
                i += 1;
            }
            '"' => {
                in_double = true;
                quoted.set(true);
                i += 1;
            }
            ';' | '|' | '&' | '\n' | '\r' | '(' | ')' | '`' => {
                // `>` précédé de `&` (ex. `&>`) reste traité avec la redirection.
                if ch == '&' && chars.get(i + 1) == Some(&'>') {
                    flush_token(&mut current_token, &mut current_segment);
                    if chars.get(i + 2) == Some(&'>') {
                        current_segment.push("&>>".to_owned());
                        i += 3;
                    } else {
                        current_segment.push("&>".to_owned());
                        i += 2;
                    }
                } else {
                    flush_segment(&mut current_token, &mut current_segment, &mut segments);
                    i += 1;
                }
            }
            '>' => {
                flush_token(&mut current_token, &mut current_segment);
                if chars.get(i + 1) == Some(&'>') {
                    current_segment.push(">>".to_owned());
                    i += 2;
                } else {
                    current_segment.push(">".to_owned());
                    i += 1;
                }
            }
            c if c.is_whitespace() => {
                flush_token(&mut current_token, &mut current_segment);
                i += 1;
            }
            _ => {
                current_token.push(ch);
                i += 1;
            }
        }
    }
    flush_segment(&mut current_token, &mut current_segment, &mut segments);
    segments
}

/// Retire les préfixes qui n'ôtent rien à la commande (`$`, `command`, `sudo`, `env`,
/// affectations…), reconnus par leur nom d'exécutable (chemin et extension ignorés).
/// `Err` : option de `env` ou de `sudo` inconnue, ou `env -S` trop imbriqué : la commande
/// réelle ne peut pas être localisée.
fn strip_leading_wrappers(segment: &[String], base_cwd: &str) -> Result<Stripped, String> {
    let mut work = segment.to_vec();
    let mut cwd = base_cwd.to_owned();
    let mut expansions = 0;
    let mut idx = 0;
    while idx < work.len() {
        if is_env_assignment(&work[idx]) {
            idx += 1;
            continue;
        }
        let wrapper = match executable_name(&work[idx]).as_str() {
            "env" => Wrapper::Env,
            "sudo" => Wrapper::Sudo,
            "$" | "command" => {
                idx += 1;
                continue;
            }
            _ => break,
        };
        idx += 1;
        while idx < work.len() {
            let option = work[idx].as_str();
            if is_env_assignment(option) {
                idx += 1;
            } else if option == "--" {
                idx += 1;
                break;
            } else if option.starts_with('-') {
                let parsed = parse_wrapper_option(wrapper, &work, idx).ok_or_else(|| {
                    format!(
                        "option {} inconnue, commande non vérifiable",
                        wrapper.name()
                    )
                })?;
                idx = parsed.next;
                match parsed.argument {
                    Some((WrapperArgument::Chdir, dir)) => cwd = resolve_cwd(&cwd, &dir),
                    Some((WrapperArgument::Split, string)) => {
                        expansions += 1;
                        if expansions > MAX_SUBSHELL_DEPTH {
                            return Err(ENV_SPLIT_TOO_DEEP.to_owned());
                        }
                        let mut expanded = vec!["env".to_owned()];
                        expanded.extend(split_shell_segments(&string).into_iter().flatten());
                        expanded.extend_from_slice(&work[idx..]);
                        work = expanded;
                        idx = 0;
                        break;
                    }
                    Some((WrapperArgument::Skip, _)) | None => {}
                }
            } else {
                break;
            }
        }
    }
    Ok(Stripped {
        tokens: work.split_off(idx),
        cwd,
    })
}

struct Stripped {
    tokens: Vec<String>,
    /// Répertoire effectif de la commande, après les `-C` de `env` et les `-D` de `sudo`.
    cwd: String,
}

#[derive(Clone, Copy)]
enum Wrapper {
    Env,
    Sudo,
}

impl Wrapper {
    fn name(self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::Sudo => "sudo",
        }
    }
}

#[derive(Clone, Copy)]
enum WrapperArgument {
    Chdir,
    /// Argument sans effet sur la commande jugée (variable, utilisateur, invite…).
    Skip,
    /// Chaîne de `env -S`, découpée puis évaluée comme une commande.
    Split,
}

enum OptionKind {
    Flag,
    /// Option dont la valeur ne peut être que collée (`--preserve-env=PATH`).
    FlagWithOptionalValue,
    Argument(WrapperArgument),
}

struct WrapperOption {
    next: usize,
    argument: Option<(WrapperArgument, String)>,
}

fn short_option_kind(wrapper: Wrapper, letter: char) -> Option<OptionKind> {
    use WrapperArgument::{Chdir, Skip, Split};
    Some(match (wrapper, letter) {
        (Wrapper::Env, 'i' | '0' | 'v') => OptionKind::Flag,
        (Wrapper::Env, 'C') => OptionKind::Argument(Chdir),
        (Wrapper::Env, 'u') => OptionKind::Argument(Skip),
        (Wrapper::Env, 'S') => OptionKind::Argument(Split),
        (
            Wrapper::Sudo,
            'A' | 'B' | 'b' | 'E' | 'e' | 'H' | 'i' | 'K' | 'k' | 'l' | 'n' | 'P' | 'S' | 's' | 'V'
            | 'v',
        ) => OptionKind::Flag,
        (Wrapper::Sudo, 'D') => OptionKind::Argument(Chdir),
        (Wrapper::Sudo, 'C' | 'g' | 'h' | 'p' | 'r' | 't' | 'U' | 'u') => {
            OptionKind::Argument(Skip)
        }
        _ => return None,
    })
}

fn long_option_kind(wrapper: Wrapper, name: &str) -> Option<OptionKind> {
    use WrapperArgument::{Chdir, Skip, Split};
    Some(match (wrapper, name) {
        (Wrapper::Env, "ignore-environment" | "null" | "debug") => OptionKind::Flag,
        (Wrapper::Env, "chdir") => OptionKind::Argument(Chdir),
        (Wrapper::Env, "unset") => OptionKind::Argument(Skip),
        (Wrapper::Env, "split-string") => OptionKind::Argument(Split),
        (
            Wrapper::Sudo,
            "askpass" | "background" | "bell" | "edit" | "help" | "list" | "login"
            | "non-interactive" | "preserve-groups" | "remove-timestamp" | "reset-timestamp"
            | "set-home" | "shell" | "stdin" | "validate" | "version",
        ) => OptionKind::Flag,
        (Wrapper::Sudo, "preserve-env") => OptionKind::FlagWithOptionalValue,
        (Wrapper::Sudo, "chdir") => OptionKind::Argument(Chdir),
        (
            Wrapper::Sudo,
            "user" | "group" | "host" | "prompt" | "role" | "type" | "other-user" | "close-from",
        ) => OptionKind::Argument(Skip),
        _ => return None,
    })
}

/// Lit l'option de `wrapper` à `segment[idx]` (groupes courts `-iC dir` et formes longues
/// compris) et consomme son argument, collé ou dans le jeton suivant. `None` : option inconnue.
fn parse_wrapper_option(wrapper: Wrapper, segment: &[String], idx: usize) -> Option<WrapperOption> {
    let option = segment[idx].as_str();
    let flag = WrapperOption {
        next: idx + 1,
        argument: None,
    };
    let with_argument = |kind: WrapperArgument, attached: Option<&str>| match attached {
        Some(value) => WrapperOption {
            next: idx + 1,
            argument: Some((kind, value.to_owned())),
        },
        None => WrapperOption {
            next: idx + 2,
            argument: segment.get(idx + 1).map(|value| (kind, value.clone())),
        },
    };
    if let Some(long) = option.strip_prefix("--") {
        let (name, attached) = match long.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (long, None),
        };
        return match long_option_kind(wrapper, name)? {
            OptionKind::Flag if attached.is_none() => Some(flag),
            OptionKind::Flag => None,
            OptionKind::FlagWithOptionalValue => Some(flag),
            OptionKind::Argument(kind) => Some(with_argument(kind, attached)),
        };
    }
    for (offset, letter) in option[1..].char_indices() {
        match short_option_kind(wrapper, letter)? {
            OptionKind::Flag | OptionKind::FlagWithOptionalValue => {}
            OptionKind::Argument(kind) => {
                let rest = &option[offset + 2..];
                return Some(with_argument(kind, (!rest.is_empty()).then_some(rest)));
            }
        }
    }
    Some(flag)
}

fn is_env_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !name.as_bytes()[0].is_ascii_digit()
}

fn executable_name(token: &str) -> String {
    let basename = token
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(token)
        .to_ascii_lowercase();
    for suffix in [".exe", ".cmd", ".bat", ".ps1"] {
        if let Some(stripped) = basename.strip_suffix(suffix) {
            return stripped.to_owned();
        }
    }
    basename
}

fn check_gh(args: &[String], cwd: &str) -> Option<String> {
    let mut i = 0;
    let mut subcommand_idx = None;
    while i < args.len() {
        let arg = args[i].as_str();
        if matches!(arg, "-R" | "--repo" | "--hostname") {
            i += 2;
            continue;
        }
        if arg.starts_with('-') {
            i += 1;
            continue;
        }
        subcommand_idx = Some(i);
        break;
    }
    let idx = subcommand_idx?;
    let subcommand = args[idx].to_ascii_lowercase();
    let rest = &args[idx + 1..];

    if subcommand == "pr" {
        let mut j = 0;
        while j < rest.len() {
            let arg = rest[j].as_str();
            if matches!(arg, "-R" | "--repo" | "--hostname") {
                j += 2;
                continue;
            }
            if arg.starts_with('-') {
                j += 1;
                continue;
            }
            if arg.eq_ignore_ascii_case("merge") {
                return Some(
                    "`gh pr merge` est interdit : seul l'utilisateur fusionne les PR".to_owned(),
                );
            }
            if arg.eq_ignore_ascii_case("create") {
                return gate::check_create(&rest[j + 1..], cwd);
            }
            if arg.eq_ignore_ascii_case("ready") {
                return gate::check_ready(&rest[j + 1..], cwd);
            }
            break;
        }
    } else if subcommand == "api" {
        let mut j = 0;
        while j < rest.len() {
            let arg = rest[j].as_str();
            if GH_API_VALUE_FLAGS.contains(&arg) {
                j += 2;
                continue;
            }
            if arg.starts_with('-') {
                j += 1;
                continue;
            }
            if gh_api_targets_merge(arg) {
                return Some(format!(
                    "`gh api {arg}` est interdit : seul l'utilisateur fusionne les PR"
                ));
            }
            j += 1;
        }
        return gate::check_api(rest, cwd);
    }
    None
}

fn gh_api_targets_merge(endpoint: &str) -> bool {
    let cleaned = endpoint
        .split(['?', '#'])
        .next()
        .unwrap_or(endpoint)
        .trim_end_matches('/')
        .to_ascii_lowercase();
    cleaned == "merge"
        || cleaned == "merges"
        || cleaned.ends_with("/merge")
        || cleaned.ends_with("/merges")
}

fn check_git(
    args: &[String],
    cwd: &str,
    current_branch: &impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut effective_cwd = cwd.to_owned();
    let mut i = 0;
    let mut subcommand_idx = None;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "-C" {
            if let Some(dir) = args.get(i + 1) {
                effective_cwd = resolve_cwd(&effective_cwd, dir);
            }
            i += 2;
            continue;
        }
        if let Some(dir) = arg.strip_prefix("-C") {
            if !dir.is_empty() {
                effective_cwd = resolve_cwd(&effective_cwd, dir);
            }
            i += 1;
            continue;
        }
        if matches!(
            arg,
            "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--super-prefix" | "--config-env"
        ) {
            i += 2;
            continue;
        }
        if arg.starts_with('-') {
            i += 1;
            continue;
        }
        subcommand_idx = Some(i);
        break;
    }

    let idx = subcommand_idx?;
    if !args[idx].eq_ignore_ascii_case("push") {
        return None;
    }

    let push_args = &args[idx + 1..];
    let mut positional: Vec<&str> = Vec::new();
    let mut has_repo_flag = false;
    let mut end_of_flags = false;
    let mut j = 0;

    while j < push_args.len() {
        let arg = push_args[j].as_str();
        if !end_of_flags {
            if arg == "--" {
                end_of_flags = true;
                j += 1;
                continue;
            }
            if matches!(arg, "--all" | "--branches" | "--mirror") {
                return Some(format!(
                    "`git push {arg}` est interdit : il peut pousser sur `main`"
                ));
            }
            if arg == "--repo" {
                has_repo_flag = true;
                j += 2;
                continue;
            }
            if arg.starts_with("--repo=") {
                has_repo_flag = true;
                j += 1;
                continue;
            }
            if matches!(arg, "-o" | "--push-option" | "--receive-pack" | "--exec") {
                j += 2;
                continue;
            }
            if arg.starts_with('-') {
                j += 1;
                continue;
            }
        }
        positional.push(arg);
        j += 1;
    }

    let refspecs: &[&str] = if has_repo_flag {
        &positional
    } else if positional.len() >= 2 {
        &positional[1..]
    } else {
        &[]
    };

    if refspecs.is_empty() {
        if current_branch(&effective_cwd).as_deref() == Some("main") {
            return Some(
                "`git push` depuis la branche `main` est interdit : pousser sur une branche \
                 dédiée"
                    .to_owned(),
            );
        }
        return None;
    }

    for spec in refspecs {
        if refspec_targets_main(spec, &effective_cwd, current_branch) {
            return Some(format!(
                "`git push` ciblant `main` (`{spec}`) est interdit : seul l'utilisateur \
                 fusionne sur `main`"
            ));
        }
    }
    None
}

fn resolve_cwd(base: &str, dir: &str) -> String {
    let dir_path = Path::new(dir);
    if dir_path.is_absolute() {
        dir.to_owned()
    } else {
        Path::new(base)
            .join(dir_path)
            .to_string_lossy()
            .into_owned()
    }
}

fn refspec_targets_main(
    spec: &str,
    cwd: &str,
    current_branch: &impl Fn(&str) -> Option<String>,
) -> bool {
    let spec = spec.strip_prefix('+').unwrap_or(spec);
    if let Some((_, dst)) = spec.split_once(':') {
        return dst == "main" || dst == "refs/heads/main";
    }
    if spec == "main" || spec == "refs/heads/main" {
        return true;
    }
    if spec == "HEAD" {
        return current_branch(cwd).as_deref() == Some("main");
    }
    false
}

fn check_redirection_to_adr(segment: &[String], effective_cwd: &str) -> Option<String> {
    for (idx, token) in segment.iter().enumerate() {
        if matches!(token.as_str(), ">" | ">>" | "&>" | "&>>") {
            if let Some(target) = segment.get(idx + 1) {
                if path_targets_docs_adr(effective_cwd, target) {
                    return Some(
                        "redirection interdite sous `docs/adr/` : les décisions vont dans \
                         `docs/DECISIONS.md`"
                            .to_owned(),
                    );
                }
            }
        }
    }
    None
}

fn is_write_command(exe: &str) -> bool {
    matches!(
        exe,
        "mkdir"
            | "md"
            | "new-item"
            | "ni"
            | "set-content"
            | "sc"
            | "add-content"
            | "ac"
            | "out-file"
            | "touch"
            | "cp"
            | "copy"
            | "copy-item"
            | "cpi"
            | "mv"
            | "move"
            | "move-item"
            | "mi"
            | "tee"
            | "tee-object"
            | "install"
            | "dd"
    )
}

fn check_write_to_adr(args: &[String], effective_cwd: &str) -> Option<String> {
    for arg in args {
        let (has_eq, candidate) = match arg.split_once('=') {
            Some((_, rhs)) => (true, rhs),
            None => (false, arg.as_str()),
        };
        if !has_eq && candidate.starts_with('-') {
            continue;
        }
        if path_targets_docs_adr(effective_cwd, candidate) {
            return Some(WRITE_TO_ADR_DENIED.to_owned());
        }
    }
    None
}

fn path_targets_docs_adr(effective_cwd: &str, raw: &str) -> bool {
    targets_docs_adr(raw) || targets_docs_adr(&resolve_cwd(effective_cwd, raw))
}

fn targets_docs_adr(raw: &str) -> bool {
    let normalized = raw.replace('\\', "/").to_ascii_lowercase();
    let mut parts: Vec<&str> = Vec::new();
    for segment in normalized.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if parts
                    .last()
                    .is_some_and(|last| *last != ".." && !last.ends_with(':'))
                {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    parts.windows(2).any(|pair| pair == ["docs", "adr"])
}

fn git_current_branch(dir: &str) -> Option<String> {
    let output = Command::new("git")
        .args(["-C", dir, "symbolic-ref", "--short", "HEAD"])
        .output()
        .ok()?;
    if output.status.success() {
        let branch = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !branch.is_empty() {
            return Some(branch);
        }
    }
    let output = Command::new("git")
        .args(["-C", dir, "rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let branch = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!branch.is_empty() && branch != "HEAD").then_some(branch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_cmd(cmd: &str, branch: Option<&str>) -> Decision {
        let payload = json!({
            "cwd": "/repo",
            "toolCall": {
                "name": "run_command",
                "args": { "CommandLine": cmd }
            }
        });
        evaluate_decision(&payload, |_| branch.map(str::to_owned))
    }

    fn file_tool(name: &str, path: &str) -> Decision {
        let payload = json!({
            "cwd": "/repo",
            "toolCall": {
                "name": name,
                "args": { "Path": path }
            }
        });
        evaluate_decision(&payload, |_| None)
    }

    #[test]
    fn denies_gh_pr_merge_and_gh_api_merge() {
        for cmd in [
            "gh pr merge",
            "gh pr merge 42 --squash",
            "gh -R owner/repo pr merge 12",
            "gh --repo=owner/repo pr merge",
            "echo ok && gh pr merge 1",
            "gh api repos/owner/repo/pulls/1/merge -X PUT",
            "gh api -X PUT /repos/o/r/pulls/9/merge?sha=abc",
            "gh api repos/o/r/merges -X POST",
        ] {
            assert!(
                matches!(run_cmd(cmd, Some("feat/x")), Decision::Deny(_)),
                "devait bloquer : {cmd}"
            );
        }
    }

    #[test]
    fn allows_safe_gh_commands() {
        for cmd in [
            "gh pr create --title \"fix\"",
            "gh pr list",
            "gh api repos/o/r/issues/1/comments -f body=\"ready\"",
        ] {
            assert_eq!(run_cmd(cmd, Some("main")), Decision::Allow, "{cmd}");
        }
    }

    #[test]
    fn allows_gh_reads_issue_mentions_and_chained_git_merge_ff_only() {
        for cmd in [
            "gh pr view 123 --json state,mergedAt,mergeStateStatus",
            "gh pr list --search merge",
            r#"gh issue create --title "fix: merge garde" --body "mentionne gh pr merge sans l'exécuter""#,
            "gh issue create --title merge --body merge",
            "git fetch origin && git merge --ff-only origin/main && gh pr view 123 --json state,mergedAt,mergeStateStatus",
        ] {
            assert_eq!(run_cmd(cmd, Some("feat/x")), Decision::Allow, "{cmd}");
        }
    }

    #[test]
    fn denies_merge_writes_with_interleaved_flags_and_separators() {
        for cmd in [
            "gh pr --repo owner/repo merge 123",
            "gh pr -R owner/repo --squash merge 123",
            "echo ok; gh pr merge 123",
            "echo ok || gh pr merge 123",
            "(gh pr merge 123)",
            "& gh pr merge 123",
            "gh api --method PUT repos/o/r/pulls/1/merge",
            "gh api graphql -f query='mutation { mergePullRequest(input: {}) }'",
        ] {
            assert!(
                matches!(run_cmd(cmd, Some("feat/x")), Decision::Deny(_)),
                "devait bloquer : {cmd}"
            );
        }
    }

    #[test]
    fn denies_git_push_to_main_explicit_and_implicit() {
        for (cmd, branch) in [
            ("git push origin main", Some("feat/x")),
            ("git push origin HEAD:main", Some("feat/x")),
            ("git push origin HEAD:refs/heads/main", Some("feat/x")),
            ("git push --force-with-lease origin main", Some("feat/x")),
            ("git push origin +HEAD:main", Some("feat/x")),
            ("git push origin :main", Some("feat/x")),
            ("git push --all", Some("feat/x")),
            ("git push --branches", Some("feat/x")),
            ("git push --branches origin", Some("feat/x")),
            ("git push --mirror origin", Some("feat/x")),
            ("git push", Some("main")),
            ("git push origin", Some("main")),
            ("git push -u origin", Some("main")),
            ("git push origin HEAD", Some("main")),
            ("git -C sub push", Some("main")),
        ] {
            assert!(
                matches!(run_cmd(cmd, branch), Decision::Deny(_)),
                "devait bloquer : {cmd} (branch={branch:?})"
            );
        }
    }

    #[test]
    fn allows_safe_git_push() {
        for (cmd, branch) in [
            ("git push origin feature-branch", Some("main")),
            ("git push origin HEAD:feature", Some("main")),
            ("git push", Some("feat/lint")),
            ("git push -u origin", Some("feat/lint")),
            ("git commit -m \"push the fix\"", Some("main")),
        ] {
            assert_eq!(run_cmd(cmd, branch), Decision::Allow, "{cmd}");
        }
    }

    #[test]
    fn denies_writes_under_docs_adr() {
        for (tool, path) in [
            ("write_file", "docs/adr/001.md"),
            ("edit_file", r"C:\repo\docs\adr\001.md"),
            ("write_file", "./docs/adr/002-choice.md"),
            ("write_file", "docs/./adr/001.md"),
            ("write_file", "docs//adr/001.md"),
            ("write_file", "docs/x/../adr/001.md"),
            ("edit_file", r"C:\repo\docs\x\..\adr\001.md"),
        ] {
            assert!(
                matches!(file_tool(tool, path), Decision::Deny(_)),
                "devait bloquer {tool} {path}"
            );
        }
        for safe_path in [
            "docs/DECISIONS.md",
            "docs/adr/../DECISIONS.md",
            "docs/adr-notes/001.md",
        ] {
            assert_eq!(
                file_tool("write_file", safe_path),
                Decision::Allow,
                "{safe_path}"
            );
        }

        for cmd in [
            "echo test > docs/adr/001.md",
            "echo test >>docs/adr/001.md",
            "echo test > docs/./adr/001.md",
            "echo test > docs/x/../adr/001.md",
            "mkdir -p docs/adr",
            r"New-Item docs\adr\001.md",
            "Set-Content -Path docs/adr/001.md -Value x",
            "touch docs/adr/001.md",
            "tee docs/adr/001.md",
            "cd docs && echo x > adr/001.md",
            "Set-Location docs; New-Item adr/001.md",
            "Set-Location -Path docs; Set-Content -Path adr/001.md -Value x",
            "cd docs/adr && touch 001.md",
        ] {
            assert!(
                matches!(run_cmd(cmd, Some("feat/x")), Decision::Deny(_)),
                "devait bloquer : {cmd}"
            );
        }
        for safe_cmd in [
            "cat docs/DECISIONS.md",
            "cd docs && echo x > DECISIONS.md",
            "cd docs/adr && echo x > ../DECISIONS.md",
        ] {
            assert_eq!(
                run_cmd(safe_cmd, Some("feat/x")),
                Decision::Allow,
                "{safe_cmd}"
            );
        }
    }

    #[test]
    fn denies_forbidden_commands_inside_subshells_and_after_cd() {
        for cmd in [
            r#"bash -c "git push origin main""#,
            r#"sh -lc "gh pr merge 1""#,
            r#"cmd /c "git push origin main""#,
            r#"powershell -NoProfile -Command "gh pr merge""#,
            r#"powershell -Command gh pr merge 42"#,
            r#"pwsh -c "echo x > docs/adr/001.md""#,
            r#"bash -c "cd docs && echo x > adr/001.md""#,
        ] {
            assert!(
                matches!(run_cmd(cmd, Some("feat/x")), Decision::Deny(_)),
                "devait bloquer : {cmd}"
            );
        }
        for safe_cmd in [
            r#"bash -c "git push origin feat/lint""#,
            r#"powershell -NoProfile -Command "git status""#,
        ] {
            assert_eq!(
                run_cmd(safe_cmd, Some("feat/x")),
                Decision::Allow,
                "{safe_cmd}"
            );
        }

        let payload = json!({
            "cwd": "/repo",
            "toolCall": {
                "name": "run_command",
                "args": { "CommandLine": "cd main-worktree && git push" }
            }
        });
        let decision = evaluate_decision(&payload, |dir| {
            let normalized = dir.replace('\\', "/");
            (normalized == "/repo/main-worktree").then(|| "main".to_owned())
        });
        assert!(matches!(decision, Decision::Deny(_)));
    }

    #[test]
    fn empty_cwd_falls_back_to_workspace_paths() {
        use std::cell::RefCell;

        let payload = json!({
            "cwd": "   ",
            "workspacePaths": ["/ws/main", "/ws/other"],
            "toolCall": {
                "name": "run_command",
                "args": { "CommandLine": "git push" }
            }
        });
        let seen_dir = RefCell::new(None);
        let decision = evaluate_decision(&payload, |dir| {
            *seen_dir.borrow_mut() = Some(dir.to_owned());
            (dir == "/ws/main").then(|| "main".to_owned())
        });
        assert_eq!(seen_dir.into_inner().as_deref(), Some("/ws/main"));
        assert!(matches!(decision, Decision::Deny(_)));

        let payload_blank_first = json!({
            "cwd": "",
            "workspacePaths": ["  ", "/ws/second"],
            "toolCall": {
                "name": "run_command",
                "args": { "CommandLine": "git push" }
            }
        });
        let seen_dir = RefCell::new(None);
        let decision = evaluate_decision(&payload_blank_first, |dir| {
            *seen_dir.borrow_mut() = Some(dir.to_owned());
            Some("feat/x".to_owned())
        });
        assert_eq!(seen_dir.into_inner().as_deref(), Some("/ws/second"));
        assert_eq!(decision, Decision::Allow);

        let payload_none = json!({
            "cwd": "",
            "workspacePaths": [],
            "toolCall": {
                "name": "run_command",
                "args": { "CommandLine": "git push" }
            }
        });
        let seen_dir = RefCell::new(None);
        let _ = evaluate_decision(&payload_none, |dir| {
            *seen_dir.borrow_mut() = Some(dir.to_owned());
            Some("feat/x".to_owned())
        });
        assert_eq!(seen_dir.into_inner().as_deref(), Some("."));
    }
}
