//! Niveau de risque d'une branche : calcul depuis le diff, montée par `set-tier`, affichage
//! de `status`. L'état vit dans le dossier git du worktree.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use serde_json::{json, Value};

use crate::rules;
use crate::stamps::{self, Freshness};

const STATE_FILE: &str = "workflow-state.json";
const REVIEW_COMMAND: &str =
    "cargo run -p xtask -- stamp-review --author <modèle> --reviewer <modèle> --tier <niveau>";
const SIZE_LIMIT: u64 = 400;
const SHOWN_TRIGGERS: usize = 3;
const SHOWN_PATH_CHARS: usize = 40;

const HIGH_FILES: [&str; 7] = [
    "Cargo.toml",
    ".agents/hooks.json",
    ".claude/settings.json",
    "clippy.toml",
    "deny.toml",
    "docs/DECISIONS.md",
    "docs/ARCHITECTURE.md",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tier {
    Low,
    Med,
    High,
}

impl Tier {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "low" => Some(Self::Low),
            "med" => Some(Self::Med),
            "high" => Some(Self::High),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Med => "med",
            Self::High => "high",
        }
    }

    fn reviewer_template(self) -> &'static str {
        match self {
            Self::Low => "rapide",
            Self::Med => "équilibré ≠ auteur",
            Self::High => "fort ≠ auteur",
        }
    }
}

struct Assessment {
    tier: Tier,
    triggers: Vec<String>,
}

fn is_core_crate_path(path: &str) -> bool {
    path.strip_prefix("crates/")
        .and_then(|rest| rest.split('/').next())
        .is_some_and(|krate| rules::CORE.contains(&krate))
}

fn classify(path: &str) -> Tier {
    if HIGH_FILES.contains(&path)
        || path.starts_with(".github/workflows/")
        || path.starts_with("rust-toolchain")
        || is_core_crate_path(path)
    {
        Tier::High
    } else if path.starts_with("docs/") {
        Tier::Low
    } else {
        Tier::Med
    }
}

fn is_counted(path: &str) -> bool {
    path.rsplit('/').next() != Some("Cargo.lock")
}

fn assess(changes: &BTreeMap<String, u64>) -> Assessment {
    let size: u64 = changes
        .iter()
        .filter(|(path, _)| is_counted(path))
        .fold(0, |sum, (_, lines)| sum.saturating_add(*lines));
    let by_files = changes
        .keys()
        .map(|path| classify(path))
        .max()
        .unwrap_or(Tier::Med);
    let oversized = size > SIZE_LIMIT;
    let tier = if oversized { Tier::High } else { by_files };
    let mut triggers = Vec::new();
    if oversized {
        triggers.push(format!("{size} lignes"));
    }
    if !oversized || by_files == Tier::High {
        triggers.extend(
            changes
                .keys()
                .filter(|path| classify(path) == by_files)
                .cloned(),
        );
    }
    Assessment { tier, triggers }
}

