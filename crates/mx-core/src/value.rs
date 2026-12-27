//! Valeurs génériques et leur forme canonique.

use alloc::borrow::ToOwned;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use minicbor::data::Type;
use minicbor::decode::Decoder;

use crate::CodecError;

/// Profondeur maximale d'une valeur générique, au décodage comme à l'encodage.
///
/// Un scalaire est à la profondeur 0 ; un tableau ou une map, à 1 plus la plus grande
/// profondeur de ses éléments, clés comprises, et à 1 s'il est vide : `[[5]]` est à 2. La
/// borne fait partie du format sur le fil.
pub const MAX_DEPTH: usize = 32;

/// Valeur CBOR générique des contenus définis par mx : ni flottant ni étiquette.
///
/// Une valeur plus profonde que [`MAX_DEPTH`] se construit, mais ne s'encode pas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Unsigned(u64),
    /// Entier strictement négatif : `Negative(n)` vaut `-1 - n`.
    Negative(u64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Value>),
    Map(Map),
    Bool(bool),
    Null,
}

impl Value {
    /// Forme canonique de la valeur.
    ///
    /// # Errors
    ///
    /// [`CodecError::TooDeep`] si la profondeur de la valeur dépasse [`MAX_DEPTH`].
    pub fn encode(&self) -> Result<Vec<u8>, CodecError> {
        if !self.fits(MAX_DEPTH) {
            return Err(CodecError::TooDeep);
        }
        Ok(self.bytes())
    }

    /// Vrai si la profondeur ne dépasse pas `depth`. La récursion s'arrête là, quelle que
    /// soit la valeur.
    fn fits(&self, depth: usize) -> bool {
        match self {
            Self::Array(items) => depth
                .checked_sub(1)
                .is_some_and(|depth| items.iter().all(|item| item.fits(depth))),
            Self::Map(map) => depth.checked_sub(1).is_some_and(|depth| {
                map.0
                    .values()
                    .all(|(key, value)| key.fits(depth) && value.fits(depth))
            }),
            _ => true,
        }
    }

    /// Forme canonique, sans contrôle de profondeur : sert à ranger les clés d'une
    /// map, avant que [`encode`](Value::encode) ne juge la valeur entière, et à encoder une
    /// opération, dont la valeur a une profondeur fixe de 2.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out);
        out
    }

    /// Décode une valeur donnée sous sa forme canonique, et sous aucune autre : l'entrée
    /// entière doit se ré-encoder à l'identique.
    ///
    /// # Errors
    ///
    /// [`CodecError::NonCanonical`] si les octets ne sont pas la forme canonique de la
    /// valeur lue (taille non minimale, clés non triées ou en double, longueur indéfinie,
    /// flottant, étiquette, `undefined` ou autre valeur simple que les booléens et `null`,
    /// octets en trop) ; [`CodecError::TooDeep`] dès qu'un conteneur ouvre une profondeur
    /// au-delà de [`MAX_DEPTH`], sans lire la suite ; [`CodecError::Malformed`] s'ils ne se
    /// lisent pas comme du CBOR (entrée vide, type admis coupé, texte non UTF-8, tête
    /// réservée, `break` isolé). Un type exclu est refusé sur sa tête, coupé ou non.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        Self::decode_within(bytes, MAX_DEPTH)
    }

    /// Comme [`decode`](Value::decode), sous la borne d'un appelant qui connaît la forme
    /// attendue : la récursion, donc la pile, s'arrête à `depth`, ramenée à [`MAX_DEPTH`] si
    /// elle la dépasse.
    ///
    /// # Errors
    ///
    /// Celles de [`decode`](Value::decode), [`CodecError::TooDeep`] dès qu'un conteneur ouvre
    /// une profondeur au-delà de la borne : une entrée trop profonde donne cette erreur avant
    /// toute autre que sa suite aurait donnée.
    pub fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, CodecError> {
        let value = Self::read(&mut Decoder::new(bytes), depth.min(MAX_DEPTH))?;
        if value.bytes() != bytes {
            return Err(CodecError::NonCanonical);
        }
        Ok(value)
    }

    /// `depth` : nombre de tableaux et de maps qui peuvent encore s'ouvrir.
    fn read(d: &mut Decoder<'_>, depth: usize) -> Result<Self, CodecError> {
        Ok(match d.datatype().map_err(malformed)? {
            Type::U8 | Type::U16 | Type::U32 | Type::U64 => {
                Self::Unsigned(d.u64().map_err(malformed)?)
            }
            Type::I8 | Type::I16 | Type::I32 | Type::I64 | Type::Int => {
                let n = i128::from(d.int().map_err(malformed)?);
                let magnitude = (-1_i128).checked_sub(n).and_then(|m| u64::try_from(m).ok());
                Self::Negative(magnitude.ok_or(CodecError::Malformed)?)
            }
            Type::Bytes => Self::Bytes(d.bytes().map_err(malformed)?.to_vec()),
            Type::String => Self::Text(d.str().map_err(malformed)?.to_owned()),
            Type::Array => {
                let depth = depth.checked_sub(1).ok_or(CodecError::TooDeep)?;
                let len = d.array().map_err(malformed)?.ok_or(CodecError::Malformed)?;
                // Rien n'est réservé d'avance : la longueur annoncée peut mentir.
                let mut items = Vec::new();
                for _ in 0..len {
                    items.push(Self::read(d, depth)?);
                }
                Self::Array(items)
            }
            Type::Map => {
                let depth = depth.checked_sub(1).ok_or(CodecError::TooDeep)?;
                let len = d.map().map_err(malformed)?.ok_or(CodecError::Malformed)?;
                let mut map = Map::new();
                for _ in 0..len {
                    let key = Self::read(d, depth)?;
                    map.insert(key, Self::read(d, depth)?);
                }
                Self::Map(map)
            }
            Type::Bool => Self::Bool(d.bool().map_err(malformed)?),
            Type::Null => {
                d.null().map_err(malformed)?;
                Self::Null
            }
            // Formes CBOR bien formées que la forme canonique exclut.
            Type::Undefined
            | Type::Simple
            | Type::F16
            | Type::F32
            | Type::F64
            | Type::Tag
            | Type::BytesIndef
            | Type::StringIndef
            | Type::ArrayIndef
            | Type::MapIndef => return Err(CodecError::NonCanonical),
            _ => return Err(CodecError::Malformed),
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Unsigned(n) => head(out, UNSIGNED, *n),
            Self::Negative(n) => head(out, NEGATIVE, *n),
            Self::Bytes(bytes) => {
                head(out, BYTES, length(bytes.len()));
                out.extend_from_slice(bytes);
            }
            Self::Text(text) => {
                head(out, TEXT, length(text.len()));
                out.extend_from_slice(text.as_bytes());
            }
            Self::Array(items) => {
                head(out, ARRAY, length(items.len()));
                for item in items {
                    item.write(out);
                }
            }
            Self::Map(map) => {
                head(out, MAP, length(map.len()));
                for (key, (_, value)) in &map.0 {
                    out.extend_from_slice(key);
                    value.write(out);
                }
            }
            Self::Bool(false) => out.push(0xf4),
            Self::Bool(true) => out.push(0xf5),
            Self::Null => out.push(0xf6),
        }
    }
}

