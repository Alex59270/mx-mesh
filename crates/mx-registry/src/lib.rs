//! Registre de clés d'un théâtre : enrôlements et révocations signés par
//! une clé d'administration de l'ancre de confiance, horizon de révocation, et deux
//! requêtes : autorisation d'une clé à un HLC donné ([`Registry::is_authorized`]) et
//! recherche des clés enrôlées correspondant à une empreinte d'auteur
//! ([`Registry::author_candidates`]).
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
    AuthorFingerprint, CodecError, DataClass, EntityName, Hlc, NameError, Priority, PublicKey,
    Value, VerifiedOp,
};
use mx_crypto::{author_fingerprint, key_fingerprint, KeyError, KeyFingerprint, UsableKey};

/// Cellule réservée aux opérations de registre.
pub const RESERVED_CELL: &str = "_mx";
const KEY_TYPE: &str = "key";

const MAX_THEATRE_LEN: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RegistryError {
    #[error("théâtre refusé : {0}")]
    InvalidTheatre(NameError),
    #[error("théâtre de {found} octets au lieu de {max} au plus")]
    TheatreTooLong { max: usize, found: usize },
    #[error("théâtre {found:?} au lieu de {expected:?}")]
    ForeignTheatre { expected: String, found: String },
    #[error("nom hors de `/{{théâtre}}/_mx/state/key/{{16 hexadécimaux minuscules}}` : {0:?}")]
    MalformedName(EntityName),
    #[error("classe {0:?} au lieu de `state`")]
    WrongClass(DataClass),
    #[error("priorité {0:?} au lieu de `Flash`")]
    WrongPriority(Priority),
    #[error("auteur hors de l'ancre : {0:?}")]
    AuthorOutsideAnchor(PublicKey),
    #[error("contenu illisible : {0}")]
    InvalidContent(CodecError),
    #[error(
        "contenu autre que l'enrôlement `{{0: 0, 2: clé}}` ou la révocation `{{0: 1, 1: horizon, 2: clé}}` : {0:?}"
    )]
    UnknownContent(Value),
    #[error("la clé {key:?} du contenu n'a pas l'empreinte du nom {name:?}")]
    KeyMismatch { name: EntityName, key: PublicKey },
    #[error("clé visée refusée : {0}")]
    Key(#[from] KeyError),
    #[error("clé visée : clé d'administration : {0:?}")]
    AdministrationKey(PublicKey),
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
    Enrolment(PublicKey),
    Revocation(PublicKey, Hlc),
}

impl Content {
    fn key(&self) -> PublicKey {
        match self {
            Self::Enrolment(key) | Self::Revocation(key, _) => *key,
        }
    }
}

