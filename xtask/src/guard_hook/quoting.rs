//! Lecture des guillemets et des heredocs d'une ligne de commande pour le filet brut de
//! `guard-hook` : décide si le texte cité peut être ignoré, car il est une donnée et non du
//! code exécuté.

use super::{executable_name, split_shell_segments, strip_leading_wrappers};

/// Remplace dans la forme d'analyse un texte cité qui suit une option (`--body "…"`, `-m "…"`).
const VALUE: char = '\u{E000}';
/// Remplace un texte cité à toute autre place (argument positionnel, morceau d'un mot).
const POSITIONAL: char = '\u{E001}';

const DATA_PROGRAMS: [&str; 11] = [
    "echo", "printf", "cat", "ls", "cd", "true", "pwd", "head", "tail", "wc", "grep",
];

const GH_EXECUTING_WORDS: [&str; 7] = [
    "api",
    "alias",
    "extension",
    "extensions",
    "ext",
    "codespace",
    "cs",
];

const GIT_EXECUTING_WORDS: [&str; 9] = [
    "alias",
    "config",
    "foreach",
    "run",
    "filter-branch",
    "submodule",
    "bisect",
    "-x",
    "-c",
];

const GIT_PREFIXES_EXECUTING: [&str; 4] = ["--exec", "--upload-pack", "--receive-pack", "--extcmd"];

const GIT_QUOTE_SUBCOMMANDS: [&str; 14] = [
    "commit", "tag", "stash", "log", "show", "diff", "status", "add", "branch", "notes", "switch",
    "checkout", "restore", "rm",
];

/// Textes que le filet brut et l'analyse des segments doivent lire.
pub(super) struct Reading {
    /// Texte où chercher les mots interdits : sans texte cité ni corps de heredoc quand ceux-ci
    /// sont des données, la ligne entière sinon.
    pub(super) net_text: String,
    /// Ligne soumise à l'analyse des segments : sans corps de heredoc quand ceux-ci sont des
    /// données, la ligne entière sinon.
    pub(super) analysis_text: String,
}

/// Doute sur la lecture, ou un texte cité qui peut être exécuté : `Reading` de la ligne entière.
pub(super) fn read(command_line: &str) -> Reading {
    match scan(command_line) {
        Some(scan) if scan.is_data_only() => Reading {
            net_text: scan.skeleton,
            analysis_text: scan.without_heredocs,
        },
        _ => Reading {
            net_text: command_line.to_owned(),
            analysis_text: command_line.to_owned(),
        },
    }
}

struct Scan {
    /// Ligne où chaque texte cité est un marqueur et chaque heredoc est retiré.
    shape: String,
    /// Ligne sans texte cité ni heredoc.
    skeleton: String,
    /// Ligne sans corps de heredoc, textes cités conservés.
    without_heredocs: String,
    /// Une expansion (`$`, accent grave, antislash) peut fabriquer du code à l'exécution.
    expands: bool,
}

impl Scan {
    fn is_data_only(&self) -> bool {
        if self.expands {
            return false;
        }
        for segment in split_shell_segments(&self.shape) {
            let Ok(stripped) = strip_leading_wrappers(&segment, ".") else {
                return false;
            };
            let Some((program, args)) = stripped.tokens.split_first() else {
                continue;
            };
            let exe = executable_name(program);
            let ok = match exe.as_str() {
                "gh" => gh_keeps_quotes_as_data(args),
                "git" => git_keeps_quotes_as_data(args),
                other => DATA_PROGRAMS.contains(&other),
            };
            if !ok {
                return false;
            }
        }
        true
    }
}

fn has_marker(token: &str) -> bool {
    token.contains(VALUE) || token.contains(POSITIONAL)
}

fn gh_keeps_quotes_as_data(args: &[String]) -> bool {
    args.iter().all(|arg| {
        !arg.contains(POSITIONAL) && !GH_EXECUTING_WORDS.contains(&arg.to_lowercase().as_str())
    })
}

fn git_keeps_quotes_as_data(args: &[String]) -> bool {
    let executing = args.iter().any(|arg| {
        GIT_EXECUTING_WORDS.contains(&arg.to_lowercase().as_str())
            || GIT_PREFIXES_EXECUTING
                .iter()
                .any(|prefix| arg.starts_with(prefix))
            || arg.starts_with("--config-env")
    });
    if executing {
        return false;
    }
    if !args.iter().any(|arg| has_marker(arg)) {
        return true;
    }
    let mut rest = args;
    while let Some(("-C", after)) = rest.split_first().map(|(f, a)| (f.as_str(), a)) {
        rest = after.get(1..).unwrap_or_default();
    }
    rest.first()
        .is_some_and(|sub| GIT_QUOTE_SUBCOMMANDS.contains(&sub.to_lowercase().as_str()))
}

struct Heredoc {
    delimiter: String,
    quoted: bool,
    strip_tabs: bool,
}

fn is_operator(ch: char) -> bool {
    matches!(ch, ';' | '|' | '&' | '(' | ')' | '\n' | '\r')
}

