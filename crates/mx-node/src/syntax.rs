//! Défaut de TOML sans le texte fautif.

use toml::de::{DeTable, DeValue};

use crate::LinkRank;

/// Ce que TOML refuse : la ligne et les clés, sans recopier la ligne ni la valeur fautive. Un nom
/// de clé inconnu, lui, est cité. Les textes repris du fichier sont échappés.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TomlFault {
    line: usize,
    /// Octet du défaut dans le texte.
    at: Option<usize>,
    link: Option<LinkRank>,
    message: String,
}

impl TomlFault {
    pub(crate) fn new(text: &str, mut error: toml::de::Error) -> Self {
        let at = error.span().map(|span| span.start);
        let before = at
            .and_then(|at| text.as_bytes().get(..at))
            .unwrap_or_default();
        let line = before.iter().filter(|&&byte| byte == b'\n').count() + 1;
        // Sans le texte, l'affichage est le message, puis les clés du défaut s'il les connaît.
        error.set_input(None);
        let shown = error.to_string();
        let keys = shown.strip_prefix(error.message()).unwrap_or_default();
        let message = format!("{} {}", without_value(error.message()), keys.trim())
            .trim_end()
            .to_owned();
        Self {
            line,
            at,
            link: None,
            message: escaped(&message),
        }
    }

    /// Note le lien de la liste `link` de `text` où le défaut se trouve, s'il y en a un.
    pub(crate) fn in_link(mut self, text: &str) -> Self {
        self.link = self.at.and_then(|at| link_at(text, at));
        self
    }

    /// Ligne du défaut, à partir de 1.
    #[must_use]
    pub fn line(&self) -> usize {
        self.line
    }
}

impl core::fmt::Display for TomlFault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "ligne {} : ", self.line)?;
        if let Some(link) = self.link {
            write!(f, "lien {link} : ")?;
        }
        f.write_str(&self.message)
    }
}

/// Le rang du lien de la liste `link` dont l'en-tête, une clé ou une valeur porte l'octet `at`.
fn link_at(text: &str, at: usize) -> Option<LinkRank> {
    let document = DeTable::parse(text).ok()?;
    let DeValue::Array(links) = document.get_ref().get("link")?.get_ref() else {
        return None;
    };
    let index = links.iter().position(|link| {
        let written = link.get_ref().as_table().is_some_and(|table| {
            let mut entries = table.iter();
            entries.any(|(key, value)| key.span().contains(&at) || value.span().contains(&at))
        });
        written || link.span().contains(&at)
    })?;
    Some(LinkRank(index.saturating_add(1)))
}

/// Écrit sous la forme `\n` ou `\u{…}` les caractères de contrôle, ceux du sens d'écriture et les
/// séparateurs de ligne et de paragraphe. Les autres restent tels quels.
fn escaped(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for character in text.chars() {
        let hidden = matches!(
            character,
            '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        );
        if hidden || character.is_control() {
            shown.extend(character.escape_default());
        } else {
            shown.push(character);
        }
    }
    shown
}

/// `serde` cite la valeur d'un type ou d'un domaine faux : seul ce qui était attendu est gardé.
fn without_value(message: &str) -> String {
    for kind in ["invalid type", "invalid value"] {
        if message.starts_with(kind) {
            // Le dernier : la valeur citée peut contenir la même suite.
            return message.rsplit_once(", expected ").map_or_else(
                || kind.to_owned(),
                |(_, expected)| format!("{kind}, expected {expected}"),
            );
        }
    }
    message.to_owned()
}
