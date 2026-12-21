//! Registre de clés d'un théâtre : enrôlements et révocations signés par une clé
//! d'administration de l'ancre de confiance, horizon de révocation, constructeurs purs de la
//! cellule réservée `_mx` et requêtes sur les clés connues ([`Registry::is_authorized`],
//! [`Registry::is_anchor`], [`Registry::knows_author`] et [`Registry::author_candidates`], qui
//! inclut les clés enrôlées et celles de l'ancre).
//!
//! Bibliothèque pure du cœur, sans entrées-sorties ; dépend de `mx-core` et de
//! `mx-crypto`. Le registre ne fait que croître et sa fusion est une union. Aucune logique
//! de commandement : la classe `order` reste vide.
#![no_std]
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

extern crate alloc;

use alloc::borrow::ToOwned;
use alloc::collections::btree_map::Entry;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use mx_core::{
    AuthorFingerprint, CodecError, DataClass, EntityName, Hlc, Map, NameError, Priority, PublicKey,
    Value, VerifiedOp,
};
use mx_crypto::{
    author_fingerprint, key_fingerprint, registry_fingerprint, KeyError, KeyFingerprint, UsableKey,
};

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
        "contenu autre que l'enrôlement `{{0: 0, 2: clé}}`, l'enrôlement expirant `{{0: 0, 2: clé, 3: expires_at}}` ou la révocation `{{0: 1, 1: horizon, 2: clé}}` : {0:?}"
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
    /// Clé enrôlée, puis (auteur, HLC, expiration) de chacun de ses enrôlements.
    enrolments: BTreeMap<PublicKey, BTreeSet<(PublicKey, Hlc, Option<Hlc>)>>,
    /// Clé révoquée, puis le plus petit horizon reçu.
    revocations: BTreeMap<PublicKey, Hlc>,
}

/// Empreinte du registre : 32 octets, SHA-256 de `"mx/v1/registry-fp"` suivi de l'encodage
/// CBOR canonique de son contenu (docs/FORMAT.md §11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RegistryFingerprint([u8; 32]);

impl RegistryFingerprint {
    /// Construit une empreinte à partir de ses 32 octets.
    #[must_use]
    pub fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Mise à jour pré-validée par [`Registry::validate`], applicable en place par
/// [`Registry::apply`] sans cloner le registre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegistryUpdate(UpdateKind);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpdateKind {
    Enrolment {
        target: PublicKey,
        author: PublicKey,
        hlc: Hlc,
        expires_at: Option<Hlc>,
    },
    Revocation {
        target: PublicKey,
        horizon: Hlc,
    },
}

enum Content {
    Enrolment(PublicKey, Option<Hlc>),
    Revocation(PublicKey, Hlc),
}

impl Content {
    fn key(&self) -> PublicKey {
        match self {
            Self::Enrolment(key, _) | Self::Revocation(key, _) => *key,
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
        // Seul le théâtre est jugé ici : la clé nulle sert de remplissage.
        key_entity_name(theatre, &PublicKey([0; 32]))?;
        Ok(Self {
            theatre: theatre.to_owned(),
            anchor: anchor.into_iter().collect(),
            enrolments: BTreeMap::new(),
            revocations: BTreeMap::new(),
        })
    }

    /// Valide une opération d'enrôlement ou de révocation sans modifier le registre. Les `parents`
    /// sont ignorés.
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
    pub fn validate(&self, op: &VerifiedOp) -> Result<RegistryUpdate, RegistryError> {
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
            Content::Enrolment(_, expires_at) => {
                if self.anchor.contains(&target) {
                    return Err(RegistryError::AdministrationKey(target));
                }
                Ok(RegistryUpdate(UpdateKind::Enrolment {
                    target,
                    author: op.author(),
                    hlc: op.hlc(),
                    expires_at,
                }))
            }
            Content::Revocation(_, horizon) => {
                Ok(RegistryUpdate(UpdateKind::Revocation { target, horizon }))
            }
        }
    }

