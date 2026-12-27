//! Expression de clé d'un lien.

/// Longueur maximale d'une expression de clé de lien, en octets.
pub const MAX_KEY_LEN: usize = 32;

/// Expression de clé exacte d'un lien, la même aux deux bouts : des segments `[a-z0-9_-]` non
/// vides séparés par `/`, [`MAX_KEY_LEN`] octets au plus. Aucun motif générique ne passe.
///
/// Elle est lisible sur le fil : y mettre un nom neutre, ni entité ni identité de nœud. Le type
/// ne peut pas le vérifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkKey(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum KeyError {
    #[error("expression de clé de {len} octets, {MAX_KEY_LEN} au plus")]
    TooLong { len: usize },
    #[error("caractère {0:?} refusé dans une expression de clé de lien")]
    Character(char),
    #[error("segment vide dans l'expression de clé")]
    EmptySegment,
}

impl LinkKey {
    /// # Errors
    /// [`KeyError`] si le texte sort de la forme décrite sur le type.
    pub fn new(text: &str) -> Result<Self, KeyError> {
        if text.len() > MAX_KEY_LEN {
            return Err(KeyError::TooLong { len: text.len() });
        }
        let allowed = |c: char| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-' | '/');
        if let Some(refused) = text.chars().find(|c| !allowed(*c)) {
            return Err(KeyError::Character(refused));
        }
        if text.split('/').any(str::is_empty) {
            return Err(KeyError::EmptySegment);
        }
        Ok(Self(text.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
