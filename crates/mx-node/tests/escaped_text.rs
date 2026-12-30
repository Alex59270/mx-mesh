//! Les textes repris du fichier sont échappés dans les messages d'erreur.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;

use std::path::PathBuf;

use common::{empty_dir, key, rights_text, trial, write, ADMIN};
use mx_node::{Config, Rights};

/// Ce qu'un message dit d'une clé inconnue en tête du fichier de configuration, après la ligne 1.
const TOP: &str = "`, expected one of `journal`, `rights`, `matrix`, `cot`, `tak`, `transport`, \
                   `link`";

fn node_a() -> (PathBuf, String) {
    let dir = trial().join("a");
    let text = std::fs::read_to_string(dir.join("node.toml")).expect("configuration");
    (dir, text)
}

fn refusal(text: &str) -> String {
    let (dir, _) = node_a();
    Config::from_toml(text, dir).expect_err("refus").to_string()
}

/// Le refus de la configuration d'essai précédée de la clé `written`, notée comme en TOML.
fn unknown_key(written: &str) -> String {
    let (_, text) = node_a();
    refusal(&format!("\"{written}\" = 1\n{text}"))
}

fn said(key: &str) -> String {
    format!("configuration refusée, ligne 1 : unknown field `{key}{TOP}")
}

#[test]
fn an_unknown_key_with_a_line_break_is_escaped() {
    assert_eq!(unknown_key(r"a\nb"), said(r"a\nb"));
}

#[test]
fn an_unknown_key_with_a_terminal_escape_is_escaped() {
    assert_eq!(unknown_key(r"a\u001B[2Kb"), said(r"a\u{1b}[2Kb"));
}

#[test]
fn an_unknown_key_with_a_writing_direction_is_escaped() {
    assert_eq!(unknown_key(r"a\u202Eb"), said(r"a\u{202e}b"));
}

#[test]
fn every_escaped_character_and_its_neighbors() {
    let written =
        r"\u0000\u001F\u007F\u0080\u009F\u061C\u200E\u200F\u2028\u2029\u202A\u202E\u2066\u2069";
    let shown = r"\u{0}\u{1f}\u{7f}\u{80}\u{9f}\u{61c}\u{200e}\u{200f}\u{2028}\u{2029}\u{202a}\u{202e}\u{2066}\u{2069}";
    assert_eq!(unknown_key(written), said(shown));
    let kept = " ~\u{a0}é\u{61b}\u{61d}\u{200d}\u{2010}\u{2027}\u{202f}\u{2065}\u{206a}";
    assert_eq!(unknown_key(kept), said(kept));
}

#[test]
fn an_ordinary_unknown_key_keeps_its_message() {
    for written in ["surplus", "clé d'été"] {
        assert_eq!(unknown_key(written), said(written));
    }
}

#[test]
fn an_unknown_key_of_the_matrix_section_is_escaped() {
    let (_, text) = node_a();
    let added = "[matrix.node]\n\"a\\nb\" = 1\n";
    let refused = refusal(&text.replace("[matrix.node]\n", added));
    assert!(refused.contains(r"unknown field `a\nb`"), "{refused}");
    assert!(!refused.contains('\n'), "{refused}");
}

#[test]
fn an_unknown_key_in_a_listed_link_keeps_its_name_and_rank() {
    let (_, text) = node_a();
    let text = text.replace("[link]", "[[link]]") + "\n[[link]]\n\"a\\nb\" = 1\n";
    let refused = refusal(&text);
    let line = text.lines().count();
    let start = format!("configuration refusée, ligne {line} : lien 2 : unknown field `a\\nb`");
    assert!(refused.starts_with(&start), "{refused}");
    assert!(!refused.contains('\n'), "{refused}");
}

#[test]
fn a_refused_value_of_the_configuration_is_escaped() {
    let (_, text) = node_a();
    let value = r"x\n\u001B\u202E";
    for (from, to) in [
        ("journal.redb", format!("{value}/journal.redb")),
        ("cell = \"", format!("cell = \"{value}")),
    ] {
        let refused = refusal(&text.replacen(from, &to, 1));
        assert!(!refused.contains(['\n', '\u{1b}', '\u{202e}']), "{refused}");
        assert!(refused.contains('\\'), "{refused}");
    }
}

/// Le refus du fichier des droits `text`.
fn rights_refusal(text: &str) -> String {
    let path = empty_dir().join("rights.toml");
    write(&path, text);
    Rights::from_file(path).expect_err("refus").to_string()
}

#[test]
fn an_unknown_key_of_the_rights_file_is_escaped() {
    for (written, shown) in [
        (r"a\nb", r"a\nb"),
        (r"a\u001Bb", r"a\u{1b}b"),
        (r"a\u202Eb", r"a\u{202e}b"),
    ] {
        let text = rights_text(&[key(ADMIN)], &[]);
        let refused = rights_refusal(&format!("\"{written}\" = 1\n{text}"));
        let end = format!(
            ", ligne 1 : unknown field `{shown}`, expected one of `version`, `theatre`, \
             `anchor`, `operations`"
        );
        assert!(refused.ends_with(&end), "{refused}");
    }
}

#[test]
fn a_refused_value_of_the_rights_file_is_escaped() {
    let text = rights_text(&[key(ADMIN)], &[]);
    for written in [r"\n", r"\u001B", r"\u202E"] {
        let refused = rights_refusal(&text.replace("\"t1\"", &format!("\"t{written}\"")));
        assert!(!refused.contains(['\n', '\u{1b}', '\u{202e}']), "{refused}");
        assert!(refused.contains('\\'), "{refused}");
    }
}
