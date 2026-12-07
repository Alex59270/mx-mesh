//! Porte brouillon / prêt de `guard-hook` (D-099) : `gh pr create` et `gh pr ready`.

use std::fs;
use std::path::Path;

use crate::risk::{self, Tier};
use crate::stamps::{self, Freshness, Pairing, States};

fn enabled() -> bool {
    std::env::var("XTASK_GATE").is_ok_and(|value| value == "1")
}

/// Drapeau de `gh` : lettre courte, nom long, prend une valeur.
type Spec = (Option<char>, &'static str, bool);

const CREATE_FLAGS: [Spec; 20] = [
    (Some('a'), "assignee", true),
    (Some('B'), "base", true),
    (Some('b'), "body", true),
    (Some('F'), "body-file", true),
    (Some('H'), "head", true),
    (Some('l'), "label", true),
    (Some('m'), "milestone", true),
    (Some('p'), "project", true),
    (Some('r'), "reviewer", true),
    (Some('R'), "repo", true),
    (Some('T'), "template", true),
    (Some('t'), "title", true),
    (None, "attach", true),
    (Some('d'), "draft", false),
    (Some('e'), "editor", false),
    (Some('f'), "fill", false),
    (None, "fill-first", false),
    (None, "fill-verbose", false),
    (Some('w'), "web", false),
    (None, "dry-run", false),
];

const READY_FLAGS: [Spec; 2] = [(Some('R'), "repo", true), (None, "undo", false)];

struct Flag {
    name: &'static str,
    value: Option<String>,
}

struct Parsed<'a> {
    flags: Vec<Flag>,
    positionals: Vec<&'a str>,
}

fn parse_flags<'a>(args: &'a [String], specs: &[Spec]) -> Parsed<'a> {
    let mut flags = Vec::new();
    let mut positionals = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        i += 1;
        if arg == "--" {
            positionals.extend(args[i..].iter().map(String::as_str));
            break;
        }
        if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (long, None),
            };
            let Some(&(_, name, takes_value)) = specs.iter().find(|spec| spec.1 == name) else {
                continue;
            };
            let value = if takes_value && inline.is_none() {
                i += 1;
                args.get(i - 1).cloned()
            } else {
                inline
            };
            flags.push(Flag { name, value });
        } else if let Some(cluster) = arg.strip_prefix('-') {
            for (at, letter) in cluster.char_indices() {
                let Some(&(_, name, takes_value)) =
                    specs.iter().find(|spec| spec.0 == Some(letter))
                else {
                    continue;
                };
                let tail = &cluster[at + letter.len_utf8()..];
                if takes_value || tail.starts_with('=') {
                    let attached = tail.strip_prefix('=').unwrap_or(tail);
                    let value = if attached.is_empty() && takes_value {
                        i += 1;
                        args.get(i - 1).cloned()
                    } else {
                        Some(attached.to_owned())
                    };
                    flags.push(Flag { name, value });
                    break;
                }
                flags.push(Flag { name, value: None });
            }
        } else {
            positionals.push(arg);
        }
    }
    Parsed { flags, positionals }
}

fn parse_bool(text: &str) -> bool {
    matches!(text, "1" | "t" | "T" | "TRUE" | "true" | "True")
}

fn is_set(flags: &[Flag], name: &str) -> bool {
    flags
        .iter()
        .rfind(|flag| flag.name == name)
        .is_some_and(|flag| flag.value.as_deref().is_none_or(parse_bool))
}

fn risk_labels(flags: &[Flag]) -> Vec<&str> {
    flags
        .iter()
        .filter(|flag| flag.name == "label")
        .filter_map(|flag| flag.value.as_deref())
        .flat_map(|value| value.split(','))
        .filter(|label| label.to_ascii_lowercase().starts_with("risk:"))
        .collect()
}

fn repo_state(cwd: &str) -> Result<(Tier, States), String> {
    risk::in_repo(cwd, || {
        let required = risk::level(&risk::branch()?)?.tier;
        Ok((required, stamps::state(required)?))
    })
}

fn ci_refusal(ci: Freshness) -> Option<String> {
    (ci != Freshness::Fresh).then(|| {
        format!(
            "tampon CI {} : lance `sh scripts/ci.sh` (ou `powershell -File scripts/ci.ps1`)",
            ci.label()
        )
    })
}

fn unreadable(error: &str) -> String {
    format!("état du dépôt illisible ({error}) : lance `cargo run -p xtask -- status`")
}

const API_FLAGS: [Spec; 11] = [
    (Some('X'), "method", true),
    (Some('f'), "raw-field", true),
    (Some('F'), "field", true),
    (None, "input", true),
    (Some('H'), "header", true),
    (Some('q'), "jq", true),
    (Some('t'), "template", true),
    (None, "cache", true),
    (None, "hostname", true),
    (Some('p'), "preview", true),
    (Some('R'), "repo", true),
];
const GRAPHQL_MUTATIONS: [&str; 2] = ["createpullrequest", "markpullrequestreadyforreview"];

