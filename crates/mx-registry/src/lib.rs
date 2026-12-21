//! Registre de clés d'un théâtre : enrôlements, révocations et règles ACL par préfixe, signés
//! par une clé d'administration de l'ancre de confiance, horizon de révocation, constructeurs
//! purs de la cellule réservée `_mx` et requêtes sur les clés connues
//! ([`Registry::is_authorized`], [`Registry::is_anchor`], [`Registry::knows_author`] et
//! [`Registry::author_candidates`], qui inclut les clés enrôlées et celles de l'ancre).
//!
//! `Registry` implémente [`AccessPolicy`] en mode *fail-closed* par défaut : sans octroi ACL
//! valide, aucune écriture n'est autorisée.
//!
//! Bibliothèque pure du cœur, sans entrées-sorties ; dépend de `mx-core`, de `mx-ports` et de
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
    AuthorFingerprint, CodecError, DataClass, EntityName, EntityPrefix, EntityPrefixError, Hlc,
    Map, NameError, Priority, PublicKey, Value, VerifiedOp,
};
use mx_crypto::{
    author_fingerprint, key_fingerprint, registry_fingerprint, KeyError, KeyFingerprint, UsableKey,
};
use mx_ports::AccessPolicy;

/// Cellule réservée aux opérations de registre.
pub const RESERVED_CELL: &str = "_mx";
const KEY_TYPE: &str = "key";
const ACL_TYPE: &str = "acl";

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
    #[error(
        "nom hors de `/{{théâtre}}/_mx/state/{{key|acl}}/{{16 hexadécimaux minuscules}}` : {0:?}"
    )]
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
        "contenu autre que l'enrôlement `{{0: 0, 2: clé}}`, l'enrôlement expirant `{{0: 0, 2: clé, 3: expires_at}}`, la révocation `{{0: 1, 1: horizon, 2: clé}}`, l'octroi ACL `{{0: 2, 2: cible, 3: préfixe}}` ou le retrait ACL `{{0: 3, 1: horizon, 2: cible, 3: préfixe}}` : {0:?}"
    )]
    UnknownContent(Value),
    #[error("la clé {key:?} du contenu n'a pas l'empreinte du nom {name:?}")]
    KeyMismatch { name: EntityName, key: PublicKey },
    #[error("clé visée refusée : {0}")]
    Key(#[from] KeyError),
    #[error("clé visée : clé d'administration : {0:?}")]
    AdministrationKey(PublicKey),
    #[error("préfixe ACL refusé : {0}")]
    InvalidPrefix(#[from] EntityPrefixError),
    #[error("théâtre {found:?} au lieu de {expected:?}")]
    MismatchedTheatre { expected: String, found: String },
    #[error("ancre {found:?} au lieu de {expected:?}")]
    MismatchedAnchor {
        expected: BTreeSet<PublicKey>,
        found: BTreeSet<PublicKey>,
    },
}

type AclGrants = BTreeMap<PublicKey, BTreeMap<EntityPrefix, BTreeSet<(PublicKey, Hlc)>>>;
type AclRetractions = BTreeMap<PublicKey, BTreeMap<EntityPrefix, BTreeSet<(PublicKey, Hlc, Hlc)>>>;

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
    /// Clé cible, puis préfixe, puis (auteur, HLC) de chacun de ses octrois ACL.
    acl_grants: AclGrants,
    /// Clé cible, puis préfixe, puis (auteur, HLC de l'opération, horizon) de chaque retrait ACL.
    acl_retractions: AclRetractions,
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryUpdate(UpdateKind);

#[derive(Debug, Clone, PartialEq, Eq)]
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
    AclGrant {
        target: PublicKey,
        author: PublicKey,
        hlc: Hlc,
        prefix: EntityPrefix,
    },
    AclRetraction {
        target: PublicKey,
        author: PublicKey,
        op_hlc: Hlc,
        horizon: Hlc,
        prefix: EntityPrefix,
    },
}

/// Effet d'une mise à jour du registre sur les droits d'écriture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RegistryChange {
    /// La mise à jour ne fait apparaître aucun horizon de révocation ni de retrait ACL.
    None,
    /// L'horizon de révocation de la clé a apparu ou baissé.
    KeyRevoked(PublicKey),
    /// Un horizon de retrait ACL de la clé a apparu ou baissé.
    AclRetracted(PublicKey),
}

enum Content {
    Enrolment(PublicKey, Option<Hlc>),
    Revocation(PublicKey, Hlc),
    AclGrant(PublicKey, EntityPrefix),
    AclRetraction(PublicKey, Hlc, EntityPrefix),
}

