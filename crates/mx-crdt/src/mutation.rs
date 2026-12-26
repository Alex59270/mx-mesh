use alloc::vec::Vec;

use mx_core::{DataClass, EntityName, Value};

use crate::MutationError;

const SET: u64 = 0;
const ADD: u64 = 1;
const REMOVE: u64 = 2;
const PUT: u64 = 3;
const ADD_TO: u64 = 4;
const DROP_FROM: u64 = 5;
const REMOVE_KEY: u64 = 6;

/// Le tableau de la mutation : ses éléments sont l'étiquette et des chaînes d'octets opaques.
const MUTATION_DEPTH: usize = 1;

/// Contenu d'une opération `state`.
///
/// Sur le fil : `NoOp` est un contenu vide (celui d'une fusion de têtes) ; les autres sont un
/// tableau CBOR canonique `[étiquette, h'v']` : `Set(v)` (registre LWW) a l'étiquette 0,
/// `Add(v)` et `Remove(v)` (OR-set) les étiquettes 1 et 2. Les mutations d'OR-map portent la clé
/// touchée : `[3, h'k', h'v']` (`Put`), `[4, h'k', h'e']` (`AddTo`), `[5, h'k', h'e']`
/// (`DropFrom`) et `[6, h'k']` (`RemoveKey`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mutation {
    NoOp,
    Set(Vec<u8>),
    Add(Vec<u8>),
    Remove(Vec<u8>),
    Put { key: Vec<u8>, value: Vec<u8> },
    AddTo { key: Vec<u8>, element: Vec<u8> },
    DropFrom { key: Vec<u8>, element: Vec<u8> },
    RemoveKey { key: Vec<u8> },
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
            Self::Put { key, value } => Self::keyed(PUT, key, Some(value)),
            Self::AddTo { key, element } => Self::keyed(ADD_TO, key, Some(element)),
            Self::DropFrom { key, element } => Self::keyed(DROP_FROM, key, Some(element)),
            Self::RemoveKey { key } => Self::keyed(REMOVE_KEY, key, None),
        }
    }

    fn keyed(tag: u64, key: &[u8], value: Option<&[u8]>) -> Result<Vec<u8>, MutationError> {
        let mut items = alloc::vec![Value::Unsigned(tag), Value::Bytes(key.to_vec())];
        items.extend(value.map(|value| Value::Bytes(value.to_vec())));
        Ok(Value::Array(items).encode()?)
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
    /// [`MutationError::Codec`] si le contenu n'est pas du CBOR canonique, ou emboîte un
    /// conteneur dans le tableau de la mutation ;
    /// [`MutationError::UnknownTag`] pour une étiquette inconnue ;
    /// [`MutationError::Shape`] pour toute autre forme.
    pub fn decode(bytes: &[u8]) -> Result<Self, MutationError> {
        Self::decode_within(bytes, MUTATION_DEPTH)
    }

    pub(crate) fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, MutationError> {
        if bytes.is_empty() {
            return Ok(Self::NoOp);
        }
        let Value::Array(items) = Value::decode_within(bytes, depth)? else {
            return Err(MutationError::Shape);
        };
        match <[Value; 2]>::try_from(items) {
            Ok([Value::Unsigned(tag), Value::Bytes(value)]) => match tag {
                SET => Ok(Self::Set(value)),
                ADD => Ok(Self::Add(value)),
                REMOVE => Ok(Self::Remove(value)),
                REMOVE_KEY => Ok(Self::RemoveKey { key: value }),
                _ => Err(Self::refusal(tag)),
            },
            Ok([Value::Unsigned(tag), _]) => Err(Self::refusal(tag)),
            Ok(_) => Err(MutationError::Shape),
            Err(items) => match <[Value; 3]>::try_from(items) {
                Ok([Value::Unsigned(tag), Value::Bytes(key), Value::Bytes(value)]) => match tag {
                    PUT => Ok(Self::Put { key, value }),
                    ADD_TO => Ok(Self::AddTo {
                        key,
                        element: value,
                    }),
                    DROP_FROM => Ok(Self::DropFrom {
                        key,
                        element: value,
                    }),
                    _ => Err(Self::refusal(tag)),
                },
                Ok([Value::Unsigned(tag), _, _]) => Err(Self::refusal(tag)),
                _ => Err(MutationError::Shape),
            },
        }
    }

    fn refusal(tag: u64) -> MutationError {
        if matches!(
            tag,
            SET | ADD | REMOVE | PUT | ADD_TO | DROP_FROM | REMOVE_KEY
        ) {
            MutationError::Shape
        } else {
            MutationError::UnknownTag(tag)
        }
    }
}

/// Type CRDT d'une entité `state`, fixé par le préfixe du 4e segment de son nom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Register,
    Set,
    Map,
    MapSet,
}

impl Kind {
    pub(crate) fn of(entity: &EntityName) -> Self {
        let kind = entity.as_str().split('/').nth(4).unwrap_or_default();
        if kind.starts_with("set-") {
            Self::Set
        } else if kind.starts_with("mapset-") {
            Self::MapSet
        } else if kind.starts_with("map-") {
            Self::Map
        } else {
            Self::Register
        }
    }

    fn admits(self, mutation: &Mutation) -> bool {
        match mutation {
            Mutation::NoOp => true,
            Mutation::Set(_) => self == Self::Register,
            Mutation::Add(_) | Mutation::Remove(_) => self == Self::Set,
            Mutation::Put { .. } => self == Self::Map,
            Mutation::AddTo { .. } | Mutation::DropFrom { .. } => self == Self::MapSet,
            Mutation::RemoveKey { .. } => matches!(self, Self::Map | Self::MapSet),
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