impl Registry {
    /// Registre vide du théâtre, d'ancre `anchor`.
    ///
    /// Les clés de `anchor` ne sont pas contrôlées par [`UsableKey`] à la construction.
    ///
    /// # Errors
    ///
    /// [`RegistryError::TheatreTooLong`] si `theatre` dépasse 8 octets (contrôlé avant
    /// [`RegistryError::InvalidTheatre`]) ; [`RegistryError::InvalidTheatre`] si `theatre`
    /// n'est pas un segment valide (`[a-z0-9_-]{1,8}`).
    pub fn new(
        theatre: &str,
        anchor: impl IntoIterator<Item = PublicKey>,
    ) -> Result<Self, RegistryError> {
        if theatre.len() > MAX_THEATRE_LEN {
            return Err(RegistryError::TheatreTooLong {
                max: MAX_THEATRE_LEN,
                found: theatre.len(),
            });
        }
        // Seul le théâtre est jugé ici : l'empreinte est un remplissage.
        let probe = key_fingerprint(&PublicKey([0; 32]));
        format!("/{theatre}/{RESERVED_CELL}/state/{KEY_TYPE}/{probe}")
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
    /// Nom, classe, priorité, auteur et contenu attendus : `docs/FORMAT.md` §9.
    ///
    /// # Errors
    ///
    /// Une variante de [`RegistryError`] par contrôle d'entrée, dans cet ordre :
    /// [`RegistryError::ForeignTheatre`], [`RegistryError::MalformedName`],
    /// [`RegistryError::WrongClass`], [`RegistryError::WrongPriority`],
    /// [`RegistryError::AuthorOutsideAnchor`], [`RegistryError::InvalidContent`] ou
    /// [`RegistryError::UnknownContent`], [`RegistryError::KeyMismatch`],
    /// [`RegistryError::Key`] (clé visée faible ou illisible) et
    /// [`RegistryError::AdministrationKey`] (enrôlement seulement : une révocation peut la
    /// viser).
    pub fn admit(&mut self, op: &VerifiedOp) -> Result<(), RegistryError> {
        let op = op.op();
        let name = op.id();
        if name.theatre() != self.theatre {
            return Err(RegistryError::ForeignTheatre {
                expected: self.theatre.clone(),
                found: name.theatre().to_owned(),
            });
        }
        let fingerprint =
            name_fingerprint(name).ok_or_else(|| RegistryError::MalformedName(name.clone()))?;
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
        let target = content.key();
        if key_fingerprint(&target) != fingerprint {
            return Err(RegistryError::KeyMismatch {
                name: name.clone(),
                key: target,
            });
        }
        check_usable(target)?;
        match content {
            Content::Enrolment(_) => {
                if self.anchor.contains(&target) {
                    return Err(RegistryError::AdministrationKey(target));
                }
                self.keep_enrolment(target, op.author(), op.hlc());
            }
            Content::Revocation(_, horizon) => self.keep_revocation(target, horizon),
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

    /// Vrai si `key` est une clé d'administration de l'ancre : connue du registre, mais jamais
    /// autorisée à écrire hors de la cellule réservée.
    #[must_use]
    pub fn is_anchor(&self, key: &PublicKey) -> bool {
        self.anchor.contains(key)
    }

    /// Clés enrôlées dont l'empreinte d'auteur est `fingerprint`, en ordre croissant ; vide si
    /// aucune. Révocations et horizons ne sont pas consultés : l'autorisation reste à
    /// [`Registry::is_authorized`].
    #[must_use]
    pub fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey> {
        self.enrolments
            .keys()
            .filter(|key| author_fingerprint(key) == fingerprint)
            .copied()
            .collect()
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

/// Empreinte lue dans un nom `/{théâtre}/_mx/{classe}/key/{empreinte}`.
fn name_fingerprint(name: &EntityName) -> Option<KeyFingerprint> {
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
    KeyFingerprint::from_hex(id)
}

fn check_content(payload: &[u8]) -> Result<Content, RegistryError> {
    let value = Value::decode(payload).map_err(RegistryError::InvalidContent)?;
    let Value::Map(map) = &value else {
        return Err(RegistryError::UnknownContent(value));
    };
    let key = match map.get(&Value::Unsigned(2)) {
        Some(Value::Bytes(bytes)) => <[u8; 32]>::try_from(bytes.as_slice()).ok().map(PublicKey),
        _ => None,
    };
    match (
        key,
        map.len(),
        map.get(&Value::Unsigned(0)),
        map.get(&Value::Unsigned(1)),
    ) {
        (Some(key), 2, Some(Value::Unsigned(0)), None) => Ok(Content::Enrolment(key)),
        (Some(key), 3, Some(Value::Unsigned(1)), Some(Value::Unsigned(horizon))) => {
            Ok(Content::Revocation(key, Hlc::from_raw(*horizon)))
        }
        _ => Err(RegistryError::UnknownContent(value)),
    }
}

fn check_usable(key: PublicKey) -> Result<(), RegistryError> {
    UsableKey::try_from(key)?;
    Ok(())
}