    /// Applique en place une mise à jour obtenue via [`Registry::validate`].
    ///
    /// Rend la clé dont l'horizon de révocation vient d'apparaître ou de baisser ; `None` pour un
    /// enrôlement et pour une révocation qui ne change rien (rejouée ou d'horizon plus grand).
    pub fn apply(&mut self, update: RegistryUpdate) -> Option<PublicKey> {
        match update.0 {
            UpdateKind::Enrolment {
                target,
                author,
                hlc,
                expires_at,
            } => {
                self.keep_enrolment(target, author, hlc, expires_at);
                None
            }
            UpdateKind::Revocation { target, horizon } => {
                self.keep_revocation(target, horizon).then_some(target)
            }
        }
    }

    /// Fait entrer une opération d'enrôlement ou de révocation. Les `parents` sont ignorés.
    ///
    /// Équivalent à [`Registry::validate`] suivi de [`Registry::apply`].
    ///
    /// # Errors
    ///
    /// Mêmes erreurs que [`Registry::validate`].
    pub fn admit(&mut self, op: &VerifiedOp) -> Result<(), RegistryError> {
        let update = self.validate(op)?;
        self.apply(update);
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
            for (author, hlc, expires_at) in enrolments {
                self.keep_enrolment(*target, *author, *hlc, *expires_at);
            }
        }
        for (target, horizon) in &other.revocations {
            self.keep_revocation(*target, *horizon);
        }
        Ok(())
    }

    /// Vrai si `key` n'est pas une clé d'administration, n'est pas révoquée à `hlc`, et a
    /// au moins un enrôlement dont l'auteur n'était pas révoqué à l'HLC de cet enrôlement et
    /// qui n'est pas expiré à `hlc` (sans expiration, ou `hlc` inférieur ou égal à son
    /// `expires_at`).
    ///
    /// Une clé est révoquée à `hlc` si elle a une révocation et que son plus petit horizon
    /// est 0 (même pour `hlc` 0) ou strictement inférieur à `hlc`.
    #[must_use]
    pub fn is_authorized(&self, key: &PublicKey, hlc: Hlc) -> bool {
        !self.anchor.contains(key)
            && !self.is_revoked_at(key, hlc)
            && self.enrolments.get(key).is_some_and(|enrolments| {
                enrolments.iter().any(|(author, at, expires_at)| {
                    !self.is_revoked_at(author, *at)
                        && expires_at.is_none_or(|expires| hlc <= expires)
                })
            })
    }

    /// Vrai si `key` est une clé d'administration de l'ancre : connue du registre, mais jamais
    /// autorisée à écrire hors de la cellule réservée.
    #[must_use]
    pub fn is_anchor(&self, key: &PublicKey) -> bool {
        self.anchor.contains(key)
    }

    /// Vrai si `author` est connue du registre (clé d'administration de l'ancre ou clé enrôlée),
    /// en O(log N) sans empreinte ni allocation. Révocations et horizons ne sont pas consultés.
    #[must_use]
    pub fn knows_author(&self, author: &PublicKey) -> bool {
        self.anchor.contains(author) || self.enrolments.contains_key(author)
    }

    /// Clés connues (enrôlées ou d'administration de l'ancre) dont l'empreinte d'auteur est
    /// `fingerprint`, en ordre croissant ; vide si aucune. Révocations et horizons ne sont pas
    /// consultés : l'autorisation reste à [`Registry::is_authorized`] (toujours fausse pour une
    /// clé d'administration hors de la cellule réservée).
    #[must_use]
    pub fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey> {
        let mut candidates: Vec<PublicKey> = self
            .anchor
            .iter()
            .chain(self.enrolments.keys())
            .filter(|key| author_fingerprint(key) == fingerprint)
            .copied()
            .collect();
        candidates.sort_unstable();
        candidates
    }

    fn keep_enrolment(
        &mut self,
        target: PublicKey,
        author: PublicKey,
        hlc: Hlc,
        expires_at: Option<Hlc>,
    ) {
        self.enrolments
            .entry(target)
            .or_default()
            .insert((author, hlc, expires_at));
    }

    fn keep_revocation(&mut self, target: PublicKey, horizon: Hlc) -> bool {
        match self.revocations.entry(target) {
            Entry::Vacant(slot) => {
                slot.insert(horizon);
                true
            }
            Entry::Occupied(mut slot) => {
                let lowered = horizon < *slot.get();
                if lowered {
                    slot.insert(horizon);
                }
                lowered
            }
        }
    }

    /// Vrai si `key` a une révocation dont l'horizon est 0 (même pour `hlc` 0) ou strictement
    /// inférieur à `hlc`. Ne dit rien de l'enrôlement.
    #[must_use]
    pub fn is_revoked_at(&self, key: &PublicKey, hlc: Hlc) -> bool {
        self.revocations
            .get(key)
            .is_some_and(|horizon| *horizon == Hlc::from_raw(0) || hlc > *horizon)
    }

    /// Empreinte du registre, fonction de son seul contenu : théâtre, ancre, enrôlements
    /// (avec leur expiration éventuelle) et révocations dans l'ordre canonique.
    #[must_use]
    pub fn fingerprint(&self) -> RegistryFingerprint {
        let anchor = self
            .anchor
            .iter()
            .map(|key| Value::Bytes(key.0.to_vec()))
            .collect();
        let mut enrolments = Vec::new();
        for (target, entries) in &self.enrolments {
            for (author, hlc, expires_at) in entries {
                let mut entry = alloc::vec![
                    Value::Bytes(target.0.to_vec()),
                    Value::Bytes(author.0.to_vec()),
                    Value::Unsigned(hlc.to_raw()),
                ];
                if let Some(expires_at) = expires_at {
                    entry.push(Value::Unsigned(expires_at.to_raw()));
                }
                enrolments.push(Value::Array(entry));
            }
        }
        let revocations = self
            .revocations
            .iter()
            .map(|(target, horizon)| {
                Value::Array(alloc::vec![
                    Value::Bytes(target.0.to_vec()),
                    Value::Unsigned(horizon.to_raw()),
                ])
            })
            .collect();
        let value = Value::Array(alloc::vec![
            Value::Text(self.theatre.clone()),
            Value::Array(anchor),
            Value::Array(enrolments),
            Value::Array(revocations),
        ]);
        let canonical = value.encode().unwrap_or_default();
        RegistryFingerprint(registry_fingerprint(&canonical))
    }

    /// Horizon de révocation retenu pour `key`, ou `None` si la clé n'est pas révoquée.
    #[must_use]
    pub fn revocation_horizon(&self, key: &PublicKey) -> Option<Hlc> {
        self.revocations.get(key).copied()
    }

    /// Clés révoquées et leur plus petit horizon retenu, triées par clé publique.
    pub fn revocations(&self) -> impl Iterator<Item = (PublicKey, Hlc)> + '_ {
        self.revocations
            .iter()
            .map(|(key, horizon)| (*key, *horizon))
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
    let Some(key) = key else {
        return Err(RegistryError::UnknownContent(value));
    };
    match map.get(&Value::Unsigned(0)) {
        Some(Value::Unsigned(0)) => match map.len() {
            2 => Ok(Content::Enrolment(key, None)),
            3 => match map.get(&Value::Unsigned(3)) {
                Some(Value::Unsigned(expires_at)) => {
                    Ok(Content::Enrolment(key, Some(Hlc::from_raw(*expires_at))))
                }
                _ => Err(RegistryError::UnknownContent(value)),
            },
            _ => Err(RegistryError::UnknownContent(value)),
        },
        Some(Value::Unsigned(1)) => match (map.len(), map.get(&Value::Unsigned(1))) {
            (3, Some(Value::Unsigned(horizon))) => {
                Ok(Content::Revocation(key, Hlc::from_raw(*horizon)))
            }
            _ => Err(RegistryError::UnknownContent(value)),
        },
        _ => Err(RegistryError::UnknownContent(value)),
    }
}

