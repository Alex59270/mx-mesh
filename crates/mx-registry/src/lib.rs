//! Registre de clés d'un théâtre : enrôlements et révocations signés par
//! une clé d'administration de l'ancre de confiance, horizon de révocation, et une seule
//! requête : « la clé K est-elle autorisée pour une opération d'HLC h ? ».
//!
//! Bibliothèque pure du cœur, sans entrées-sorties ; dépend de `mx-core` et de
//! `mx-crypto`. Le registre ne fait que croître et sa fusion est une union. Aucune logique
//! de commandement : la classe `order` reste vide.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::unreachable,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::as_conversions
    )
)]

use std::collections::BTreeSet;

use mx_core::{
    CodecError, DataClass, EntityName, Envelope, Hlc, NameError, Operation, OperationError,
    Priority, PublicKey, Signature, Value, VerifiedOp,
};
use mx_crypto::{open, OpenError};

const RESERVED_CELL: &str = "_mx";
const KEY_TYPE: &str = "key";

// Identifiant de remplissage : seul le théâtre est jugé par `EntityName` dans `Registry::new`.
const PROBE_TARGET: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RegistryError {
    #[error("théâtre refusé : {0}")]
    InvalidTheatre(NameError),
    #[error("théâtre {found:?} au lieu de {expected:?}")]
    ForeignTheatre { expected: String, found: String },
    #[error("nom hors de `/{{théâtre}}/_mx/state/key/{{64 hexadécimaux minuscules}}` : {0:?}")]
    MalformedName(EntityName),
    #[error("classe {0:?} au lieu de `state`")]
    WrongClass(DataClass),
    #[error("priorité {0:?} au lieu de `Flash`")]
    WrongPriority(Priority),
    #[error("auteur hors de l'ancre : {0:?}")]
    AuthorOutsideAnchor(PublicKey),
    #[error("contenu illisible : {0}")]
    InvalidContent(CodecError),
    #[error("contenu autre que l'enrôlement `{{0: 0}}`")]
    UnknownContent,
    #[error("clé visée d'ordre faible : {0:?}")]
    WeakKey(PublicKey),
    #[error("clé visée illisible : {0:?}")]
    InvalidKey(PublicKey),
    #[error("clé visée : clé d'administration : {0:?}")]
    AdministrationKey(PublicKey),
    #[error("contrôle de la clé visée impossible : {0}")]
    Probe(OperationError),
}

/// Registre de clés d'un théâtre.
///
/// Ne retient que des enrôlements entrés par [`Registry::admit`] : une violation est une
/// erreur et le registre reste inchangé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registry {
    theatre: String,
    anchor: BTreeSet<PublicKey>,
    enrolled: BTreeSet<PublicKey>,
}

impl Registry {
    /// Registre vide du théâtre, d'ancre `anchor`.
    ///
    /// # Errors
    ///
    /// [`RegistryError::InvalidTheatre`] si `theatre` n'est pas un segment de nom
    /// (`[a-z0-9_-]{1,64}`).
    pub fn new(
        theatre: &str,
        anchor: impl IntoIterator<Item = PublicKey>,
    ) -> Result<Self, RegistryError> {
        format!("/{theatre}/{RESERVED_CELL}/state/{KEY_TYPE}/{PROBE_TARGET}")
            .parse::<EntityName>()
            .map_err(RegistryError::InvalidTheatre)?;
        Ok(Self {
            theatre: theatre.to_owned(),
            anchor: anchor.into_iter().collect(),
            enrolled: BTreeSet::new(),
        })
    }

    /// Fait entrer une opération d'enrôlement. Les `parents` sont ignorés.
    ///
    /// # Errors
    ///
    /// Une variante de [`RegistryError`] par contrôle d'entrée : théâtre, forme du nom,
    /// classe, priorité, auteur dans l'ancre, contenu, clé visée faible ou illisible, clé
    /// visée d'administration.
    pub fn admit(&mut self, op: &VerifiedOp) -> Result<(), RegistryError> {
        let op = op.op();
        let name = op.id();
        if name.theatre() != self.theatre {
            return Err(RegistryError::ForeignTheatre {
                expected: self.theatre.clone(),
                found: name.theatre().to_owned(),
            });
        }
        let target = target_key(name).ok_or_else(|| RegistryError::MalformedName(name.clone()))?;
        if op.class() != DataClass::State {
            return Err(RegistryError::WrongClass(op.class()));
        }
        if op.priority() != Priority::Flash {
            return Err(RegistryError::WrongPriority(op.priority()));
        }
        if !self.anchor.contains(&op.author()) {
            return Err(RegistryError::AuthorOutsideAnchor(op.author()));
        }
        check_content(op.payload())?;
        check_usable(target, name)?;
        if self.anchor.contains(&target) {
            return Err(RegistryError::AdministrationKey(target));
        }
        self.enrolled.insert(target);
        Ok(())
    }

    /// Vrai si `key` a été enrôlée. Faux pour une clé d'administration, qui ne peut pas l'être.
    #[must_use]
    pub fn is_authorized(&self, key: &PublicKey, _hlc: Hlc) -> bool {
        self.enrolled.contains(key)
    }
}

/// Clé visée par un nom `/{théâtre}/_mx/{classe}/key/{64 hexadécimaux minuscules}`.
fn target_key(name: &EntityName) -> Option<PublicKey> {
    let mut parts = name.as_str().split('/').skip(1);
    let (_, Some(RESERVED_CELL), _, Some(KEY_TYPE), Some(id), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    let digits = id.as_bytes();
    if digits.len() != 64
        || !digits
            .iter()
            .all(|d| matches!(d, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    let mut key = [0; 32];
    let (pairs, _) = digits.as_chunks::<2>();
    for (byte, pair) in key.iter_mut().zip(pairs) {
        let pair = std::str::from_utf8(pair).ok()?;
        *byte = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(PublicKey(key))
}

fn check_content(payload: &[u8]) -> Result<(), RegistryError> {
    match Value::decode(payload).map_err(RegistryError::InvalidContent)? {
        Value::Map(map)
            if map.len() == 1 && map.get(&Value::Unsigned(0)) == Some(&Value::Unsigned(0)) =>
        {
            Ok(())
        }
        _ => Err(RegistryError::UnknownContent),
    }
}

/// `mx-crypto` n'expose pas de test de clé faible : la clé visée est jugée par `open`, qui
/// la refuse avant toute vérification de signature.
fn check_usable(key: PublicKey, name: &EntityName) -> Result<(), RegistryError> {
    let probe = Operation::new(
        name.clone(),
        Vec::new(),
        Hlc::from_raw(0),
        key,
        Priority::Flash,
        Vec::new(),
    )
    .map_err(RegistryError::Probe)?;
    match open(Envelope::Unit {
        op: probe,
        signature: Signature([0; 64]),
    }) {
        Err(OpenError::WeakPublicKey(_)) => Err(RegistryError::WeakKey(key)),
        Err(OpenError::InvalidPublicKey(_)) => Err(RegistryError::InvalidKey(key)),
        _ => Ok(()),
    }
}
