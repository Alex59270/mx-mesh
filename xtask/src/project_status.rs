//! `project-status [--input <fichier>]` : calcule la colonne du GitHub Project et les issues
//! liées à partir d'un JSON d'entrée (fichier ou `stdin`). Sortie JSON sur une ligne, code 0 ;
//! code 2 si l'entrée est illisible ou invalide.

use std::collections::BTreeSet;
use std::io::{self, Read};
use std::process::ExitCode;

use serde_json::{json, Map, Value};

use crate::review::{self, Comment};

const REQUIRED_CI_CHECKS: [&str; 2] = ["check (ubuntu-latest)", "check (windows-latest)"];
const FAILING_CONCLUSIONS: [&str; 3] = ["failure", "timed_out", "cancelled"];
const CLOSING_KEYWORDS: [&str; 3] = ["closes", "fixes", "resolves"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    ACadrer,
    Pret,
    Bloque,
    EnCours,
    EnRelecture,
    PretAFusionner,
    Fait,
}

impl Column {
    #[must_use]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ACadrer => "À cadrer",
            Self::Pret => "Prêt",
            Self::Bloque => "Bloqué",
            Self::EnCours => "En cours",
            Self::EnRelecture => "En relecture",
            Self::PretAFusionner => "Prêt à fusionner",
            Self::Fait => "Fait",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IssueState {
    Open,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrState {
    Open,
    Closed,
    Merged,
}

struct CiCheck {
    name: String,
    conclusion: Option<String>,
}

struct PrInput {
    state: PrState,
    merged: bool,
    is_draft: bool,
    head_sha: Option<String>,
    body: String,
    comments: Vec<Comment>,
    ci_checks: Vec<CiCheck>,
}

impl PrInput {
    fn is_open(&self) -> bool {
        !self.merged && self.state == PrState::Open
    }
}

struct IssueInput {
    state: IssueState,
    labels: Vec<String>,
    assignees: Vec<String>,
    linked_pr: Option<PrInput>,
}

struct Evaluation {
    status: Column,
    linked_issues: Vec<u64>,
}

fn require_object<'a>(value: &'a Value, context: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{context} doit être un objet JSON"))
}

fn require_str<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<&'a str, String> {
    map.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{context} : champ chaîne `{key}` requis"))
}

fn optional_bool(map: &Map<String, Value>, key: &str, context: &str) -> Result<bool, String> {
    match map.get(key) {
        None => Ok(false),
        Some(value) => value
            .as_bool()
            .ok_or_else(|| format!("{context} : `{key}` doit être un booléen")),
    }
}

fn optional_nullable_str(
    map: &Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<Option<String>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("{context} : `{key}` doit être une chaîne ou null")),
    }
}

fn optional_string_list(
    map: &Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<Vec<String>, String> {
    let Some(value) = map.get(key) else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| format!("{context} : `{key}` doit être un tableau de chaînes"))?;
    items
        .iter()
        .map(|item| {
            item.as_str().map(str::to_owned).ok_or_else(|| {
                format!("{context} : chaque élément de `{key}` doit être une chaîne")
            })
        })
        .collect()
}

fn parse_comments(map: &Map<String, Value>, context: &str) -> Result<Vec<Comment>, String> {
    let Some(value) = map.get("comments") else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| format!("{context} : `comments` doit être un tableau"))?;
    items
        .iter()
        .map(|item| {
            let obj = require_object(item, "commentaire")?;
            let body = optional_nullable_str(obj, "body", "commentaire")?.unwrap_or_default();
            let association = optional_nullable_str(obj, "author_association", "commentaire")?
                .unwrap_or_default();
            Ok(Comment { body, association })
        })
        .collect()
}

fn parse_ci_checks(map: &Map<String, Value>, context: &str) -> Result<Vec<CiCheck>, String> {
    let Some(value) = map.get("ci_checks") else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| format!("{context} : `ci_checks` doit être un tableau"))?;
    items
        .iter()
        .map(|item| {
            let obj = require_object(item, "check CI")?;
            let name = require_str(obj, "name", "check CI")?.to_owned();
            let conclusion = optional_nullable_str(obj, "conclusion", "check CI")?;
            Ok(CiCheck { name, conclusion })
        })
        .collect()
}

fn parse_pr_state(raw: &str) -> Result<PrState, String> {
    if raw.eq_ignore_ascii_case("open") {
        Ok(PrState::Open)
    } else if raw.eq_ignore_ascii_case("closed") {
        Ok(PrState::Closed)
    } else if raw.eq_ignore_ascii_case("merged") {
        Ok(PrState::Merged)
    } else {
        Err(format!("état de PR inconnu : « {raw} »"))
    }
}

fn parse_pr(map: &Map<String, Value>) -> Result<PrInput, String> {
    let state = parse_pr_state(require_str(map, "state", "pr")?)?;
    let merged = optional_bool(map, "merged", "pr")?;
    let is_draft = optional_bool(map, "is_draft", "pr")?;
    let head_sha = optional_nullable_str(map, "head_sha", "pr")?;
    if let Some(sha) = &head_sha {
        if !review::is_sha(sha) {
            return Err(format!("pr : `head_sha` invalide : « {sha} »"));
        }
    }
    let body = optional_nullable_str(map, "body", "pr")?.unwrap_or_default();
    let comments = parse_comments(map, "pr")?;
    let ci_checks = parse_ci_checks(map, "pr")?;
    Ok(PrInput {
        state,
        merged,
        is_draft,
        head_sha,
        body,
        comments,
        ci_checks,
    })
}

