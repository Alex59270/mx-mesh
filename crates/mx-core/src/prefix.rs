use alloc::borrow::ToOwned;
use alloc::string::String;
use core::str::FromStr;

use crate::{DataClass, EntityName, MAX_NAME_LEN};

const RESERVED_CELL: &str = "_mx";
const MAX_SEGMENTS: usize = 4;
const MAX_SEGMENT_LEN: usize = 64;

/// Longueur maximale du texte d'un préfixe relatif au théâtre, en octets.
///
/// Un nom d'entité complet compte le `/` initial, au moins un octet de théâtre et le `/`
/// qui précède le préfixe : il reste [`MAX_NAME_LEN`] moins 3 octets.
pub const MAX_PREFIX_LEN: usize = MAX_NAME_LEN.saturating_sub(3);

/// Préfixe d'entité relatif au théâtre, par segments complets.
///
/// Invariant, vérifié à la construction : chaîne vide pour tout le théâtre, ou de 1 à 4
/// segments `[a-z0-9_-]{1,64}` séparés par `/`, sans `/` initial ni final ; le premier
/// segment n'est pas `_mx` et le deuxième, s'il existe, vaut `obs` ou `state` ; aucun joker
/// et texte de [`MAX_PREFIX_LEN`] octets au plus. Les champs sont privés pour qu'aucun
/// préfixe invalide ne puisse exister.
///
/// Se construit par [`str::parse`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityPrefix {
    text: String,
}

impl EntityPrefix {
    /// Forme textuelle, sans `/` initial ni final ; vide pour tout le théâtre.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Vrai pour le préfixe vide, qui couvre tout le théâtre.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Vrai si l'entité est hors `_mx` et hors classe `order` et si ses segments relatifs au
    /// théâtre commencent par les segments complets du préfixe ; le préfixe vide couvre toute
    /// entité hors `_mx` et `order`.
    #[must_use]
    pub fn matches(&self, entity: &EntityName) -> bool {
        if entity.cell() == RESERVED_CELL || entity.class() == DataClass::Order {
            return false;
        }
        if self.text.is_empty() {
            return true;
        }
        let mut entity_segments = entity.relative_segments();
        self.text
            .split('/')
            .all(|segment| entity_segments.next() == Some(segment))
    }
}

impl FromStr for EntityPrefix {
    type Err = EntityPrefixError;

    fn from_str(prefix: &str) -> Result<Self, Self::Err> {
        if prefix.is_empty() {
            return Ok(Self {
                text: String::new(),
            });
        }
        let count = prefix.split('/').count();
        if count > MAX_SEGMENTS {
            return Err(EntityPrefixError::TooManySegments { count });
        }
        for (index, segment) in prefix.split('/').enumerate() {
            validate_segment(index, segment)?;
        }
        let len = prefix.len();
        if len > MAX_PREFIX_LEN {
            return Err(EntityPrefixError::TooLong { len });
        }
        Ok(Self {
            text: prefix.to_owned(),
        })
    }
}

fn validate_segment(index: usize, segment: &str) -> Result<(), EntityPrefixError> {
    let len = segment.len();
    if len == 0 {
        return Err(EntityPrefixError::EmptySegment { index });
    }
    if len > MAX_SEGMENT_LEN {
        return Err(EntityPrefixError::SegmentLength { index, len });
    }
    let allowed = |c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-');
    for character in segment.chars() {
        if matches!(character, '*' | '?' | '$' | '#') {
            return Err(EntityPrefixError::Wildcard { index, character });
        }
        if !allowed(character) {
            return Err(EntityPrefixError::InvalidCharacter { index, character });
        }
    }
    if index == 0 && segment == RESERVED_CELL {
        return Err(EntityPrefixError::ReservedCell);
    }
    if index == 1 {
        match segment {
            "obs" | "state" => {}
            "order" => return Err(EntityPrefixError::OrderClass),
            _ => return Err(EntityPrefixError::UnknownClass),
        }
    }
    Ok(())
}

/// Refus d'un préfixe d'entité mal formé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EntityPrefixError {
    #[error("{count} segments, au plus {MAX_SEGMENTS} permis")]
    TooManySegments {
        /// Nombre de segments fournis.
        count: usize,
    },
    #[error("préfixe de {len} octets, au plus {MAX_PREFIX_LEN} permis")]
    TooLong {
        /// Longueur du préfixe fourni, en octets.
        len: usize,
    },
    #[error("segment {index} vide")]
    EmptySegment {
        /// Position du segment, à partir de 0.
        index: usize,
    },
    #[error("segment {index} : {len} octets, au plus {MAX_SEGMENT_LEN} permis")]
    SegmentLength {
        /// Position du segment, à partir de 0.
        index: usize,
        /// Longueur du segment, en octets.
        len: usize,
    },
    #[error("segment {index} : joker {character:?} interdit")]
    Wildcard {
        /// Position du segment, à partir de 0.
        index: usize,
        /// Caractère joker refusé.
        character: char,
    },
    /// Un segment porte un caractère hors de `[a-z0-9_-]`.
    #[error("segment {index} : caractère {character:?} hors de [a-z0-9_-]")]
    InvalidCharacter {
        /// Position du segment, à partir de 0.
        index: usize,
        /// Caractère refusé.
        character: char,
    },
    #[error("le premier segment ne peut pas être la cellule réservée `_mx`")]
    ReservedCell,
    #[error("le deuxième segment ne peut pas être la classe `order`")]
    OrderClass,
    /// Le deuxième segment, position de la classe, n'est ni `obs` ni `state`.
    #[error("segment 1 : classe inconnue, obs ou state attendu")]
    UnknownClass,
}
