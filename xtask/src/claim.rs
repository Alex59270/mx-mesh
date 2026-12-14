//! `claim <n>` : refuse de prendre une issue déjà assignée à quelqu'un d'autre, citée par une PR
//! ouverte (`Closes #n`, `Fixes #n`, `Resolves #n`, `Refs #n`), bloquée ou fermée ; sinon
//! l'assigne à `@me` via `gh`.

use std::collections::BTreeSet;
use std::process::{Command, ExitCode};

use serde_json::{Map, Value};

const REFERENCE_KEYWORDS: [&str; 11] = [
    "closes", "closed", "close", "fixes", "fixed", "fix", "resolves", "resolved", "resolve",
    "refs", "ref",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IssueState {
    Open,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PrState {
    Open,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IssueSnapshot {
    pub(crate) state: IssueState,
    pub(crate) is_pull_request: bool,
    pub(crate) assignees: Vec<String>,
    pub(crate) open_blockers: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PullRequestSnapshot {
    pub(crate) number: u64,
    pub(crate) state: PrState,
    pub(crate) title: String,
    pub(crate) body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    IsPullRequest,
    Closed,
    OpenBlockers(u64),
    AssignedToOthers(Vec<String>),
    OpenPullRequests(Vec<u64>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClaimReport {
    Assigned { issue: u64, viewer: String },
    AlreadyAssignedToSelf { issue: u64, viewer: String },
    Refused { issue: u64, reasons: Vec<Refusal> },
}

pub(crate) trait ClaimBackend {
    fn current_user(&mut self) -> Result<String, String>;
    fn fetch_issue(&mut self, issue: u64) -> Result<IssueSnapshot, String>;
    fn fetch_open_pull_requests(&mut self) -> Result<Vec<PullRequestSnapshot>, String>;
    fn assign_self(&mut self, issue: u64) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClaimOutcome {
    Assign,
    AlreadyMine,
    Refuse(Vec<Refusal>),
}

fn strip_ascii_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let len = prefix.len();
    if text.len() >= len && text.is_char_boundary(len) && text[..len].eq_ignore_ascii_case(prefix) {
        Some(&text[len..])
    } else {
        None
    }
}

#[must_use]
pub(crate) fn references_issue(text: &str, target: u64) -> bool {
    for (idx, _) in text.char_indices() {
        let prev = text[..idx].chars().next_back();
        if prev.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let slice = &text[idx..];
        let Some(rest) = REFERENCE_KEYWORDS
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
        if after_hash[..digits_len].parse::<u64>() == Ok(target) {
            return true;
        }
    }
    false
}

#[must_use]
pub(crate) fn format_refusal(issue: u64, reasons: &[Refusal]) -> String {
    let details: Vec<String> = reasons
        .iter()
        .map(|reason| match reason {
            Refusal::IsPullRequest => "c'est une pull request, pas une issue".to_owned(),
            Refusal::Closed => "l'issue est fermée".to_owned(),
            Refusal::OpenBlockers(1) => "1 bloqueur ouvert".to_owned(),
            Refusal::OpenBlockers(count) => format!("{count} bloqueurs ouverts"),
            Refusal::AssignedToOthers(others) => format!("déjà assignée à {}", others.join(", ")),
            Refusal::OpenPullRequests(prs) => {
                let list: Vec<String> = prs.iter().map(|n| format!("#{n}")).collect();
                if list.len() == 1 {
                    format!("PR ouverte la citant : {}", list[0])
                } else {
                    format!("PR ouvertes la citant : {}", list.join(", "))
                }
            }
        })
        .collect();
    format!("claim : refus sur #{issue} ({})", details.join(" ; "))
}

#[must_use]
pub(crate) fn decide(
    issue_number: u64,
    viewer: &str,
    issue: &IssueSnapshot,
    prs: &[PullRequestSnapshot],
) -> ClaimOutcome {
    let mut refusals = Vec::new();
    if issue.is_pull_request {
        refusals.push(Refusal::IsPullRequest);
    }
    if issue.state != IssueState::Open {
        refusals.push(Refusal::Closed);
    }
    if issue.open_blockers > 0 {
        refusals.push(Refusal::OpenBlockers(issue.open_blockers));
    }
    let others: Vec<String> = issue
        .assignees
        .iter()
        .filter(|assignee| !assignee.eq_ignore_ascii_case(viewer))
        .cloned()
        .collect();
    if !others.is_empty() {
        refusals.push(Refusal::AssignedToOthers(others));
    }
    let matching_prs: Vec<u64> = prs
        .iter()
        .filter(|pr| {
            pr.state == PrState::Open
                && (references_issue(&pr.body, issue_number)
                    || references_issue(&pr.title, issue_number))
        })
        .map(|pr| pr.number)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !matching_prs.is_empty() {
        refusals.push(Refusal::OpenPullRequests(matching_prs));
    }
    if !refusals.is_empty() {
        return ClaimOutcome::Refuse(refusals);
    }
    if issue
        .assignees
        .iter()
        .any(|assignee| assignee.eq_ignore_ascii_case(viewer))
    {
        ClaimOutcome::AlreadyMine
    } else {
        ClaimOutcome::Assign
    }
}

pub(crate) fn claim_with(
    issue: u64,
    backend: &mut impl ClaimBackend,
) -> Result<ClaimReport, String> {
    let viewer = backend.current_user()?;
    let snapshot = backend.fetch_issue(issue)?;
    let prs = backend.fetch_open_pull_requests()?;
    match decide(issue, &viewer, &snapshot, &prs) {
        ClaimOutcome::Assign => {
            backend.assign_self(issue)?;
            Ok(ClaimReport::Assigned { issue, viewer })
        }
        ClaimOutcome::AlreadyMine => Ok(ClaimReport::AlreadyAssignedToSelf { issue, viewer }),
        ClaimOutcome::Refuse(reasons) => Ok(ClaimReport::Refused { issue, reasons }),
    }
}

fn require_object<'a>(value: &'a Value, context: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{context} doit être un objet JSON"))
}

fn parse_viewer(text: &str) -> Result<String, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| format!("user : {error}"))?;
    let map = require_object(&value, "user")?;
    let login = map
        .get("login")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|login| !login.is_empty())
        .ok_or_else(|| "user : champ `login` absent ou vide".to_owned())?;
    Ok(login.to_owned())
}

fn parse_issue_state(raw: &str) -> Result<IssueState, String> {
    if raw.eq_ignore_ascii_case("open") {
        Ok(IssueState::Open)
    } else if raw.eq_ignore_ascii_case("closed") {
        Ok(IssueState::Closed)
    } else {
        Err(format!("issue : état inconnu « {raw} »"))
    }
}

fn parse_pr_state(raw: &str) -> Result<PrState, String> {
    if raw.eq_ignore_ascii_case("open") {
        Ok(PrState::Open)
    } else if raw.eq_ignore_ascii_case("closed") || raw.eq_ignore_ascii_case("merged") {
        Ok(PrState::Closed)
    } else {
        Err(format!("pr : état inconnu « {raw} »"))
    }
}

fn parse_issue(text: &str) -> Result<IssueSnapshot, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| format!("issue : {error}"))?;
    let map = require_object(&value, "issue")?;
    let state_raw = map
        .get("state")
        .and_then(Value::as_str)
        .ok_or_else(|| "issue : champ `state` requis".to_owned())?;
    let state = parse_issue_state(state_raw)?;
    let is_pull_request = map.get("pull_request").is_some_and(|v| !v.is_null());
    let assignees = match map.get("assignees") {
        None | Some(Value::Null) => Vec::new(),
        Some(value) => value
            .as_array()
            .ok_or_else(|| "issue : `assignees` doit être un tableau".to_owned())?
            .iter()
            .map(|item| {
                let obj = require_object(item, "assigné")?;
                obj.get("login")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| "assigné : champ `login` requis".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?,
    };
    let open_blockers = match map.get("issue_dependencies_summary") {
        None | Some(Value::Null) => 0,
        Some(value) => {
            let summary = require_object(value, "issue_dependencies_summary")?;
            match summary.get("blocked_by") {
                None | Some(Value::Null) => 0,
                Some(count) => count.as_u64().ok_or_else(|| {
                    "issue_dependencies_summary.blocked_by doit être un entier".to_owned()
                })?,
            }
        }
    };
    Ok(IssueSnapshot {
        state,
        is_pull_request,
        assignees,
        open_blockers,
    })
}

fn parse_open_prs(text: &str) -> Result<Vec<PullRequestSnapshot>, String> {
    let mut prs = Vec::new();
    for page in serde_json::Deserializer::from_str(text).into_iter::<Value>() {
        let page = page.map_err(|error| format!("pulls : {error}"))?;
        let items = page
            .as_array()
            .ok_or_else(|| "pulls : tableau JSON attendu".to_owned())?;
        for item in items {
            let map = require_object(item, "pr")?;
            let number = map
                .get("number")
                .and_then(Value::as_u64)
                .ok_or_else(|| "pr : champ entier `number` requis".to_owned())?;
            let state_raw = map
                .get("state")
                .and_then(Value::as_str)
                .ok_or_else(|| "pr : champ `state` requis".to_owned())?;
            let state = parse_pr_state(state_raw)?;
            let title = match map.get("title") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(text)) => text.clone(),
                Some(_) => return Err("pr : `title` doit être une chaîne".to_owned()),
            };
            let body = match map.get("body") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(text)) => text.clone(),
                Some(_) => return Err("pr : `body` doit être une chaîne ou null".to_owned()),
            };
            prs.push(PullRequestSnapshot {
                number,
                state,
                title,
                body,
            });
        }
    }
    Ok(prs)
}

