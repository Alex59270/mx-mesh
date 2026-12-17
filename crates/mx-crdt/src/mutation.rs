use alloc::vec::Vec;

use mx_core::{DataClass, EntityName, Value};

use crate::MutationError;

const SET: u64 = 0;
const ADD: u64 = 1;
const REMOVE: u64 = 2;

/// Contenu d'une opération `state`.
///
/// Sur le fil : `NoOp` est un contenu vide (celui d'une fusion de têtes) ; les autres sont un
/// tableau CBOR canonique `[étiquette, h'v']` : `Set(v)` (registre LWW) a l'étiquette 0,
/// `Add(v)` et `Remove(v)` (OR-set) les étiquettes 1 et 2.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mutation {
    NoOp,
    Set(Vec<u8>),
    Add(Vec<u8>),
    Remove(Vec<u8>),
}

impl Mutation {
    /// Forme canonique sur le fil.
    ///
    /// # Errors
    ///
    /// [`MutationError::Codec`] si l'encodage canonique échoue.
    pub fn encode(&self) -> Result<Vec<u8>, MutationError> {
        match self {
            Self::NoOp => Ok(Vec::new()),
            Self::Set(value) => Self::tagged(SET, value),
            Self::Add(value) => Self::tagged(ADD, value),
            Self::Remove(value) => Self::tagged(REMOVE, value),
        }
    }

    fn tagged(tag: u64, value: &[u8]) -> Result<Vec<u8>, MutationError> {
        Ok(Value::Array(alloc::vec![
            Value::Unsigned(tag),
            Value::Bytes(value.to_vec()),
        ])
        .encode()?)
    }

    /// Lit une mutation sous sa forme canonique, et sous aucune autre.
    ///
    /// # Errors
    ///
    /// [`MutationError::Codec`] si le contenu n'est pas du CBOR canonique ;
    /// [`MutationError::UnknownTag`] pour une étiquette inconnue ;
    /// [`MutationError::Shape`] pour toute autre forme.
    pub fn decode(bytes: &[u8]) -> Result<Self, MutationError> {
        if bytes.is_empty() {
            return Ok(Self::NoOp);
        }
        match Value::decode(bytes)? {
            Value::Array(items) => match <[Value; 2]>::try_from(items) {
                Ok([Value::Unsigned(tag @ (SET | ADD | REMOVE)), Value::Bytes(value)]) => {
                    Ok(match tag {
                        SET => Self::Set(value),
                        ADD => Self::Add(value),
                        _ => Self::Remove(value),
                    })
                }
                Ok([Value::Unsigned(tag), _]) if !matches!(tag, SET | ADD | REMOVE) => {
                    Err(MutationError::UnknownTag(tag))
                }
                _ => Err(MutationError::Shape),
            },
            _ => Err(MutationError::Shape),
        }
    }
}

/// Type CRDT d'une entité `state`, fixé par le préfixe du 4e segment de son nom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Register,
    Set,
}

impl Kind {
    pub(crate) fn of(entity: &EntityName) -> Self {
        let kind = entity.as_str().split('/').nth(4).unwrap_or_default();
        if kind.starts_with("set-") {
            Self::Set
        } else {
            Self::Register
        }
    }

    fn admits(self, mutation: &Mutation) -> bool {
        match mutation {
            Mutation::NoOp => true,
            Mutation::Set(_) => self == Self::Register,
            Mutation::Add(_) | Mutation::Remove(_) => self == Self::Set,
        }
    }
}

/// Contrôle le contenu d'une opération de `entity` avant son insertion : toute mutation d'une
/// entité `state` doit se lire et appartenir au type fixé par son nom ; le contenu d'une `obs`
/// est opaque.
///
/// # Errors
///
/// Celles de [`Mutation::decode`], pour une entité `state` ;
/// [`MutationError::WrongType`] si l'étiquette n'est pas celle du type du nom.
pub fn validate_payload(entity: &EntityName, payload: &[u8]) -> Result<(), MutationError> {
    match entity.class() {
        DataClass::State => {
            let mutation = Mutation::decode(payload)?;
            if Kind::of(entity).admits(&mutation) {
                Ok(())
            } else {
                Err(MutationError::WrongType)
            }
        }
        _ => Ok(()),
    }
}
