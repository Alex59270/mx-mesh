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

use std::collections::{BTreeMap, BTreeSet};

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
    #[error("contenu autre que l'enrôlement `{{0: 0}}` ou la révocation `{{0: 1, 1: horizon}}`")]
    UnknownContent,
    #[error("clé visée d'ordre faible : {0:?}")]
    WeakKey(PublicKey),
    #[error("clé visée illisible : {0:?}")]
    InvalidKey(PublicKey),
    #[error("clé visée : clé d'administration : {0:?}")]
    AdministrationKey(PublicKey),
    #[error("contrôle de la clé visée impossible : {0}")]
    Probe(OperationError),
    #[error("théâtre {found:?} au lieu de {expected:?}")]
    MismatchedTheatre { expected: String, found: String },
    #[error("ancre {found:?} au lieu de {expected:?}")]
    MismatchedAnchor {
        expected: BTreeSet<PublicKey>,
        found: BTreeSet<PublicKey>,
    },
}

/// Registre de clés d'un théâtre.
///
/// Ne retient que des opérations entrées par [`Registry::admit`] ou réunies par
/// [`Registry::merge`] : une violation est une
/// erreur et le registre reste inchangé. La validité est évaluée à la requête, pas à
/// l'entrée : l'état ne dépend pas de l'ordre de réception.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registry {
    theatre: String,
    anchor: BTreeSet<PublicKey>,
    /// Clé enrôlée, puis (auteur, HLC) de chacun de ses enrôlements.
    enrolments: BTreeMap<PublicKey, BTreeSet<(PublicKey, Hlc)>>,
    /// Clé révoquée, puis le plus petit horizon reçu.
    revocations: BTreeMap<PublicKey, Hlc>,
}

enum Content {
    Enrolment,
    Revocation(Hlc),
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
            enrolments: BTreeMap::new(),
            revocations: BTreeMap::new(),
        })
    }

    /// Fait entrer une opération d'enrôlement ou de révocation. Les `parents` sont ignorés.
    ///
    /// # Errors
    ///
    /// Une variante de [`RegistryError`] par contrôle d'entrée : théâtre, forme du nom,
    /// classe, priorité, auteur dans l'ancre, contenu, clé visée faible ou illisible, clé
    /// visée d'administration (enrôlement seulement : une révocation peut la viser).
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
        let content = check_content(op.payload())?;
        check_usable(target, name)?;
        match content {
            Content::Enrolment => {
                if self.anchor.contains(&target) {
                    return Err(RegistryError::AdministrationKey(target));
                }
                self.keep_enrolment(target, op.author(), op.hlc());
            }
            Content::Revocation(horizon) => self.keep_revocation(target, horizon),
        }
        Ok(())
    }

    /// Réunit les opérations de `other` à celles de `self` : commutatif, associatif,
    /// idempotent.
    ///
    /// # Errors
    ///
    /// [`RegistryError::MismatchedTheatre`] ou [`RegistryError::MismatchedAnchor`] si le
    /// théâtre ou l'ancre de `other` diffèrent ; `self` reste inchangé.
    pub fn merge(&mut self, other: &Self) -> Result<(), RegistryError> {
        if self.theatre != other.theatre {
            return Err(RegistryError::MismatchedTheatre {
                expected: self.theatre.clone(),
                found: other.theatre.clone(),
            });
        }
        if self.anchor != other.anchor {
            return Err(RegistryError::MismatchedAnchor {
                expected: self.anchor.clone(),
                found: other.anchor.clone(),
            });
        }
        for (target, enrolments) in &other.enrolments {
            for (author, hlc) in enrolments {
                self.keep_enrolment(*target, *author, *hlc);
            }
        }
        for (target, horizon) in &other.revocations {
            self.keep_revocation(*target, *horizon);
        }
        Ok(())
    }

    /// Vrai si `key` n'est pas une clé d'administration, n'est pas révoquée à `hlc`, et a
    /// au moins un enrôlement dont l'auteur n'était pas révoqué à l'HLC de cet enrôlement.
    ///
    /// Une clé est révoquée à `hlc` si elle a une révocation et que son plus petit horizon
    /// est 0 (même pour `hlc` 0) ou strictement inférieur à `hlc`.
    #[must_use]
    pub fn is_authorized(&self, key: &PublicKey, hlc: Hlc) -> bool {
        !self.anchor.contains(key)
            && !self.is_revoked_at(key, hlc)
            && self.enrolments.get(key).is_some_and(|enrolments| {
                enrolments
                    .iter()
                    .any(|(author, at)| !self.is_revoked_at(author, *at))
            })
    }

    fn keep_enrolment(&mut self, target: PublicKey, author: PublicKey, hlc: Hlc) {
        self.enrolments
            .entry(target)
            .or_default()
            .insert((author, hlc));
    }

    fn keep_revocation(&mut self, target: PublicKey, horizon: Hlc) {
        self.revocations
            .entry(target)
            .and_modify(|kept| *kept = (*kept).min(horizon))
            .or_insert(horizon);
    }

    fn is_revoked_at(&self, key: &PublicKey, hlc: Hlc) -> bool {
        self.revocations
            .get(key)
            .is_some_and(|horizon| *horizon == Hlc::from_raw(0) || hlc > *horizon)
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

fn check_content(payload: &[u8]) -> Result<Content, RegistryError> {
    let Value::Map(map) = Value::decode(payload).map_err(RegistryError::InvalidContent)? else {
        return Err(RegistryError::UnknownContent);
    };
    match (
        map.len(),
        map.get(&Value::Unsigned(0)),
        map.get(&Value::Unsigned(1)),
    ) {
        (1, Some(Value::Unsigned(0)), None) => Ok(Content::Enrolment),
        (2, Some(Value::Unsigned(1)), Some(Value::Unsigned(horizon))) => {
            Ok(Content::Revocation(Hlc::from_raw(*horizon)))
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