/// `None` : guillemet non fermé, `#` hors guillemets (un commentaire peut masquer un faux
/// heredoc), heredoc illisible ou sans ligne de fin, ou marqueur réservé déjà présent.
fn scan(input: &str) -> Option<Scan> {
    if input.contains(VALUE) || input.contains(POSITIONAL) {
        return None;
    }
    let chars: Vec<char> = input.chars().collect();
    let mut scan = Scan {
        shape: String::new(),
        skeleton: String::new(),
        without_heredocs: String::new(),
        expands: false,
    };
    let mut pending: Vec<Heredoc> = Vec::new();
    let mut i = 0;
    while let Some(&ch) = chars.get(i) {
        match ch {
            '#' => return None,
            '\\' | '$' | '`' => {
                scan.expands = true;
                push_plain(&mut scan, ch);
                i += 1;
            }
            '\'' | '"' => {
                let close = closing_quote(&chars, i)?;
                let content: String = chars.get(i + 1..close)?.iter().collect();
                if ch == '"' && content.contains(['$', '`', '\\']) {
                    scan.expands = true;
                }
                let marker = if is_value_position(&scan.shape) {
                    VALUE
                } else {
                    POSITIONAL
                };
                scan.shape.push(marker);
                scan.without_heredocs
                    .extend(chars.get(i..=close)?.iter().copied());
                i = close + 1;
            }
            '<' if chars.get(i + 1) == Some(&'<') => {
                if chars.get(i + 2) == Some(&'<') {
                    for _ in 0..3 {
                        push_plain(&mut scan, '<');
                    }
                    i += 3;
                } else {
                    let (heredoc, next) = read_heredoc_operator(&chars, i, &mut scan)?;
                    pending.push(heredoc);
                    i = next;
                }
            }
            '\n' => {
                push_plain(&mut scan, '\n');
                i += 1;
                for heredoc in pending.drain(..) {
                    let (consumed, expands) = skip_heredoc_body(&chars, i, &heredoc)?;
                    scan.expands |= expands;
                    i = consumed;
                }
            }
            _ => {
                push_plain(&mut scan, ch);
                i += 1;
            }
        }
    }
    pending.is_empty().then_some(scan)
}

fn push_plain(scan: &mut Scan, ch: char) {
    scan.shape.push(ch);
    scan.skeleton.push(ch);
    scan.without_heredocs.push(ch);
}

fn closing_quote(chars: &[char], open: usize) -> Option<usize> {
    let quote = *chars.get(open)?;
    let mut j = open + 1;
    while let Some(&ch) = chars.get(j) {
        if quote == '"' && ch == '\\' {
            j += 2;
            continue;
        }
        if ch == quote {
            return Some(j);
        }
        j += 1;
    }
    None
}

/// Un texte cité est une valeur quand il suit une option (`--body "…"`, `--body="…"`, `-m"…"`).
fn is_value_position(shape: &str) -> bool {
    let current = shape
        .rsplit(|c: char| c.is_whitespace() || is_operator(c))
        .next()
        .unwrap_or_default();
    if !current.is_empty() {
        return current.starts_with('-')
            && (current.ends_with('=')
                || (current.chars().count() == 2 && !current.starts_with("--")));
    }
    let before = shape.trim_end_matches([' ', '\t']);
    if before.len() == shape.len() {
        return false;
    }
    let previous = before
        .rsplit(|c: char| c.is_whitespace() || is_operator(c))
        .next()
        .unwrap_or_default();
    previous.len() > 1 && previous.starts_with('-')
}

/// Lit `<<[-] DELIM` à partir de `start` ; le texte de l'opérateur est copié dans `scan`.
fn read_heredoc_operator(
    chars: &[char],
    start: usize,
    scan: &mut Scan,
) -> Option<(Heredoc, usize)> {
    let mut j = start + 2;
    let strip_tabs = chars.get(j) == Some(&'-');
    if strip_tabs {
        j += 1;
    }
    while matches!(chars.get(j), Some(' ' | '\t')) {
        j += 1;
    }
    let first = *chars.get(j)?;
    let (delimiter, quoted, end) = if first == '\'' || first == '"' {
        let close = closing_quote(chars, j)?;
        let word: String = chars.get(j + 1..close)?.iter().collect();
        (word, true, close + 1)
    } else {
        let mut k = j;
        while let Some(&ch) = chars.get(k) {
            if ch.is_whitespace() || is_operator(ch) || matches!(ch, '<' | '>') {
                break;
            }
            k += 1;
        }
        let word: String = chars.get(j..k)?.iter().collect();
        (word, false, k)
    };
    if delimiter.is_empty() || delimiter.contains(['$', '`', '\\', '\'', '"']) {
        return None;
    }
    scan.without_heredocs
        .extend(chars.get(start..end)?.iter().copied());
    for ch in format!("<<{delimiter}").chars() {
        scan.shape.push(ch);
        scan.skeleton.push(ch);
    }
    Some((
        Heredoc {
            delimiter,
            quoted,
            strip_tabs,
        },
        end,
    ))
}

/// Saute le corps et la ligne de fin d'un heredoc ; renvoie la position qui suit, et si le corps
/// (délimiteur non cité) peut s'étendre en code.
fn skip_heredoc_body(chars: &[char], start: usize, heredoc: &Heredoc) -> Option<(usize, bool)> {
    let mut i = start;
    let mut expands = false;
    while i < chars.len() {
        let line_end = chars
            .get(i..)
            .and_then(|tail| tail.iter().position(|&c| c == '\n'))
            .map_or(chars.len(), |offset| i + offset);
        let line: String = chars.get(i..line_end).unwrap_or_default().iter().collect();
        let trimmed = line.trim_end_matches('\r');
        let candidate = if heredoc.strip_tabs {
            trimmed.trim_start_matches('\t')
        } else {
            trimmed
        };
        i = (line_end + 1).min(chars.len());
        if candidate == heredoc.delimiter {
            return Some((i, expands));
        }
        if !heredoc.quoted && line.contains(['$', '`', '\\']) {
            expands = true;
        }
    }
    None
}