fn check_usable(key: PublicKey) -> Result<(), RegistryError> {
    UsableKey::try_from(key)?;
    Ok(())
}

/// Nom d'entité de registre `/{theatre}/_mx/state/key/{empreinte}` pour `target`.
///
/// # Errors
///
/// [`RegistryError::TheatreTooLong`] si `theatre` dépasse 8 octets ;
/// [`RegistryError::InvalidTheatre`] si `theatre` n'est pas un segment valide.
pub fn key_entity_name(theatre: &str, target: &PublicKey) -> Result<EntityName, RegistryError> {
    if theatre.len() > MAX_THEATRE_LEN {
        return Err(RegistryError::TheatreTooLong {
            max: MAX_THEATRE_LEN,
            found: theatre.len(),
        });
    }
    let fingerprint = key_fingerprint(target);
    format!("/{theatre}/{RESERVED_CELL}/state/{KEY_TYPE}/{fingerprint}")
        .parse::<EntityName>()
        .map_err(RegistryError::InvalidTheatre)
}

/// Contenu CBOR canonique `{0: 0, 2: target, 3: expires_at}` d'une opération d'enrôlement
/// expirant à `expires_at` (HLC brut).
///
/// # Errors
///
/// [`RegistryError::InvalidContent`] si l'encodage CBOR échoue.
pub fn enrolment_payload_with_expiry(
    target: &PublicKey,
    expires_at: Hlc,
) -> Result<Vec<u8>, RegistryError> {
    enrolment_payload_of(target, Some(expires_at))
}