impl Content {
    fn key(&self) -> PublicKey {
        match self {
            Self::Enrolment(key, _)
            | Self::Revocation(key, _)
            | Self::AclGrant(key, _)
            | Self::AclRetraction(key, _, _) => *key,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntityKind {
    Key,
    Acl,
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
            acl_grants: BTreeMap::new(),
            acl_retractions: BTreeMap::new(),
        })
    }

    /// Valide une opération de registre (enrôlement, révocation, octroi ou retrait ACL) sans
    /// modifier le registre. Les `parents` sont ignorés.
    ///
    /// Nom, classe, priorité, auteur et contenu attendus : `docs/FORMAT.md` §9.
    ///
    /// # Errors
    ///
    /// Une variante de [`RegistryError`] par contrôle d'entrée, dans cet ordre :
    /// [`RegistryError::ForeignTheatre`], [`RegistryError::MalformedName`],
    /// [`RegistryError::WrongClass`], [`RegistryError::WrongPriority`],
    /// [`RegistryError::AuthorOutsideAnchor`], [`RegistryError::InvalidContent`] ou
    /// [`RegistryError::UnknownContent`] ou [`RegistryError::InvalidPrefix`],
    /// [`RegistryError::KeyMismatch`],
    /// [`RegistryError::Key`] (clé visée faible ou illisible) et
    /// [`RegistryError::AdministrationKey`] (enrôlement et ACL seulement : une révocation de clé
    /// peut viser une clé d'administration).
    pub fn validate(&self, op: &VerifiedOp) -> Result<RegistryUpdate, RegistryError> {
        let op = op.op();
        let name = op.id();
        if name.theatre() != self.theatre {
            return Err(RegistryError::ForeignTheatre {
                expected: self.theatre.clone(),
                found: name.theatre().to_owned(),
            });
        }
        let (kind, fingerprint) =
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
        let content = check_content(op.payload(), kind)?;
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
            Content::AclGrant(_, prefix) => {
                if self.anchor.contains(&target) {
                    return Err(RegistryError::AdministrationKey(target));
                }
                Ok(RegistryUpdate(UpdateKind::AclGrant {
                    target,
                    author: op.author(),
                    hlc: op.hlc(),
                    prefix,
                }))
            }
            Content::AclRetraction(_, horizon, prefix) => {
                if self.anchor.contains(&target) {
                    return Err(RegistryError::AdministrationKey(target));
                }
                Ok(RegistryUpdate(UpdateKind::AclRetraction {
                    target,
                    author: op.author(),
                    op_hlc: op.hlc(),
                    horizon,
                    prefix,
                }))
            }
        }
    }

    /// Applique en place une mise à jour obtenue via [`Registry::validate`].
    ///
    /// Rend l'effet observable par le moteur : une clé dont l'horizon de révocation a apparu ou
    /// baissé, une clé cible dont l'horizon de retrait ACL a apparu ou baissé, ou rien pour un
    /// enrôlement, un octroi, un rejeu ou un horizon plus grand.
    pub fn apply(&mut self, update: RegistryUpdate) -> RegistryChange {
        match update.0 {
            UpdateKind::Enrolment {
                target,
                author,
                hlc,
                expires_at,
            } => {
                self.keep_enrolment(target, author, hlc, expires_at);
                RegistryChange::None
            }
            UpdateKind::Revocation { target, horizon } => {
                if self.keep_revocation(target, horizon) {
                    RegistryChange::KeyRevoked(target)
                } else {
                    RegistryChange::None
                }
            }
            UpdateKind::AclGrant {
                target,
                author,
                hlc,
                prefix,
            } => {
                self.keep_acl_grant(target, author, hlc, prefix);
                RegistryChange::None
            }
            UpdateKind::AclRetraction {
                target,
                author,
                op_hlc,
                horizon,
                prefix,
            } => {
                let before = self.acl_retraction_horizon(&target, &prefix);
                let inserted =
                    self.keep_acl_retraction(target, author, op_hlc, horizon, prefix.clone());
                let after = self.acl_retraction_horizon(&target, &prefix);
                let lowered = after.is_some_and(|after| before.is_none_or(|before| after < before));
                if inserted && lowered {
                    RegistryChange::AclRetracted(target)
                } else {
                    RegistryChange::None
                }
            }
        }
    }

    /// Fait entrer une opération d'enrôlement, de révocation, d'octroi ACL ou de retrait ACL.
    /// Les `parents` sont ignorés.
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
        for (target, by_prefix) in &other.acl_grants {
            for (prefix, entries) in by_prefix {
                for (author, hlc) in entries {
                    self.keep_acl_grant(*target, *author, *hlc, prefix.clone());
                }
            }
        }
        for (target, by_prefix) in &other.acl_retractions {
            for (prefix, entries) in by_prefix {
                for (author, op_hlc, horizon) in entries {
                    self.keep_acl_retraction(*target, *author, *op_hlc, *horizon, prefix.clone());
                }
            }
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

    fn keep_acl_grant(
        &mut self,
        target: PublicKey,
        author: PublicKey,
        hlc: Hlc,
        prefix: EntityPrefix,
    ) {
        self.acl_grants
            .entry(target)
            .or_default()
            .entry(prefix)
            .or_default()
            .insert((author, hlc));
    }

    fn keep_acl_retraction(
        &mut self,
        target: PublicKey,
        author: PublicKey,
        op_hlc: Hlc,
        horizon: Hlc,
        prefix: EntityPrefix,
    ) -> bool {
        self.acl_retractions
            .entry(target)
            .or_default()
            .entry(prefix)
            .or_default()
            .insert((author, op_hlc, horizon))
    }

    /// Plus petit horizon parmi les retraits ACL valides du couple `(target, prefix)`, c'est-à-dire
    /// dont l'auteur n'est pas révoqué à l'HLC de l'opération de retrait.
    fn acl_retraction_horizon(&self, target: &PublicKey, prefix: &EntityPrefix) -> Option<Hlc> {
        self.acl_retractions
            .get(target)
            .and_then(|by_prefix| by_prefix.get(prefix))
            .and_then(|entries| {
                entries
                    .iter()
                    .filter(|(author, op_hlc, _)| !self.is_revoked_at(author, *op_hlc))
                    .map(|(_, _, horizon)| *horizon)
                    .min()
            })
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
    /// (avec leur expiration éventuelle), révocations, octrois ACL et retraits ACL dans l'ordre
    /// canonique.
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
        let mut acl_grants = Vec::new();
        for (target, by_prefix) in &self.acl_grants {
            for (prefix, entries) in by_prefix {
                for (author, hlc) in entries {
                    acl_grants.push(Value::Array(alloc::vec![
                        Value::Bytes(target.0.to_vec()),
                        Value::Text(prefix.as_str().to_owned()),
                        Value::Bytes(author.0.to_vec()),
                        Value::Unsigned(hlc.to_raw()),
                    ]));
                }
            }
        }
        let mut acl_retractions = Vec::new();
        for (target, by_prefix) in &self.acl_retractions {
            for (prefix, entries) in by_prefix {
                for (author, op_hlc, horizon) in entries {
                    acl_retractions.push(Value::Array(alloc::vec![
                        Value::Bytes(target.0.to_vec()),
                        Value::Text(prefix.as_str().to_owned()),
                        Value::Bytes(author.0.to_vec()),
                        Value::Unsigned(op_hlc.to_raw()),
                        Value::Unsigned(horizon.to_raw()),
                    ]));
                }
            }
        }
        let value = Value::Array(alloc::vec![
            Value::Text(self.theatre.clone()),
            Value::Array(anchor),
            Value::Array(enrolments),
            Value::Array(revocations),
            Value::Array(acl_grants),
            Value::Array(acl_retractions),
        ]);
        let canonical = value.encode().unwrap_or_default();
        RegistryFingerprint(registry_fingerprint(&canonical))
    }

    /// Horizon de révocation retenu pour `key`, ou `None` si la clé n'est pas révoquée.
    #[must_use]
    pub fn revocation_horizon(&self, key: &PublicKey) -> Option<Hlc> {
        self.revocations.get(key).copied()
    }

    /// Clés cibles dont un enrôlement, un octroi ACL ou un retrait ACL a été signé par `admin` :
    /// une révocation de `admin` peut invalider ces règles et impose leur recalcul. Rend les
    /// clés cibles triées par clé publique, sans doublon.
    #[must_use]
    pub fn affected_by_revocation(&self, admin: &PublicKey) -> Vec<PublicKey> {
        let mut affected = BTreeSet::new();
        for (target, enrolments) in &self.enrolments {
            if enrolments.iter().any(|(author, _, _)| author == admin) {
                affected.insert(*target);
            }
        }
        for (target, by_prefix) in &self.acl_grants {
            if by_prefix
                .values()
                .any(|entries| entries.iter().any(|(author, _)| author == admin))
            {
                affected.insert(*target);
            }
        }
        for (target, by_prefix) in &self.acl_retractions {
            if by_prefix
                .values()
                .any(|entries| entries.iter().any(|(author, _, _)| author == admin))
            {
                affected.insert(*target);
            }
        }
        affected.into_iter().collect()
    }

    /// Clés révoquées et leur plus petit horizon retenu, triées par clé publique.
    pub fn revocations(&self) -> impl Iterator<Item = (PublicKey, Hlc)> + '_ {
        self.revocations
            .iter()
            .map(|(key, horizon)| (*key, *horizon))
    }
}