fn parse_issue_state(raw: &str) -> Result<IssueState, String> {
    if raw.eq_ignore_ascii_case("open") {
        Ok(IssueState::Open)
    } else if raw.eq_ignore_ascii_case("closed") {
        Ok(IssueState::Closed)
    } else {
        Err(format!("état d'issue inconnu : « {raw} »"))
    }
}

fn parse_issue(map: &Map<String, Value>) -> Result<IssueInput, String> {
    let state = parse_issue_state(require_str(map, "state", "issue")?)?;
    let labels = optional_string_list(map, "labels", "issue")?;
    let assignees = optional_string_list(map, "assignees", "issue")?;
    let linked_pr = match map.get("linked_pr") {
        None | Some(Value::Null) => None,
        Some(value) => Some(parse_pr(require_object(value, "issue.linked_pr")?)?),
    };
    Ok(IssueInput {
        state,
        labels,
        assignees,
        linked_pr,
    })
}

fn has_label(labels: &[String], wanted: &str) -> bool {
    labels
        .iter()
        .any(|label| label.eq_ignore_ascii_case(wanted))
}

fn has_failing_ci_check(checks: &[CiCheck]) -> bool {
    checks.iter().any(|check| {
        check.conclusion.as_deref().is_some_and(|conclusion| {
            FAILING_CONCLUSIONS
                .iter()
                .any(|failed| conclusion.eq_ignore_ascii_case(failed))
        })
    })
}

fn required_checks_green(checks: &[CiCheck]) -> bool {
    !has_failing_ci_check(checks)
        && REQUIRED_CI_CHECKS.iter().all(|required| {
            checks.iter().any(|check| {
                check.name == *required
                    && check
                        .conclusion
                        .as_deref()
                        .is_some_and(|conclusion| conclusion.eq_ignore_ascii_case("success"))
            })
        })
}

fn evaluate_pr(pr: &PrInput) -> Column {
    if !pr.is_open() {
        return Column::Fait;
    }
    if pr.is_draft {
        return Column::EnCours;
    }
    let review_approved = pr
        .head_sha
        .as_deref()
        .is_some_and(|sha| review::approved(sha, &pr.comments));
    if review_approved && required_checks_green(&pr.ci_checks) {
        return Column::PretAFusionner;
    }
    if has_failing_ci_check(&pr.ci_checks) {
        return Column::EnCours;
    }
    Column::EnRelecture
}

fn evaluate_issue(issue: &IssueInput) -> Column {
    if issue.state == IssueState::Closed {
        return Column::Fait;
    }
    if let Some(pr) = issue.linked_pr.as_ref().filter(|pr| pr.is_open()) {
        return evaluate_pr(pr);
    }
    if has_label(&issue.labels, "blocked") {
        return Column::Bloque;
    }
    if has_label(&issue.labels, "needs-triage")
        || has_label(&issue.labels, "needs-info")
        || has_label(&issue.labels, "ready-for-human")
    {
        return Column::ACadrer;
    }
    if !issue.assignees.is_empty() {
        return Column::EnCours;
    }
    if has_label(&issue.labels, "ready-for-agent") {
        return Column::Pret;
    }
    Column::EnCours
}

fn strip_ascii_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let len = prefix.len();
    if text.len() >= len && text.is_char_boundary(len) && text[..len].eq_ignore_ascii_case(prefix) {
        Some(&text[len..])
    } else {
        None
    }
}

fn extract_linked_issues(body: &str) -> Vec<u64> {
    let mut found = BTreeSet::new();
    for (idx, _) in body.char_indices() {
        let prev = body[..idx].chars().next_back();
        if prev.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let slice = &body[idx..];
        let Some(rest) = CLOSING_KEYWORDS
            .iter()
            .find_map(|keyword| strip_ascii_prefix_ci(slice, keyword))
        else {
            continue;
        };
        let rest = rest.strip_prefix(':').unwrap_or(rest);
        let after_ws = rest.trim_start_matches([' ', '\t']);
        if after_ws.len() == rest.len() {
            continue;
        }
        let Some(after_hash) = after_ws.strip_prefix('#') else {
            continue;
        };
        let digits_len = after_hash.bytes().take_while(u8::is_ascii_digit).count();
        if digits_len == 0 {
            continue;
        }
        let trailing = after_hash[digits_len..].chars().next();
        if trailing.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        if let Ok(number) = after_hash[..digits_len].parse::<u64>() {
            if number > 0 {
                found.insert(number);
            }
        }
    }
    found.into_iter().collect()
}

fn evaluate_json(text: &str) -> Result<Evaluation, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let map = require_object(&value, "entrée")?;
    let kind = require_str(map, "kind", "entrée")?;
    match kind {
        "issue" => {
            let issue = parse_issue(map)?;
            Ok(Evaluation {
                status: evaluate_issue(&issue),
                linked_issues: Vec::new(),
            })
        }
        "pr" => {
            let pr = parse_pr(map)?;
            Ok(Evaluation {
                status: evaluate_pr(&pr),
                linked_issues: extract_linked_issues(&pr.body),
            })
        }
        other => Err(format!("type d'élément inconnu : « {other} »")),
    }
}

pub(crate) fn run(input_path: Option<&str>) -> ExitCode {
    let raw = match input_path {
        Some(path) => std::fs::read_to_string(path).map_err(|error| format!("{path} : {error}")),
        None => {
            let mut buffer = String::new();
            io::stdin()
                .read_to_string(&mut buffer)
                .map(|_| buffer)
                .map_err(|error| format!("stdin : {error}"))
        }
    };
    match raw.and_then(|text| evaluate_json(&text)) {
        Ok(evaluation) => {
            println!(
                "{}",
                json!({
                    "status": evaluation.status.as_str(),
                    "linked_issues": evaluation.linked_issues,
                })
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("project-status : {error}");
            ExitCode::from(2)
        }
    }
}
