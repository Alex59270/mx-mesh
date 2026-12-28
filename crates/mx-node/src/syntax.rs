//! Défaut de TOML sans le texte fautif.

/// Ce que TOML refuse : la ligne et les clés, sans recopier la ligne ni la valeur fautive. Un nom
/// de clé inconnu, lui, est cité.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TomlFault {
    line: usize,
    message: String,
}

impl TomlFault {
    pub(crate) fn new(text: &str, mut error: toml::de::Error) -> Self {
        let before = error
            .span()
            .and_then(|span| text.as_bytes().get(..span.start))
            .unwrap_or_default();
        let line = before.iter().filter(|&&byte| byte == b'\n').count() + 1;
        // Sans le texte, l'affichage est le message, puis les clés du défaut s'il les connaît.
        error.set_input(None);
        let shown = error.to_string();
        let keys = shown.strip_prefix(error.message()).unwrap_or_default();
        let message = format!("{} {}", without_value(error.message()), keys.trim())
            .trim_end()
            .to_owned();
        Self { line, message }
    }

    /// Ligne du défaut, à partir de 1.
    #[must_use]
    pub fn line(&self) -> usize {
        self.line
    }
}

impl core::fmt::Display for TomlFault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "ligne {} : {}", self.line, self.message)
    }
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