impl AccessPolicy for Registry {
    fn can_write(&self, author: &PublicKey, entity: &EntityName, hlc: Hlc) -> bool {
        if entity.theatre() != self.theatre {
            return false;
        }
        if entity.cell() == RESERVED_CELL {
            return false;
        }
        if entity.class() == DataClass::Order {
            return false;
        }
        if !self.is_authorized(author, hlc) {
            return false;
        }
        let Some(by_prefix) = self.acl_grants.get(author) else {
            return false;
        };
        by_prefix.iter().any(|(prefix, entries)| {
            prefix.matches(entity)
                && entries
                    .iter()
                    .any(|(admin, grant_hlc)| !self.is_revoked_at(admin, *grant_hlc))
                && !self.acl_cut_at(author, prefix, hlc)
        })
    }
}

impl Registry {
    fn acl_cut_at(&self, target: &PublicKey, prefix: &EntityPrefix, hlc: Hlc) -> bool {
        self.acl_retraction_horizon(target, prefix)
            .is_some_and(|horizon| horizon == Hlc::from_raw(0) || hlc > horizon)
    }
}

/// Nature et empreinte lues dans un nom `/{théâtre}/_mx/{classe}/{key|acl}/{empreinte}`.
fn name_fingerprint(name: &EntityName) -> Option<(EntityKind, KeyFingerprint)> {
    let mut parts = name.as_str().split('/').skip(1);
    let (_, Some(RESERVED_CELL), _, Some(kind), Some(id), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    let kind = match kind {
        KEY_TYPE => EntityKind::Key,
        ACL_TYPE => EntityKind::Acl,
        _ => return None,
    };
    KeyFingerprint::from_hex(id).map(|fingerprint| (kind, fingerprint))
}

fn check_content(payload: &[u8], kind: EntityKind) -> Result<Content, RegistryError> {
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
    match (kind, map.get(&Value::Unsigned(0))) {
        (EntityKind::Key, Some(Value::Unsigned(0))) => match map.len() {
            2 => Ok(Content::Enrolment(key, None)),
            3 => match map.get(&Value::Unsigned(3)) {
                Some(Value::Unsigned(expires_at)) => {
                    Ok(Content::Enrolment(key, Some(Hlc::from_raw(*expires_at))))
                }
                _ => Err(RegistryError::UnknownContent(value)),
            },
            _ => Err(RegistryError::UnknownContent(value)),
        },
        (EntityKind::Key, Some(Value::Unsigned(1))) => {
            match (map.len(), map.get(&Value::Unsigned(1))) {
                (3, Some(Value::Unsigned(horizon))) => {
                    Ok(Content::Revocation(key, Hlc::from_raw(*horizon)))
                }
                _ => Err(RegistryError::UnknownContent(value)),
            }
        }
        (EntityKind::Acl, Some(Value::Unsigned(2))) => match map.len() {
            3 => {
                let prefix = acl_prefix(&value, map)?;
                Ok(Content::AclGrant(key, prefix))
            }
            _ => Err(RegistryError::UnknownContent(value)),
        },
        (EntityKind::Acl, Some(Value::Unsigned(3))) => {
            match (map.len(), map.get(&Value::Unsigned(1))) {
                (4, Some(Value::Unsigned(horizon))) => {
                    let prefix = acl_prefix(&value, map)?;
                    Ok(Content::AclRetraction(key, Hlc::from_raw(*horizon), prefix))
                }
                _ => Err(RegistryError::UnknownContent(value)),
            }
        }
        _ => Err(RegistryError::UnknownContent(value)),
    }
}

fn acl_prefix(value: &Value, map: &Map) -> Result<EntityPrefix, RegistryError> {
    let Some(Value::Text(text)) = map.get(&Value::Unsigned(3)) else {
        return Err(RegistryError::UnknownContent(value.clone()));
    };
    text.parse::<EntityPrefix>()
        .map_err(RegistryError::InvalidPrefix)
}

fn check_usable(key: PublicKey) -> Result<(), RegistryError> {
    UsableKey::try_from(key)?;
    Ok(())
}

fn registry_entity_name(
    theatre: &str,
    kind: &str,
    target: &PublicKey,
) -> Result<EntityName, RegistryError> {
    if theatre.len() > MAX_THEATRE_LEN {
        return Err(RegistryError::TheatreTooLong {
            max: MAX_THEATRE_LEN,
            found: theatre.len(),
        });
    }
    let fingerprint = key_fingerprint(target);
    format!("/{theatre}/{RESERVED_CELL}/state/{kind}/{fingerprint}")
        .parse::<EntityName>()
        .map_err(RegistryError::InvalidTheatre)
}

/// Nom d'entité de registre `/{theatre}/_mx/state/key/{empreinte}` pour `target`.
///
/// # Errors
///
/// [`RegistryError::TheatreTooLong`] si `theatre` dépasse 8 octets ;
/// [`RegistryError::InvalidTheatre`] si `theatre` n'est pas un segment valide.
pub fn key_entity_name(theatre: &str, target: &PublicKey) -> Result<EntityName, RegistryError> {
    registry_entity_name(theatre, KEY_TYPE, target)
}

/// Nom d'entité ACL `/{theatre}/_mx/state/acl/{empreinte}` pour `target`.
///
/// # Errors
///
/// Mêmes erreurs que [`key_entity_name`] ; l'empreinte est celle de la clé cible, ce qui tient
/// le nom dans 40 o même pour un théâtre de 8 octets.
pub fn acl_entity_name(theatre: &str, target: &PublicKey) -> Result<EntityName, RegistryError> {
    registry_entity_name(theatre, ACL_TYPE, target)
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

/// Contenu CBOR canonique `{0: 2, 2: target, 3: prefix}` d'un octroi ACL.
///
/// # Errors
///
/// [`RegistryError::InvalidContent`] si l'encodage CBOR échoue.
pub fn acl_grant_payload(
    target: &PublicKey,
    prefix: &EntityPrefix,
) -> Result<Vec<u8>, RegistryError> {
    let mut content = Map::new();
    content.insert(Value::Unsigned(0), Value::Unsigned(2));
    content.insert(Value::Unsigned(2), Value::Bytes(target.0.to_vec()));
    content.insert(Value::Unsigned(3), Value::Text(prefix.as_str().to_owned()));
    Value::Map(content)
        .encode()
        .map_err(RegistryError::InvalidContent)
}

/// Contenu CBOR canonique `{0: 3, 1: horizon, 2: target, 3: prefix}` d'un retrait ACL à horizon.
///
/// # Errors
///
/// [`RegistryError::InvalidContent`] si l'encodage CBOR échoue.
pub fn acl_retraction_payload(
    target: &PublicKey,
    prefix: &EntityPrefix,
    horizon: Hlc,
) -> Result<Vec<u8>, RegistryError> {
    let mut content = Map::new();
    content.insert(Value::Unsigned(0), Value::Unsigned(3));
    content.insert(Value::Unsigned(1), Value::Unsigned(horizon.to_raw()));
    content.insert(Value::Unsigned(2), Value::Bytes(target.0.to_vec()));
    content.insert(Value::Unsigned(3), Value::Text(prefix.as_str().to_owned()));
    Value::Map(content)
        .encode()
        .map_err(RegistryError::InvalidContent)
}

/// Nom d'entité et contenu CBOR canonique d'un octroi ACL pour `target` sous `prefix`.
///
/// # Errors
///
/// Mêmes erreurs que [`acl_entity_name`] et [`acl_grant_payload`].
pub fn acl_grant(
    theatre: &str,
    target: &PublicKey,
    prefix: &EntityPrefix,
) -> Result<(EntityName, Vec<u8>), RegistryError> {
    Ok((
        acl_entity_name(theatre, target)?,
        acl_grant_payload(target, prefix)?,
    ))
}

/// Nom d'entité et contenu CBOR canonique d'un retrait ACL pour `target` sous `prefix`, à
/// l'horizon `horizon`.
///
/// # Errors
///
/// Mêmes erreurs que [`acl_entity_name`] et [`acl_retraction_payload`].
pub fn acl_retraction(
    theatre: &str,
    target: &PublicKey,
    prefix: &EntityPrefix,
    horizon: Hlc,
) -> Result<(EntityName, Vec<u8>), RegistryError> {
    Ok((
        acl_entity_name(theatre, target)?,
        acl_retraction_payload(target, prefix, horizon)?,
    ))
}