/// Contenu CBOR canonique `{0: 0, 2: target}` d'une opération d'enrôlement sans expiration.
///
/// # Errors
///
/// [`RegistryError::InvalidContent`] si l'encodage CBOR échoue.
pub fn enrolment_payload(target: &PublicKey) -> Result<Vec<u8>, RegistryError> {
    enrolment_payload_of(target, None)
}

fn enrolment_payload_of(
    target: &PublicKey,
    expires_at: Option<Hlc>,
) -> Result<Vec<u8>, RegistryError> {
    let mut content = Map::new();
    content.insert(Value::Unsigned(0), Value::Unsigned(0));
    content.insert(Value::Unsigned(2), Value::Bytes(target.0.to_vec()));
    if let Some(expires_at) = expires_at {
        content.insert(Value::Unsigned(3), Value::Unsigned(expires_at.to_raw()));
    }
    Value::Map(content)
        .encode()
        .map_err(RegistryError::InvalidContent)
}

/// Contenu CBOR canonique `{0: 1, 1: horizon, 2: target}` d'une opération de révocation.
///
/// # Errors
///
/// [`RegistryError::InvalidContent`] si l'encodage CBOR échoue.
pub fn revocation_payload(target: &PublicKey, horizon: Hlc) -> Result<Vec<u8>, RegistryError> {
    let mut content = Map::new();
    content.insert(Value::Unsigned(0), Value::Unsigned(1));
    content.insert(Value::Unsigned(1), Value::Unsigned(horizon.to_raw()));
    content.insert(Value::Unsigned(2), Value::Bytes(target.0.to_vec()));
    Value::Map(content)
        .encode()
        .map_err(RegistryError::InvalidContent)
}

/// Nom d'entité et contenu CBOR canonique d'un enrôlement pour `target` dans `theatre`.
///
/// # Errors
///
/// Mêmes erreurs que [`key_entity_name`] et [`enrolment_payload`].
pub fn enrolment(
    theatre: &str,
    target: &PublicKey,
) -> Result<(EntityName, Vec<u8>), RegistryError> {
    Ok((
        key_entity_name(theatre, target)?,
        enrolment_payload(target)?,
    ))
}

/// Nom d'entité et contenu CBOR canonique d'un enrôlement expirant à `expires_at` pour
/// `target` dans `theatre`.
///
/// # Errors
///
/// Mêmes erreurs que [`key_entity_name`] et [`enrolment_payload_with_expiry`].
pub fn enrolment_with_expiry(
    theatre: &str,
    target: &PublicKey,
    expires_at: Hlc,
) -> Result<(EntityName, Vec<u8>), RegistryError> {
    Ok((
        key_entity_name(theatre, target)?,
        enrolment_payload_with_expiry(target, expires_at)?,
    ))
}

/// Nom d'entité et contenu CBOR canonique d'une révocation pour `target` dans `theatre`.
///
/// # Errors
///
/// Mêmes erreurs que [`key_entity_name`] et [`revocation_payload`].
pub fn revocation(
    theatre: &str,
    target: &PublicKey,
    horizon: Hlc,
) -> Result<(EntityName, Vec<u8>), RegistryError> {
    Ok((
        key_entity_name(theatre, target)?,
        revocation_payload(target, horizon)?,
    ))
}
