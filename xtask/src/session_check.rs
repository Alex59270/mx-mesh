//! `session-check` : avertit, sans jamais bloquer, qu'un worktree est sale ou partagé avec une
//! autre session d'agent (`git status --porcelain`, `orca agent list`). Branché sur `SessionStart`.

use std::process::{Command, ExitCode};

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentSession {
    pub(crate) id: String,
    pub(crate) agent: String,
    pub(crate) title: String,
}

pub(crate) trait SessionBackend {
    fn porcelain(&mut self) -> Result<String, String>;
    fn agents_json(&mut self) -> Result<String, String>;
}

#[must_use]
pub(crate) fn warning(porcelain: &str, others: &[AgentSession]) -> Option<String> {
    let mut lines = Vec::new();
    let paths: Vec<&str> = porcelain.lines().filter(|line| !line.is_empty()).collect();
    if !paths.is_empty() {
        lines.push(format!(
            "session-check : l'arbre est sale ({} entrée(s)), une autre session l'a peut-être modifié :",
            paths.len()
        ));
        lines.extend(paths.iter().map(|path| format!("  {path}")));
    }
    if !others.is_empty() {
        lines.push(
            "session-check : d'autres sessions d'agent sont actives dans ce worktree :".to_owned(),
        );
        lines.extend(
            others
                .iter()
                .map(|other| format!("  {} « {} » ({})", other.agent, other.title, other.id)),
        );
    }
    (!lines.is_empty()).then(|| {
        lines.join(
            "
",
        )
    })
}

pub(crate) fn parse_agents(text: &str, own_id: Option<&str>) -> Result<Vec<AgentSession>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| format!("orca : {error}"))?;
    if value.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err("orca : réponse en échec".to_owned());
    }
    let items = value
        .pointer("/result/agents")
        .and_then(Value::as_array)
        .ok_or_else(|| "orca : `result.agents` absent".to_owned())?;
    let text_of = |item: &Value, key: &str| {
        item.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    Ok(items
        .iter()
        .filter(|item| {
            matches!(
                item.get("state").and_then(Value::as_str),
                Some("working" | "blocked" | "waiting")
            )
        })
        .map(|item| AgentSession {
            id: text_of(item, "orcaSessionId"),
            agent: text_of(item, "agent"),
            title: text_of(item, "title"),
        })
        .filter(|session| own_id != Some(session.id.as_str()))
        .collect())
}

#[must_use]
pub(crate) fn check_with(
    backend: &mut impl SessionBackend,
    own_id: Option<&str>,
) -> Option<String> {
    let porcelain = backend.porcelain().unwrap_or_default();
    let others = backend
        .agents_json()
        .and_then(|text| parse_agents(&text, own_id))
        .unwrap_or_default();
    warning(&porcelain, &others)
}

struct Cli;

