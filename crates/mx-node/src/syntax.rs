//! Défaut de TOML sans le texte fautif.

/// Ce que TOML refuse, avec la ligne et sans la recopier : un secret donné par erreur à la place
/// d'un fichier texte n'est pas affiché.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TomlFault {
    line: usize,
    error: Box<toml::de::Error>,
}

impl TomlFault {
    pub(crate) fn new(text: &str, mut error: toml::de::Error) -> Self {
        let before = error
            .span()
            .and_then(|span| text.as_bytes().get(..span.start))
            .unwrap_or_default();
        let line = before.iter().filter(|&&byte| byte == b'\n').count() + 1;
        error.set_input(None);
        Self {
            line,
            error: Box::new(error),
        }
    }

    /// Ligne du défaut, à partir de 1.
    #[must_use]
    pub fn line(&self) -> usize {
        self.line
    }
}

impl core::fmt::Display for TomlFault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "ligne {} : {}", self.line, self.error.message())
    }
}
