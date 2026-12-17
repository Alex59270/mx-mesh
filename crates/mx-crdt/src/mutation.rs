use alloc::vec::Vec;

use mx_core::{DataClass, EntityName, Value};

use crate::MutationError;

const SET: u64 = 0;

/// Contenu d'une opération `state` d'un registre LWW.
///
/// Sur le fil : `NoOp` est un contenu vide (celui d'une fusion de têtes) ; `Set(v)` est le
/// tableau CBOR canonique `[0, h'v']`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mutation {
    NoOp,
    Set(Vec<u8>),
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
            Self::Set(value) => Ok(Value::Array(alloc::vec![
                Value::Unsigned(SET),
                Value::Bytes(value.clone()),
            ])
            .encode()?),
        }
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
                Ok([Value::Unsigned(SET), Value::Bytes(value)]) => Ok(Self::Set(value)),
                Ok([Value::Unsigned(tag), _]) if tag != SET => Err(MutationError::UnknownTag(tag)),
                _ => Err(MutationError::Shape),
            },
            _ => Err(MutationError::Shape),
        }
    }
}

/// Contrôle le contenu d'une opération de `entity` avant son insertion : toute mutation d'une
/// entité `state` doit se lire ; le contenu d'une `obs` est opaque.
///
/// # Errors
///
/// Celles de [`Mutation::decode`], pour une entité `state`.
pub fn validate_payload(entity: &EntityName, payload: &[u8]) -> Result<(), MutationError> {
    match entity.class() {
        DataClass::State => Mutation::decode(payload).map(drop),
        _ => Ok(()),
    }
}