impl Cli {
    fn invoke(program: &str, args: &[&str]) -> Result<String, String> {
        let output = Command::new(program)
            .args(args)
            .output()
            .map_err(|error| format!("lancement de {program} : {error}"))?;
        if !output.status.success() {
            return Err(format!("{program} : code {:?}", output.status.code()));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl SessionBackend for Cli {
    fn porcelain(&mut self) -> Result<String, String> {
        Self::invoke("git", &["status", "--porcelain"])
    }

    fn agents_json(&mut self) -> Result<String, String> {
        Self::invoke(
            "orca",
            &["agent", "list", "--worktree", "current", "--json"],
        )
    }
}

pub(crate) fn run() -> ExitCode {
    let own_id = std::env::var("ORCA_AGENT_SESSION_ID").ok();
    if let Some(text) = check_with(&mut Cli, own_id.as_deref()) {
        println!("{text}");
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        porcelain: Result<String, String>,
        agents: Result<String, String>,
    }

    impl Fake {
        fn calm() -> Self {
            Self {
                porcelain: Ok(String::new()),
                agents: Ok(r#"{"ok":true,"result":{"agents":[]}}"#.to_owned()),
            }
        }
    }

    impl SessionBackend for Fake {
        fn porcelain(&mut self) -> Result<String, String> {
            self.porcelain.clone()
        }
        fn agents_json(&mut self) -> Result<String, String> {
            self.agents.clone()
        }
    }

    fn agents_json(entries: &[(&str, &str, &str, &str)]) -> String {
        let items: Vec<String> = entries
            .iter()
            .map(|(id, agent, state, title)| {
                format!(
                    r#"{{"orcaSessionId":"{id}","agent":"{agent}","state":"{state}","title":"{title}"}}"#
                )
            })
            .collect();
        format!(
            r#"{{"ok":true,"result":{{"agents":[{}]}}}}"#,
            items.join(",")
        )
    }

    #[test]
    fn clean_tree_and_no_other_session_is_silent() {
        assert_eq!(check_with(&mut Fake::calm(), Some("me")), None);
    }

    #[test]
    fn dirty_tree_lists_tracked_and_untracked_paths() {
        let mut fake = Fake::calm();
        fake.porcelain = Ok(" M .claude/settings.json\n?? docs/veille/\n".to_owned());
        let text = check_with(&mut fake, Some("me")).expect("avertissement");
        assert!(text.contains(".claude/settings.json"), "{text}");
        assert!(text.contains("docs/veille/"), "{text}");
    }

    #[test]
    fn another_working_session_is_named() {
        let mut fake = Fake::calm();
        fake.agents = Ok(agents_json(&[
            ("me", "claude", "working", "moi"),
            ("s2", "codex", "working", "Étude latex"),
        ]));
        let text = check_with(&mut fake, Some("me")).expect("avertissement");
        assert!(text.contains("codex"), "{text}");
        assert!(text.contains("Étude latex"), "{text}");
        assert!(!text.contains("moi"), "{text}");
    }

    #[test]
    fn finished_sessions_are_ignored() {
        let mut fake = Fake::calm();
        fake.agents = Ok(agents_json(&[("s2", "codex", "done", "vieille")]));
        assert_eq!(check_with(&mut fake, Some("me")), None);
    }

    #[test]
    fn blocked_and_waiting_sessions_count_as_active() {
        let parsed = parse_agents(
            &agents_json(&[
                ("a", "claude", "blocked", "A"),
                ("b", "codex", "waiting", "B"),
            ]),
            None,
        )
        .expect("json");
        assert_eq!(parsed.len(), 2);
    }

    #[test]
    fn orca_failure_or_garbage_is_silent() {
        let mut fake = Fake::calm();
        fake.agents = Err("orca absente".to_owned());
        assert_eq!(check_with(&mut fake, Some("me")), None);
        fake.agents = Ok("pas du json".to_owned());
        assert_eq!(check_with(&mut fake, Some("me")), None);
        fake.agents = Ok(r#"{"ok":false}"#.to_owned());
        assert_eq!(check_with(&mut fake, Some("me")), None);
    }

    #[test]
    fn orca_failure_still_reports_dirty_tree() {
        let mut fake = Fake::calm();
        fake.agents = Err("orca absente".to_owned());
        fake.porcelain = Ok("?? x\n".to_owned());
        assert!(check_with(&mut fake, None).is_some());
    }

    #[test]
    fn git_failure_is_silent() {
        let mut fake = Fake::calm();
        fake.porcelain = Err("pas un dépôt".to_owned());
        assert_eq!(check_with(&mut fake, None), None);
    }

    #[test]
    fn both_problems_are_reported_together() {
        let text = warning(
            "?? x\n",
            &[AgentSession {
                id: "s".to_owned(),
                agent: "claude".to_owned(),
                title: "T".to_owned(),
            }],
        )
        .expect("avertissement");
        assert!(text.contains("x") && text.contains("claude"), "{text}");
    }
}