struct GhCli;

impl GhCli {
    fn invoke(args: &[&str]) -> Result<String, String> {
        let output = Command::new("gh")
            .args(args)
            .output()
            .map_err(|error| format!("lancement de gh : {error}"))?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "gh {} : {}",
                args.join(" "),
                detail.lines().next().unwrap_or("échec")
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl ClaimBackend for GhCli {
    fn current_user(&mut self) -> Result<String, String> {
        let raw = Self::invoke(&["api", "user"])?;
        parse_viewer(&raw)
    }

    fn fetch_issue(&mut self, issue: u64) -> Result<IssueSnapshot, String> {
        let endpoint = format!("repos/{{owner}}/{{repo}}/issues/{issue}");
        let raw = Self::invoke(&["api", &endpoint])?;
        parse_issue(&raw)
    }

    fn fetch_open_pull_requests(&mut self) -> Result<Vec<PullRequestSnapshot>, String> {
        let raw = Self::invoke(&[
            "api",
            "--paginate",
            "repos/{owner}/{repo}/pulls?state=open&per_page=100",
        ])?;
        parse_open_prs(&raw)
    }

    fn assign_self(&mut self, issue: u64) -> Result<(), String> {
        let number = issue.to_string();
        Self::invoke(&["issue", "edit", &number, "--add-assignee", "@me"])?;
        Ok(())
    }
}

pub(crate) fn run(issue: u64) -> ExitCode {
    match claim_with(issue, &mut GhCli) {
        Ok(ClaimReport::Assigned { issue, viewer }) => {
            println!("claim : #{issue} assignée à {viewer}");
            ExitCode::SUCCESS
        }
        Ok(ClaimReport::AlreadyAssignedToSelf { issue, viewer }) => {
            println!("claim : #{issue} déjà assignée à {viewer}");
            ExitCode::SUCCESS
        }
        Ok(ClaimReport::Refused { issue, reasons }) => {
            eprintln!("{}", format_refusal(issue, &reasons));
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("claim : {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeBackend {
        viewer: String,
        issue: IssueSnapshot,
        prs: Vec<PullRequestSnapshot>,
        assigned: Vec<u64>,
    }

    impl FakeBackend {
        fn free_issue() -> Self {
            Self {
                viewer: "Alex59270".to_owned(),
                issue: IssueSnapshot {
                    state: IssueState::Open,
                    is_pull_request: false,
                    assignees: Vec::new(),
                    open_blockers: 0,
                },
                prs: Vec::new(),
                assigned: Vec::new(),
            }
        }
    }

    impl ClaimBackend for FakeBackend {
        fn current_user(&mut self) -> Result<String, String> {
            Ok(self.viewer.clone())
        }

        fn fetch_issue(&mut self, _issue: u64) -> Result<IssueSnapshot, String> {
            Ok(self.issue.clone())
        }

        fn fetch_open_pull_requests(&mut self) -> Result<Vec<PullRequestSnapshot>, String> {
            Ok(self.prs.clone())
        }

        fn assign_self(&mut self, issue: u64) -> Result<(), String> {
            self.assigned.push(issue);
            Ok(())
        }
    }

    #[test]
    fn free_open_issue_is_claimed_and_assigned_to_self() {
        let mut backend = FakeBackend::free_issue();
        let report = claim_with(146, &mut backend).expect("prise acceptée");
        assert_eq!(
            report,
            ClaimReport::Assigned {
                issue: 146,
                viewer: "Alex59270".to_owned(),
            }
        );
        assert_eq!(backend.assigned, vec![146]);
    }

    #[test]
    fn issue_assigned_to_another_user_is_refused_without_assigning() {
        let mut backend = FakeBackend::free_issue();
        backend.issue.assignees = vec!["alice".to_owned()];
        let report = claim_with(146, &mut backend).expect("décision");
        assert_eq!(
            report,
            ClaimReport::Refused {
                issue: 146,
                reasons: vec![Refusal::AssignedToOthers(vec!["alice".to_owned()])],
            }
        );
        assert!(backend.assigned.is_empty());
    }

    #[test]
    fn issue_assigned_to_self_and_another_user_is_refused_without_assigning() {
        let mut backend = FakeBackend::free_issue();
        backend.issue.assignees = vec![
            "alex59270".to_owned(),
            "bob".to_owned(),
            "charlie".to_owned(),
        ];
        let report = claim_with(146, &mut backend).expect("décision");
        assert_eq!(
            report,
            ClaimReport::Refused {
                issue: 146,
                reasons: vec![Refusal::AssignedToOthers(vec![
                    "bob".to_owned(),
                    "charlie".to_owned(),
                ])],
            }
        );
        assert!(backend.assigned.is_empty());
    }

    #[test]
    fn issue_assigned_only_to_self_is_accepted_case_insensitively_without_reassigning() {
        let mut backend = FakeBackend::free_issue();
        backend.issue.assignees = vec!["alex59270".to_owned()];
        let report = claim_with(146, &mut backend).expect("déjà assignée");
        assert_eq!(
            report,
            ClaimReport::AlreadyAssignedToSelf {
                issue: 146,
                viewer: "Alex59270".to_owned(),
            }
        );
        assert!(backend.assigned.is_empty());
    }

    fn pr(number: u64, state: PrState, title: &str, body: &str) -> PullRequestSnapshot {
        PullRequestSnapshot {
            number,
            state,
            title: title.to_owned(),
            body: body.to_owned(),
        }
    }

    #[test]
    fn open_pr_citing_closes_or_refs_in_body_or_title_is_refused_without_assigning() {
        let matching_cases = [
            ("closes-body", "PR", "Closes #146\n\nDetails"),
            ("refs-body", "PR", "Refs #146"),
            ("refs-colon-ci", "PR", "REFS:   #146."),
            ("ref-tab", "PR", "(ref\t#146)"),
            ("fixes-ci", "PR", "fixes #146, other"),
            ("resolves", "PR", "Resolves: #146"),
            ("close-short", "PR", "Close #146"),
            ("title-refs", "Refs #146 : garde-fou", "body without link"),
            ("title-closes", "Closes #146", ""),
        ];
        for (case, title, body) in matching_cases {
            let mut backend = FakeBackend::free_issue();
            backend.prs = vec![pr(201, PrState::Open, title, body)];
            let report = claim_with(146, &mut backend).expect(case);
            assert_eq!(
                report,
                ClaimReport::Refused {
                    issue: 146,
                    reasons: vec![Refusal::OpenPullRequests(vec![201])],
                },
                "case {case}"
            );
            assert!(backend.assigned.is_empty(), "case {case}");
        }

        // Même si l'issue est déjà assignée à soi, une PR ouverte qui la cite bloque la prise.
        let mut backend = FakeBackend::free_issue();
        backend.issue.assignees = vec!["Alex59270".to_owned()];
        backend.prs = vec![
            pr(205, PrState::Open, "Draft", "Refs #146"),
            pr(202, PrState::Open, "Autre", "Closes #146"),
        ];
        let report = claim_with(146, &mut backend).expect("décision");
        assert_eq!(
            report,
            ClaimReport::Refused {
                issue: 146,
                reasons: vec![Refusal::OpenPullRequests(vec![202, 205])],
            }
        );
        assert!(backend.assigned.is_empty());
    }

    #[test]
    fn non_matching_pr_references_and_closed_prs_do_not_block() {
        let mut backend = FakeBackend::free_issue();
        backend.prs = vec![
            pr(
                301,
                PrState::Open,
                "Fix (#146) without keyword",
                "Closes #1460\nRefs #14\ndiscloses #146\nprefs #146\nCloses#146\nCloses\n#146\nCloses #146abc\nCloses #146_2\nSee #146\nRefs #01460",
            ),
            pr(302, PrState::Closed, "Ancienne PR", "Closes #146"),
        ];
        let report = claim_with(146, &mut backend).expect("prise acceptée");
        assert_eq!(
            report,
            ClaimReport::Assigned {
                issue: 146,
                viewer: "Alex59270".to_owned(),
            }
        );
        assert_eq!(backend.assigned, vec![146]);
    }

    #[test]
    fn issue_with_open_blockers_is_refused_without_assigning() {
        let mut backend = FakeBackend::free_issue();
        backend.issue.open_blockers = 2;
        let report = claim_with(146, &mut backend).expect("décision");
        assert_eq!(
            report,
            ClaimReport::Refused {
                issue: 146,
                reasons: vec![Refusal::OpenBlockers(2)],
            }
        );
        assert!(backend.assigned.is_empty());
    }

    #[test]
    fn closed_issue_and_pull_request_number_are_refused_without_assigning() {
        let mut closed = FakeBackend::free_issue();
        closed.issue.state = IssueState::Closed;
        let report = claim_with(146, &mut closed).expect("décision");
        assert_eq!(
            report,
            ClaimReport::Refused {
                issue: 146,
                reasons: vec![Refusal::Closed],
            }
        );
        assert!(closed.assigned.is_empty());

        let mut pull_req = FakeBackend::free_issue();
        pull_req.issue.is_pull_request = true;
        let report = claim_with(193, &mut pull_req).expect("décision");
        assert_eq!(
            report,
            ClaimReport::Refused {
                issue: 193,
                reasons: vec![Refusal::IsPullRequest],
            }
        );
        assert!(pull_req.assigned.is_empty());
    }

    #[test]
    fn multiple_refusal_reasons_are_all_reported_and_formatted_clearly() {
        let mut backend = FakeBackend::free_issue();
        backend.issue.open_blockers = 1;
        backend.issue.assignees = vec!["alice".to_owned()];
        backend.prs = vec![pr(210, PrState::Open, "WIP", "Refs #146")];
        let report = claim_with(146, &mut backend).expect("décision");
        assert_eq!(
            report,
            ClaimReport::Refused {
                issue: 146,
                reasons: vec![
                    Refusal::OpenBlockers(1),
                    Refusal::AssignedToOthers(vec!["alice".to_owned()]),
                    Refusal::OpenPullRequests(vec![210]),
                ],
            }
        );
        let ClaimReport::Refused { issue, reasons } = report else {
            panic!("refus attendu");
        };
        let message = format_refusal(issue, &reasons);
        assert!(message.contains("#146"), "{message}");
        assert!(message.contains("bloqueur"), "{message}");
        assert!(message.contains("alice"), "{message}");
        assert!(message.contains("#210"), "{message}");
        assert!(backend.assigned.is_empty());
    }

    #[test]
    fn parses_gh_api_viewer_issue_and_paginated_pull_requests_json() {
        assert_eq!(
            parse_viewer(r#"{"login":"Alex59270","id":1}"#).expect("viewer"),
            "Alex59270"
        );
        assert!(parse_viewer(r#"{"login":""}"#).is_err());
        assert!(parse_viewer("{bad").is_err());

        let issue = parse_issue(
            r#"{
                "number": 146,
                "state": "open",
                "assignees": [{"login": "alice"}, {"login": "bob"}],
                "issue_dependencies_summary": {"blocked_by": 2, "total_blocked_by": 3}
            }"#,
        )
        .expect("issue");
        assert_eq!(
            issue,
            IssueSnapshot {
                state: IssueState::Open,
                is_pull_request: false,
                assignees: vec!["alice".to_owned(), "bob".to_owned()],
                open_blockers: 2,
            }
        );

        let pr_as_issue = parse_issue(
            r#"{
                "number": 193,
                "state": "closed",
                "pull_request": {"url": "https://api.github.com/repos/o/r/pulls/193"},
                "assignees": []
            }"#,
        )
        .expect("pr as issue");
        assert_eq!(
            pr_as_issue,
            IssueSnapshot {
                state: IssueState::Closed,
                is_pull_request: true,
                assignees: Vec::new(),
                open_blockers: 0,
            }
        );

        assert!(parse_issue(r#"{"state":"draft"}"#).is_err());
        assert!(
            parse_issue(r#"{"state":"open","issue_dependencies_summary":{"blocked_by":"x"}}"#)
                .is_err()
        );

        // `gh api --paginate` concatène un tableau JSON par page.
        let paginated = r#"[
            {"number": 193, "state": "open", "title": "Fix", "body": "Closes #191"}
        ][
            {"number": 194, "state": "OPEN", "title": "Refs #146", "body": null}
        ]"#;
        let prs = parse_open_prs(paginated).expect("prs");
        assert_eq!(
            prs,
            vec![
                pr(193, PrState::Open, "Fix", "Closes #191"),
                pr(194, PrState::Open, "Refs #146", ""),
            ]
        );
        assert!(parse_open_prs(r#"[{"number": "x", "state": "open"}]"#).is_err());
    }
}