fn malformed(_: minicbor::decode::Error) -> CodecError {
    CodecError::Malformed
}

/// Map à clés uniques, rangées dans l'ordre de leur forme canonique (RFC 8949 §4.2.1) :
/// l'ordre d'insertion ne se voit pas.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Map(BTreeMap<Vec<u8>, (Value, Value)>);

impl Map {
    pub fn new() -> Self {
        Self::default()
    }

    /// Associe `value` à `key` et rend la valeur remplacée, s'il y en avait une.
    ///
    /// La clé passe par `bytes`, dont la récursion n'est pas bornée : une clé très profonde,
    /// construite localement, peut saturer la pile.
    pub fn insert(&mut self, key: Value, value: Value) -> Option<Value> {
        self.0
            .insert(key.bytes(), (key, value))
            .map(|(_, replaced)| replaced)
    }

    /// La clé passe par `bytes`, dont la récursion n'est pas bornée : une clé très profonde,
    /// construite localement, peut saturer la pile.
    pub fn get(&self, key: &Value) -> Option<&Value> {
        self.0.get(&key.bytes()).map(|(_, value)| value)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl FromIterator<(Value, Value)> for Map {
    fn from_iter<I: IntoIterator<Item = (Value, Value)>>(entries: I) -> Self {
        let mut map = Self::new();
        for (key, value) in entries {
            map.insert(key, value);
        }
        map
    }
}

const UNSIGNED: u8 = 0x00;
const NEGATIVE: u8 = 0x20;
const BYTES: u8 = 0x40;
const TEXT: u8 = 0x60;
const ARRAY: u8 = 0x80;
const MAP: u8 = 0xa0;

fn length(len: usize) -> u64 {
    let mut be = [0; 8];
    for (to, from) in be.iter_mut().rev().zip(len.to_be_bytes().iter().rev()) {
        *to = *from;
    }
    u64::from_be_bytes(be)
}

fn head(out: &mut Vec<u8>, major: u8, argument: u64) {
    if let Ok(byte) = u8::try_from(argument) {
        if byte < 24 {
            out.push(major | byte);
        } else {
            out.extend([major | 24, byte]);
        }
    } else if let Ok(word) = u16::try_from(argument) {
        out.push(major | 25);
        out.extend(word.to_be_bytes());
    } else if let Ok(word) = u32::try_from(argument) {
        out.push(major | 26);
        out.extend(word.to_be_bytes());
    } else {
        out.push(major | 27);
        out.extend(argument.to_be_bytes());
    }
}
