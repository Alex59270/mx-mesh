//! `check-review --head <sha> --comments <fichier>` : exit 0 si un commentaire de verdict
//! `code-review : APPROUVÉ @<sha>` vise la tête, 1 sinon, 2 si l'entrée est illisible.

use std::process::ExitCode;

use serde_json::Value;

const PREFIX: &str = "code-review : APPROUVÉ @";
const TRUSTED: [&str; 3] = ["OWNER", "MEMBER", "COLLABORATOR"];
const MIN_SHA: usize = 7;
const MAX_SHA: usize = 40;

pub(crate) struct Comment {
    pub(crate) body: String,
    pub(crate) association: String,
}

#[must_use]
pub(crate) fn is_sha(text: &str) -> bool {
    (MIN_SHA..=MAX_SHA).contains(&text.len()) && text.chars().all(|c| c.is_ascii_hexdigit())
}

#[must_use]
pub(crate) fn approved(head: &str, comments: &[Comment]) -> bool {
    let head = head.to_ascii_lowercase();
    comments.iter().any(|comment| {
        TRUSTED.contains(&comment.association.as_str()) && targets(&comment.body, &head)
    })
}

fn targets(body: &str, head: &str) -> bool {
    let Some(rest) = body.strip_prefix(PREFIX) else {
        return false;
    };
    let sha = rest.split(char::is_whitespace).next().unwrap_or_default();
    is_sha(sha) && head.starts_with(&sha.to_ascii_lowercase())
}

fn parse_comments(text: &str) -> Result<Vec<Comment>, String> {
    let mut comments = Vec::new();
    for value in serde_json::Deserializer::from_str(text).into_iter::<Value>() {
        let value = value.map_err(|error| error.to_string())?;
        let items = match value {
            Value::Array(items) => items,
            other => vec![other],
        };
        for item in items {
            let body = item.get("body").and_then(Value::as_str).unwrap_or_default();
            let association = item
                .get("author_association")
                .and_then(Value::as_str)
                .unwrap_or_default();
            comments.push(Comment {
                body: body.to_owned(),
                association: association.to_owned(),
            });
        }
    }
    Ok(comments)
}

pub(crate) fn check_review(head: &str, comments_file: &str) -> ExitCode {
    if !is_sha(head) {
        eprintln!("check-review : --head doit être un SHA hexadécimal, reçu « {head} »");
        return ExitCode::from(2);
    }
    let comments = std::fs::read_to_string(comments_file)
        .map_err(|error| format!("{comments_file} : {error}"))
        .and_then(|text| parse_comments(&text));
    match comments {
        Ok(comments) if approved(head, &comments) => {
            println!("check-review : OK, verdict APPROUVÉ sur {head}");
            ExitCode::SUCCESS
        }
        Ok(_) => {
            eprintln!("check-review : aucun verdict « {PREFIX}<sha> » ne vise la tête {head}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("check-review : {error}");
            ExitCode::from(2)
        }
    }
}