fn mentions_pull_request_mutation(text: &str) -> bool {
    let lowered = text.to_ascii_lowercase();
    GRAPHQL_MUTATIONS
        .iter()
        .any(|mutation| lowered.contains(mutation))
}

/// `Some(true)` si le texte de la requête, lu dans le fichier `@chemin` ou `--input`, contient
/// une mutation interdite ; `None` si le fichier est illisible.
fn file_mentions_mutation(cwd: &str, file: &str) -> Option<bool> {
    let text = fs::read_to_string(Path::new(cwd).join(file)).ok()?;
    Some(mentions_pull_request_mutation(&text))
}

fn graphql_creates_or_readies(flags: &[Flag], cwd: &str) -> bool {
    flags.iter().any(|flag| {
        let Some(value) = flag.value.as_deref() else {
            return false;
        };
        let file = match flag.name {
            "input" => Some(value),
            "field" => value
                .split_once('=')
                .and_then(|(_, rest)| rest.strip_prefix('@')),
            _ => None,
        };
        match file {
            Some(file) => file_mentions_mutation(cwd, file).unwrap_or(true),
            None => mentions_pull_request_mutation(value),
        }
    })
}

pub(crate) fn check_api(args: &[String], cwd: &str) -> Option<String> {
    if !enabled() {
        return None;
    }
    let parsed = parse_flags(args, &API_FLAGS);
    let endpoint = parsed.positionals.first()?;
    let path = endpoint
        .split(['?', '#'])
        .next()
        .unwrap_or(endpoint)
        .trim_matches('/')
        .to_ascii_lowercase();
    let sends_data = parsed
        .flags
        .iter()
        .any(|flag| matches!(flag.name, "raw-field" | "field" | "input"));
    let posts = match parsed.flags.iter().rfind(|flag| flag.name == "method") {
        Some(flag) => flag
            .value
            .as_deref()
            .is_some_and(|method| method.eq_ignore_ascii_case("POST")),
        None => sends_data,
    };
    let creates = posts && (path == "pulls" || path.ends_with("/pulls"));
    let graphql = path == "graphql" && graphql_creates_or_readies(&parsed.flags, cwd);
    (creates || graphql).then(|| {
        let level = risk::in_repo(cwd, || Ok::<_, String>(risk::level(&risk::branch()?)?.tier))
            .map_or("<niveau>", Tier::as_str);
        format!(
            "`gh api` ne crée ni ne passe une PR en prête : lance `gh pr create --draft --label \
             risk:{level}`, puis `gh pr ready` après relecture"
        )
    })
}

pub(crate) fn check_ready(args: &[String], cwd: &str) -> Option<String> {
    if !enabled() {
        return None;
    }
    let parsed = parse_flags(args, &READY_FLAGS);
    if is_set(&parsed.flags, "undo") {
        return None;
    }
    if !parsed.positionals.is_empty() {
        return Some(
            "cible explicite non vérifiable sans réseau : lance `gh pr ready` sans argument \
             depuis le worktree de la PR"
                .to_owned(),
        );
    }
    let (required, states) = match repo_state(cwd) {
        Ok(state) => state,
        Err(error) => return Some(unreadable(&error)),
    };
    if let Some(refusal) = ci_refusal(states.ci) {
        return Some(refusal);
    }
    let tier = required.as_str();
    let review = |fix: &str| {
        format!("{fix} : `cargo run -p xtask -- stamp-review --author <modèle> --reviewer <modèle> --tier {tier}`")
    };
    if states.review != Freshness::Fresh {
        return Some(review(&format!(
            "tampon de relecture {}, à poser après APPROUVÉ",
            states.review.label()
        )));
    }
    if required == Tier::Low {
        return None;
    }
    match risk::in_repo(cwd, stamps::review_pairing) {
        Ok(Pairing::Distinct) => None,
        Ok(Pairing::Vague) => Some(review("modèles de la relecture non identifiables")),
        Ok(Pairing::Same) => Some(review(&format!(
            "relecteur et auteur sont le même modèle, refusé en {tier}"
        ))),
        Err(error) => Some(unreadable(&error)),
    }
}

pub(crate) fn check_create(args: &[String], cwd: &str) -> Option<String> {
    if !enabled() {
        return None;
    }
    let flags = parse_flags(args, &CREATE_FLAGS).flags;
    if flags.iter().any(|flag| flag.name == "head") {
        return Some(
            "`--head` désigne peut-être une autre branche que celle du worktree : retire-le"
                .to_owned(),
        );
    }
    if !is_set(&flags, "draft") {
        return Some("la PR s'ouvre en brouillon : ajoute `--draft` à `gh pr create`".to_owned());
    }
    let (required, states) = match repo_state(cwd) {
        Ok(state) => state,
        Err(error) => return Some(unreadable(&error)),
    };
    let wanted = format!("risk:{}", required.as_str());
    if risk_labels(&flags) != [wanted.as_str()] {
        return Some(format!(
            "label de risque absent ou erroné, le niveau requis est {} : \
             `gh pr create --draft --label {wanted}`",
            required.as_str()
        ));
    }
    ci_refusal(states.ci)
}
