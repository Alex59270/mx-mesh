//! Tampons CI et relecture (D-099) : écrits dans le dossier git du worktree, périmés dès que
//! HEAD change ou que l'arbre de travail n'est plus propre. `review-pack` sort le diff à
//! relire.

use std::collections::BTreeSet;
use std::fs;
use std::process::ExitCode;

use serde_json::{json, Value};

use crate::risk::{self, Tier};

const CI_FILE: &str = "ci-stamp.json";
const REVIEW_FILE: &str = "review-stamp.json";
const IGNORED_TOKENS: [&str; 20] = [
    "anthropic",
    "claude",
    "google",
    "gemini",
    "models",
    "openai",
    "xai",
    "us",
    "eu",
    "apac",
    "global",
    "1m",
    "thinking",
    "latest",
    "preview",
    "exp",
    "jp",
    "au",
    "ca",
    "apne1",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Freshness {
    Absent,
    Fresh,
    Stale,
}

impl Freshness {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Fresh => "à jour",
            Self::Stale => "périmé",
        }
    }
}

pub(crate) struct States {
    pub(crate) ci: Freshness,
    pub(crate) review: Freshness,
}

fn head() -> Result<String, String> {
    Ok(risk::git(&["rev-parse", "HEAD"])?.trim().to_owned())
}

fn tree_clean() -> Result<bool, String> {
    Ok(risk::git(&["status", "--porcelain"])?.trim().is_empty())
}

fn read(file: &str) -> Result<Option<Value>, String> {
    let path = risk::git_dir()?.join(file);
    Ok(fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok()))
}

fn write(file: &str, stamp: &Value) -> Result<(), String> {
    let path = risk::git_dir()?.join(file);
    let text = serde_json::to_string_pretty(stamp)
        .map_err(|error| format!("sérialisation du tampon : {error}"))?;
    fs::write(&path, text).map_err(|error| format!("écriture de {}: {error}", path.display()))
}

fn judge(stamp: Option<&Value>, head: &str, clean_now: bool) -> Freshness {
    let Some(stamp) = stamp else {
        return Freshness::Absent;
    };
    let current = clean_now
        && stamp.get("sha").and_then(Value::as_str) == Some(head)
        && stamp.get("clean").and_then(Value::as_bool) == Some(true);
    if current {
        Freshness::Fresh
    } else {
        Freshness::Stale
    }
}

pub(crate) fn state(required: Tier) -> Result<States, String> {
    let head = head()?;
    let clean = tree_clean()?;
    let ci = judge(read(CI_FILE)?.as_ref(), &head, clean);
    let review_stamp = read(REVIEW_FILE)?;
    let mut review = judge(review_stamp.as_ref(), &head, clean);
    let stamped = review_stamp
        .as_ref()
        .and_then(|stamp| stamp.get("tier")?.as_str())
        .and_then(Tier::parse);
    if review == Freshness::Fresh && stamped.is_none_or(|tier| tier < required) {
        review = Freshness::Stale;
    }
    Ok(States { ci, review })
}

fn stamp_body() -> Result<Value, String> {
    Ok(json!({ "sha": head()?, "clean": tree_clean()? }))
}

pub(crate) fn stamp_ci() -> ExitCode {
    let written = stamp_body().and_then(|stamp| write(CI_FILE, &stamp));
    match written {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => risk::failure("stamp-ci", &error),
    }
}

/// Deux identifiants qui partagent un jeton sont tenus pour le même modèle. Limite assumée :
/// `gemini-2.5-pro` et `gpt-5-pro` partagent `pro` et sont refusés à tort.
fn identity(model: &str) -> BTreeSet<String> {
    let lowered = model.to_lowercase();
    lowered
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !IGNORED_TOKENS.contains(word) && !is_version(word))
        .flat_map(split_letters_digits)
        .filter(|token| !IGNORED_TOKENS.contains(token) && !is_version(token))
        .map(str::to_owned)
        .collect()
}

fn split_letters_digits(word: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut previous: Option<bool> = None;
    for (at, c) in word.char_indices() {
        let digit = c.is_ascii_digit();
        if previous.is_some_and(|before| before != digit) {
            parts.push(&word[start..at]);
            start = at;
        }
        previous = Some(digit);
    }
    parts.push(&word[start..]);
    parts
}

fn is_version(token: &str) -> bool {
    let digits = token.strip_prefix('v').unwrap_or(token);
    digits.chars().all(|c| c.is_ascii_digit())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pairing {
    Distinct,
    Vague,
    Same,
}

fn pairing(author: &str, reviewer: &str) -> Pairing {
    let (authored, reviewed) = (identity(author), identity(reviewer));
    if authored.is_empty() || reviewed.is_empty() {
        Pairing::Vague
    } else if authored.is_disjoint(&reviewed) {
        Pairing::Distinct
    } else {
        Pairing::Same
    }
}

/// Jugement du couple auteur / relecteur inscrit dans le tampon de relecture ; un tampon ou
/// un champ absent est `Vague`.
pub(crate) fn review_pairing() -> Result<Pairing, String> {
    let stamp = read(REVIEW_FILE)?;
    let name = |key: &str| {
        stamp
            .as_ref()
            .and_then(|stamp| stamp.get(key)?.as_str())
            .unwrap_or("")
            .to_owned()
    };
    Ok(pairing(&name("author"), &name("reviewer")))
}

pub(crate) fn stamp_review(author: &str, reviewer: &str, tier: Tier) -> ExitCode {
    match try_stamp_review(author, reviewer, tier) {
        Ok(None) => ExitCode::SUCCESS,
        Ok(Some(refusal)) => {
            eprintln!("{refusal}");
            ExitCode::FAILURE
        }
        Err(error) => risk::failure("stamp-review", &error),
    }
}

fn try_stamp_review(author: &str, reviewer: &str, tier: Tier) -> Result<Option<String>, String> {
    let required = risk::level(&risk::branch()?)?.tier;
    if tier < required {
        return Ok(Some(format!(
            "stamp-review : niveau {} refusé, le niveau requis est {}",
            tier.as_str(),
            required.as_str()
        )));
    }
    if tier > Tier::Low {
        match pairing(author, reviewer) {
            Pairing::Distinct => {}
            Pairing::Vague => {
                return Ok(Some(
                    "stamp-review : identifiant de modèle trop vague, précise-le".to_owned(),
                ));
            }
            Pairing::Same => {
                return Ok(Some(format!(
                    "stamp-review : auteur et relecteur sont le même modèle, refusé en {}",
                    tier.as_str()
                )));
            }
        }
    }
    let mut stamp = stamp_body()?;
    stamp["author"] = json!(author);
    stamp["reviewer"] = json!(reviewer);
    stamp["tier"] = json!(tier.as_str());
    write(REVIEW_FILE, &stamp)?;
    Ok(None)
}

pub(crate) fn review_pack() -> ExitCode {
    match pack() {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => risk::failure("review-pack", &error),
    }
}

fn pack() -> Result<String, String> {
    let mut text = risk::status_lines()?.join("\n");
    let range = format!("{}...HEAD", risk::base());
    let diff = risk::git(&["diff", &range, "--", ".", ":(exclude,glob)**/Cargo.lock"])?;
    text.push_str(&format!("\ndiff : {range}\n{diff}"));
    Ok(text)
}