thread_local! {
    static REPO: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Exécute `work` avec `git` lancé depuis `dir` plutôt que depuis le dossier courant.
pub(crate) fn in_repo<T>(dir: &str, work: impl FnOnce() -> T) -> T {
    REPO.with(|repo| *repo.borrow_mut() = Some(PathBuf::from(dir)));
    let result = work();
    REPO.with(|repo| *repo.borrow_mut() = None);
    result
}

pub(crate) fn git(args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    if let Some(dir) = REPO.with(|repo| repo.borrow().clone()) {
        command.current_dir(dir);
    }
    let output = command
        .args(args)
        .output()
        .map_err(|error| format!("lancement de git : {error}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "git {} : {}",
            args.join(" "),
            detail.lines().next().unwrap_or("échec")
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub(crate) fn base() -> &'static str {
    if git(&["rev-parse", "--verify", "--quiet", "origin/main"]).is_ok() {
        "origin/main"
    } else {
        "main"
    }
}

fn add_untracked(merged: &mut BTreeMap<String, u64>) -> Result<(), String> {
    let root = PathBuf::from(git(&["rev-parse", "--show-toplevel"])?.trim());
    let listed = git(&[
        "ls-files",
        "-z",
        "--others",
        "--exclude-standard",
        "--full-name",
    ])?;
    for path in listed.split('\0').filter(|path| !path.is_empty()) {
        let lines = match fs::read(root.join(path)) {
            Ok(bytes) if bytes.contains(&0) => 0,
            Ok(bytes) => u64::try_from(bytes.iter().filter(|byte| **byte == b'\n').count())
                .unwrap_or(u64::MAX),
            Err(_) => 0,
        };
        let total = merged.entry(path.to_owned()).or_insert(0_u64);
        *total = total.saturating_add(lines);
    }
    Ok(())
}

fn changes() -> Result<BTreeMap<String, u64>, String> {
    let mut merged = BTreeMap::new();
    let committed = format!("{}...HEAD", base());
    for range in [&[committed.as_str()][..], &[][..], &["--cached"][..]] {
        let mut args = vec!["diff", "--numstat", "-z", "--no-renames"];
        args.extend_from_slice(range);
        for record in git(&args)?.split('\0').filter(|record| !record.is_empty()) {
            let mut fields = record.splitn(3, '\t');
            let (Some(added), Some(removed), Some(path)) =
                (fields.next(), fields.next(), fields.next())
            else {
                return Err(format!("sortie de git diff illisible : {record:?}"));
            };
            let lines = added
                .parse::<u64>()
                .unwrap_or(0)
                .saturating_add(removed.parse::<u64>().unwrap_or(0));
            let total = merged.entry(path.to_owned()).or_insert(0_u64);
            *total = total.saturating_add(lines);
        }
    }
    add_untracked(&mut merged)?;
    Ok(merged)
}

pub(crate) fn branch() -> Result<String, String> {
    let name = git(&["branch", "--show-current"])?;
    let name = name.trim();
    if name.is_empty() {
        return Err("HEAD détaché : aucune branche courante".to_owned());
    }
    Ok(name.to_owned())
}

pub(crate) fn git_dir() -> Result<PathBuf, String> {
    let dir = git(&["rev-parse", "--absolute-git-dir"])?;
    Ok(PathBuf::from(dir.trim()))
}

fn state_path() -> Result<PathBuf, String> {
    Ok(git_dir()?.join(STATE_FILE))
}

fn read_state(path: &PathBuf) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn raised_tier(path: &PathBuf, branch: &str) -> Option<Tier> {
    let state = read_state(path)?;
    if state.get("branch")?.as_str()? != branch {
        return None;
    }
    Tier::parse(state.get("tier")?.as_str()?)
}

pub(crate) fn failure(name: &str, error: &str) -> ExitCode {
    eprintln!("{name} : {error}");
    ExitCode::from(2)
}

fn shorten(path: &str) -> String {
    let count = path.chars().count();
    if count <= SHOWN_PATH_CHARS {
        return path.to_owned();
    }
    let tail: String = path.chars().skip(count - SHOWN_PATH_CHARS).collect();
    format!("…{tail}")
}

fn render_triggers(triggers: &[String]) -> String {
    if triggers.is_empty() {
        return "aucun fichier".to_owned();
    }
    let mut shown: Vec<String> = triggers
        .iter()
        .take(SHOWN_TRIGGERS)
        .map(|trigger| shorten(trigger))
        .collect();
    let hidden = triggers.len().saturating_sub(SHOWN_TRIGGERS);
    if hidden > 0 {
        shown.push(format!("+{hidden}"));
    }
    shown.join(", ")
}

pub(crate) fn status() -> ExitCode {
    match status_lines() {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => failure("status", &error),
    }
}

pub(crate) struct Level {
    pub(crate) tier: Tier,
    computed: Tier,
    triggers: Vec<String>,
}

pub(crate) fn level(branch: &str) -> Result<Level, String> {
    let assessment = assess(&changes()?);
    let raised = raised_tier(&state_path()?, branch).unwrap_or(Tier::Low);
    Ok(Level {
        tier: assessment.tier.max(raised),
        computed: assessment.tier,
        triggers: assessment.triggers,
    })
}

pub(crate) fn status_lines() -> Result<[String; 4], String> {
    let branch = branch()?;
    let level = level(&branch)?;
    let tier = level.tier;
    let origin = if tier > level.computed {
        format!(" (monté, calculé {})", level.computed.as_str())
    } else {
        String::new()
    };
    let stamps = stamps::state(tier)?;
    let next = match (stamps.ci, stamps.review) {
        (Freshness::Fresh, Freshness::Fresh) => "gh pr ready".to_owned(),
        (Freshness::Fresh, _) => REVIEW_COMMAND.to_owned(),
        _ => "sh scripts/ci.sh (ou powershell -File scripts/ci.ps1)".to_owned(),
    };
    Ok([
        format!("branche : {branch}"),
        format!(
            "niveau : {}{origin} : {}",
            tier.as_str(),
            render_triggers(&level.triggers)
        ),
        format!(
            "ci : {} · relecture : {}",
            stamps.ci.label(),
            stamps.review.label()
        ),
        format!("suite : {next} · relecteur : {}", tier.reviewer_template()),
    ])
}

pub(crate) fn set_tier(requested: Tier) -> ExitCode {
    match try_set_tier(requested) {
        Ok(None) => ExitCode::SUCCESS,
        Ok(Some(refusal)) => {
            eprintln!("{refusal}");
            ExitCode::FAILURE
        }
        Err(error) => failure("set-tier", &error),
    }
}

fn try_set_tier(requested: Tier) -> Result<Option<String>, String> {
    let branch = branch()?;
    let computed = assess(&changes()?).tier;
    if requested < computed {
        return Ok(Some(format!(
            "set-tier : {} refusé, le niveau calculé est {}",
            requested.as_str(),
            computed.as_str()
        )));
    }
    let path = state_path()?;
    let mut state = match read_state(&path) {
        Some(state) if state.get("branch").and_then(Value::as_str) == Some(&branch) => state,
        _ => json!({}),
    };
    state["branch"] = json!(branch);
    state["tier"] = json!(requested.as_str());
    let text = serde_json::to_string_pretty(&state)
        .map_err(|error| format!("sérialisation de l'état : {error}"))?;
    fs::write(&path, text).map_err(|error| format!("écriture de {}: {error}", path.display()))?;
    Ok(None)
}
