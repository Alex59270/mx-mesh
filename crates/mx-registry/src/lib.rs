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
    Map, Millis, NameError, Priority, PublicKey, Value, VerifiedOp,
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
const HLC_COUNTER_BITS: u32 = 16;

/// Profondeur d'horizon maximale d'une révocation en solo : 24 heures.
pub const DEFAULT_MAX_SOLO_HORIZON_DEPTH: Millis = Millis(86_400_000);
/// Nombre maximal de cibles terrain distinctes révocables en solo par tranche : 3.
pub const DEFAULT_SOLO_REVOCATIONS_PER_WINDOW: usize = 3;
/// Durée d'une tranche HLC fixe du quota anti-rafale : 1 heure.
pub const DEFAULT_SOLO_WINDOW: Millis = Millis(3_600_000);
/// Seuil d'administration par défaut dès trois clés d'ancre : 2.
pub const DEFAULT_ADMIN_THRESHOLD: usize = 2;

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
    #[error("configuration {found:?} au lieu de {expected:?}")]
    MismatchedConfig {
        expected: RegistryConfig,
        found: RegistryConfig,
    },
    #[error("seuil k_admin {k_admin} hors de 1..={anchor_len}")]
    InvalidAdminThreshold { k_admin: usize, anchor_len: usize },
    #[error("la fenêtre du quota anti-rafale doit être strictement positive")]
    InvalidSoloWindow,
}

/// Configuration du registre : seuil d'administration et verrous anti-abus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RegistryConfig {
    /// Nombre de clés d'administration distinctes pour révoquer une clé d'administration,
    /// imposer un horizon profond ou dépasser le quota de révocation en solo.
    pub k_admin: usize,
    /// Écart maximal entre HLC d'opération et horizon pour qu'une révocation compte en solo.
    pub max_solo_horizon_depth: Millis,
    /// Nombre de cibles terrain distinctes révocables en solo par administrateur et tranche.
    pub solo_revocations_per_window: usize,
    /// Durée d'une tranche HLC fixe du quota anti-rafale ; strictement positive.
    pub solo_window: Millis,
}

impl RegistryConfig {
    /// Configuration par défaut pour une ancre de `anchor_len` clés : `k_admin` vaut 2 dès
    /// 3 clés d'ancre et 1 pour 1 ou 2 clés.
    #[must_use]
    pub fn for_anchor(anchor_len: usize) -> Self {
        Self {
            k_admin: if anchor_len >= 3 {
                DEFAULT_ADMIN_THRESHOLD
            } else {
                1
            },
            max_solo_horizon_depth: DEFAULT_MAX_SOLO_HORIZON_DEPTH,
            solo_revocations_per_window: DEFAULT_SOLO_REVOCATIONS_PER_WINDOW,
            solo_window: DEFAULT_SOLO_WINDOW,
        }
    }

    #[must_use]
    pub fn with_k_admin(mut self, k_admin: usize) -> Self {
        self.k_admin = k_admin;
        self
    }

    #[must_use]
    pub fn with_max_solo_horizon_depth(mut self, depth: Millis) -> Self {
        self.max_solo_horizon_depth = depth;
        self
    }

    #[must_use]
    pub fn with_solo_revocations_per_window(mut self, max: usize) -> Self {
        self.solo_revocations_per_window = max;
        self
    }

    #[must_use]
    pub fn with_solo_window(mut self, window: Millis) -> Self {
        self.solo_window = window;
        self
    }
}

type AclGrants = BTreeMap<PublicKey, BTreeMap<EntityPrefix, BTreeSet<(PublicKey, Hlc)>>>;
type AclRetractions = BTreeMap<(PublicKey, EntityPrefix), BTreeSet<(PublicKey, Hlc, Hlc)>>;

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
    config: RegistryConfig,
    /// Clé enrôlée, puis (auteur, HLC, expiration) de chacun de ses enrôlements.
    enrolments: BTreeMap<PublicKey, BTreeSet<(PublicKey, Hlc, Option<Hlc>)>>,
    /// Clé révoquée, puis (auteur, HLC de l'opération, horizon) de chaque vote reçu.
    revocations: BTreeMap<PublicKey, BTreeSet<(PublicKey, Hlc, Hlc)>>,
    /// Clé cible, puis préfixe, puis (auteur, HLC) de chacun de ses octrois ACL.
    acl_grants: AclGrants,
    /// Clé cible et préfixe, puis (auteur, HLC de l'opération, horizon) de chaque retrait ACL.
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
        author: PublicKey,
        op_hlc: Hlc,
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

/// Effets observables d'une mise à jour du registre.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RegistryChange {
    /// Clés dont l'autorisation ou l'horizon de révocation effectif a changé.
    pub keys: BTreeSet<PublicKey>,
    /// Clés cibles dont les droits ACL ont changé pour au moins un préfixe.
    pub acl_targets: BTreeSet<PublicKey>,
    /// Clés dont la coupure de garde a apparu ou baissé, avec le nouvel horizon.
    pub revocation_cutoffs: BTreeMap<PublicKey, Hlc>,
}

impl RegistryChange {
    /// Vrai si la mise à jour ne change aucun droit observable.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.acl_targets.is_empty() && self.revocation_cutoffs.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum TerrainTarget {
    Key(PublicKey),
    Acl(PublicKey, EntityPrefix),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PrefixDescriptor {
    has_valid_grant: bool,
    cut: Option<Hlc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EnrolmentCoverage {
    None,
    Until(Hlc),
    Unlimited,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct KeyDescriptor {
    own_horizon: Option<Hlc>,
    enrolment_coverage: EnrolmentCoverage,
    cutoff: Option<Hlc>,
    acl: BTreeMap<EntityPrefix, PrefixDescriptor>,
}

fn physical_ms(hlc: Hlc) -> u64 {
    hlc.to_raw().wrapping_shr(HLC_COUNTER_BITS)
}

fn slice_of(hlc: Hlc, window_ms: u64) -> u64 {
    physical_ms(hlc).checked_div(window_ms).unwrap_or(0)
}

fn cutoff_lowered(before: Option<Hlc>, after: Option<Hlc>) -> Option<Hlc> {
    let after = after?;
    match before {
        None => Some(after),
        Some(before) if after < before => Some(after),
        Some(_) => None,
    }
}

fn keep_min_horizon(map: &mut BTreeMap<PublicKey, Hlc>, author: PublicKey, horizon: Hlc) {
    match map.entry(author) {
        Entry::Vacant(slot) => {
            slot.insert(horizon);
        }
        Entry::Occupied(mut slot) => {
            let current = *slot.get();
            slot.insert(current.min(horizon));
        }
    }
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
    /// La configuration par défaut suit [`RegistryConfig::for_anchor`] pour la taille de
    /// l'ancre.
    ///
    /// # Errors
    ///
    /// [`RegistryError::TheatreTooLong`] si `theatre` dépasse 8 octets (contrôlé avant
    /// [`RegistryError::InvalidTheatre`]) ; [`RegistryError::InvalidTheatre`] si `theatre`
    /// n'est pas un segment valide (`[a-z0-9_-]{1,8}`) ;
    /// [`RegistryError::InvalidAdminThreshold`] si l'ancre est vide.
    pub fn new(
        theatre: &str,
        anchor: impl IntoIterator<Item = PublicKey>,
    ) -> Result<Self, RegistryError> {
        let anchor: BTreeSet<PublicKey> = anchor.into_iter().collect();
        let config = RegistryConfig::for_anchor(anchor.len());
        Self::with_config(theatre, anchor, config)
    }

    /// Registre vide du théâtre, d'ancre `anchor` et de configuration `config`.
    ///
    /// Les clés de `anchor` ne sont pas contrôlées par [`UsableKey`] à la construction.
    ///
    /// # Errors
    ///
    /// [`RegistryError::TheatreTooLong`] si `theatre` dépasse 8 octets ;
    /// [`RegistryError::InvalidTheatre`] si `theatre` n'est pas un segment valide ;
    /// [`RegistryError::InvalidAdminThreshold`] si `k_admin` est 0 ou dépasse la taille de
    /// l'ancre ; [`RegistryError::InvalidSoloWindow`] si la fenêtre du quota est nulle.
    pub fn with_config(
        theatre: &str,
        anchor: impl IntoIterator<Item = PublicKey>,
        config: RegistryConfig,
    ) -> Result<Self, RegistryError> {
        // Seul le théâtre est jugé ici : la clé nulle sert de remplissage.
        key_entity_name(theatre, &PublicKey([0; 32]))?;
        let anchor: BTreeSet<PublicKey> = anchor.into_iter().collect();
        if config.k_admin == 0 || config.k_admin > anchor.len() {
            return Err(RegistryError::InvalidAdminThreshold {
                k_admin: config.k_admin,
                anchor_len: anchor.len(),
            });
        }
        if config.solo_window.0 == 0 {
            return Err(RegistryError::InvalidSoloWindow);
        }
        Ok(Self {
            theatre: theatre.to_owned(),
            anchor,
            config,
            enrolments: BTreeMap::new(),
            revocations: BTreeMap::new(),
            acl_grants: BTreeMap::new(),
            acl_retractions: BTreeMap::new(),
        })
    }

    /// Configuration utilisée par le registre.
    #[must_use]
    pub fn config(&self) -> RegistryConfig {
        self.config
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
            Content::Revocation(_, horizon) => Ok(RegistryUpdate(UpdateKind::Revocation {
                target,
                author: op.author(),
                op_hlc: op.hlc(),
                horizon,
            })),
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
    /// Rend les effets observables par le moteur : clés dont l'autorisation ou l'horizon de
    /// révocation effectif a changé, clés cibles dont les règles ACL ont changé, et clés dont
    /// la coupure de garde a apparu ou baissé.
    pub fn apply(&mut self, update: RegistryUpdate) -> RegistryChange {
        let candidates = self.candidates_for(&update);
        let before: BTreeMap<PublicKey, KeyDescriptor> = candidates
            .iter()
            .map(|key| (*key, self.describe(key)))
            .collect();
        match update.0 {
            UpdateKind::Enrolment {
                target,
                author,
                hlc,
                expires_at,
            } => {
                self.keep_enrolment(target, author, hlc, expires_at);
            }
            UpdateKind::Revocation {
                target,
                author,
                op_hlc,
                horizon,
            } => {
                self.revocations
                    .entry(target)
                    .or_default()
                    .insert((author, op_hlc, horizon));
            }
            UpdateKind::AclGrant {
                target,
                author,
                hlc,
                prefix,
            } => {
                self.keep_acl_grant(target, author, hlc, prefix);
            }
            UpdateKind::AclRetraction {
                target,
                author,
                op_hlc,
                horizon,
                prefix,
            } => {
                self.acl_retractions
                    .entry((target, prefix))
                    .or_default()
                    .insert((author, op_hlc, horizon));
            }
        }
        let mut change = RegistryChange::default();
        for key in candidates {
            let Some(previous) = before.get(&key) else {
                continue;
            };
            let description = self.describe(&key);
            if previous.own_horizon != description.own_horizon
                || previous.enrolment_coverage != description.enrolment_coverage
            {
                change.keys.insert(key);
            }
            if previous.acl != description.acl {
                change.acl_targets.insert(key);
            }
            if let Some(horizon) = cutoff_lowered(previous.cutoff, description.cutoff) {
                change.revocation_cutoffs.insert(key, horizon);
            }
        }
        change
    }

    fn candidates_for(&self, update: &RegistryUpdate) -> BTreeSet<PublicKey> {
        let mut candidates = BTreeSet::new();
        match &update.0 {
            UpdateKind::Enrolment { target, .. } | UpdateKind::AclGrant { target, .. } => {
                candidates.insert(*target);
            }
            UpdateKind::Revocation {
                target,
                author,
                op_hlc,
                ..
            } => {
                candidates.insert(*target);
                if self.anchor.contains(target) {
                    candidates.extend(self.targets_of_admin(target));
                }
                self.add_window_peers(&mut candidates, author, *op_hlc);
            }
            UpdateKind::AclRetraction {
                target,
                author,
                op_hlc,
                ..
            } => {
                candidates.insert(*target);
                self.add_window_peers(&mut candidates, author, *op_hlc);
            }
        }
        candidates
    }

    fn add_window_peers(
        &self,
        candidates: &mut BTreeSet<PublicKey>,
        author: &PublicKey,
        op_hlc: Hlc,
    ) {
        let window = self.window_index(op_hlc);
        for (target, entries) in &self.revocations {
            if self.anchor.contains(target) {
                continue;
            }
            for (entry_author, entry_hlc, _) in entries {
                if entry_author != author {
                    continue;
                }
                if self.window_index(*entry_hlc) != window {
                    continue;
                }
                candidates.insert(*target);
                break;
            }
        }
        for ((target, _), entries) in &self.acl_retractions {
            for (entry_author, entry_hlc, _) in entries {
                if entry_author != author {
                    continue;
                }
                if self.window_index(*entry_hlc) != window {
                    continue;
                }
                candidates.insert(*target);
                break;
            }
        }
    }

    fn targets_of_admin(&self, admin: &PublicKey) -> BTreeSet<PublicKey> {
        let mut targets = BTreeSet::new();
        for (target, entries) in &self.enrolments {
            if entries.iter().any(|(author, _, _)| author == admin) {
                targets.insert(*target);
            }
        }
        for (target, entries) in &self.revocations {
            if entries.iter().any(|(author, _, _)| author == admin) {
                targets.insert(*target);
            }
        }
        for (target, by_prefix) in &self.acl_grants {
            if by_prefix
                .values()
                .any(|entries| entries.iter().any(|(author, _)| author == admin))
            {
                targets.insert(*target);
            }
        }
        for ((target, _), entries) in &self.acl_retractions {
            if entries.iter().any(|(author, _, _)| author == admin) {
                targets.insert(*target);
            }
        }
        targets
    }

    fn describe(&self, key: &PublicKey) -> KeyDescriptor {
        let own_horizon = self.revocation_horizon(key);
        let is_anchor = self.anchor.contains(key);
        let enrolment_coverage = if is_anchor {
            EnrolmentCoverage::None
        } else {
            self.enrolment_coverage(key)
        };
        let cutoff = self.authorization_cutoff(key);
        let mut prefixes: BTreeSet<EntityPrefix> = BTreeSet::new();
        if let Some(by_prefix) = self.acl_grants.get(key) {
            prefixes.extend(by_prefix.keys().cloned());
        }
        for (target, prefix) in self.acl_retractions.keys() {
            if target == key {
                prefixes.insert(prefix.clone());
            }
        }
        let acl = prefixes
            .into_iter()
            .map(|prefix| {
                let has_valid_grant = self
                    .acl_grants
                    .get(key)
                    .and_then(|by_prefix| by_prefix.get(&prefix))
                    .is_some_and(|entries| {
                        entries
                            .iter()
                            .any(|(author, hlc)| !self.is_revoked_at(author, *hlc))
                    });
                let cut = self.acl_retraction_horizon(key, &prefix);
                (
                    prefix,
                    PrefixDescriptor {
                        has_valid_grant,
                        cut,
                    },
                )
            })
            .collect();
        KeyDescriptor {
            own_horizon,
            enrolment_coverage,
            cutoff,
            acl,
        }
    }

    fn enrolment_coverage(&self, key: &PublicKey) -> EnrolmentCoverage {
        let Some(entries) = self.enrolments.get(key) else {
            return EnrolmentCoverage::None;
        };
        let mut coverage = EnrolmentCoverage::None;
        for (author, hlc, expires_at) in entries {
            if self.is_revoked_at(author, *hlc) {
                continue;
            }
            coverage = match expires_at {
                None => EnrolmentCoverage::Unlimited,
                Some(expires_at) => coverage.max(EnrolmentCoverage::Until(*expires_at)),
            };
        }
        coverage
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
    /// [`RegistryError::MismatchedTheatre`], [`RegistryError::MismatchedAnchor`] ou
    /// [`RegistryError::MismatchedConfig`] si le théâtre, l'ancre ou la configuration de
    /// `other` diffèrent ; `self` reste inchangé.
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
        if self.config != other.config {
            return Err(RegistryError::MismatchedConfig {
                expected: self.config,
                found: other.config,
            });
        }
        for (target, enrolments) in &other.enrolments {
            for (author, hlc, expires_at) in enrolments {
                self.keep_enrolment(*target, *author, *hlc, *expires_at);
            }
        }
        for (target, entries) in &other.revocations {
            for (author, op_hlc, horizon) in entries {
                self.revocations
                    .entry(*target)
                    .or_default()
                    .insert((*author, *op_hlc, *horizon));
            }
        }
        for (target, by_prefix) in &other.acl_grants {
            for (prefix, entries) in by_prefix {
                for (author, hlc) in entries {
                    self.keep_acl_grant(*target, *author, *hlc, prefix.clone());
                }
            }
        }
        for ((target, prefix), entries) in &other.acl_retractions {
            for (author, op_hlc, horizon) in entries {
                self.acl_retractions
                    .entry((*target, prefix.clone()))
                    .or_default()
                    .insert((*author, *op_hlc, *horizon));
            }
        }
        Ok(())
    }

    /// Vrai si `key` n'est pas une clé d'administration, n'est pas révoquée à `hlc`, et a
    /// au moins un enrôlement dont l'auteur n'était pas révoqué à l'HLC de cet enrôlement et
    /// qui n'est pas expiré à `hlc` (sans expiration, ou `hlc` inférieur ou égal à son
    /// `expires_at`).
    ///
    /// Une clé est révoquée à `hlc` si son horizon effectif est 0 (même pour `hlc` 0) ou
    /// strictement inférieur à `hlc`.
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

    /// Horizon effectif de révocation d'une clé d'administration : le `k_admin`-ième plus petit
    /// des plus petits horizons par auteur distinct ayant voté contre elle, ou `None` si moins
    /// de `k_admin` auteurs distincts ont voté.
    fn admin_horizon(&self, admin: &PublicKey) -> Option<Hlc> {
        let entries = self.revocations.get(admin)?;
        let mut per_author: BTreeMap<PublicKey, Hlc> = BTreeMap::new();
        for (author, _, horizon) in entries {
            keep_min_horizon(&mut per_author, *author, *horizon);
        }
        if per_author.len() < self.config.k_admin {
            return None;
        }
        let mut horizons: Vec<Hlc> = per_author.into_values().collect();
        horizons.sort_unstable();
        self.config
            .k_admin
            .checked_sub(1)
            .and_then(|index| horizons.get(index).copied())
    }

    fn window_index(&self, hlc: Hlc) -> u64 {
        slice_of(hlc, self.config.solo_window.0)
    }

    fn is_deep(&self, op_hlc: Hlc, horizon: Hlc) -> bool {
        horizon == Hlc::from_raw(0)
            || physical_ms(op_hlc).saturating_sub(physical_ms(horizon))
                > self.config.max_solo_horizon_depth.0
    }

    fn record_valid(&self, author: &PublicKey, op_hlc: Hlc) -> bool {
        !self.is_revoked_at(author, op_hlc)
    }

    fn add_terrain_entries(
        earliest: &mut BTreeMap<TerrainTarget, Hlc>,
        target: TerrainTarget,
        op_hlc: Hlc,
    ) {
        match earliest.entry(target) {
            Entry::Vacant(slot) => {
                slot.insert(op_hlc);
            }
            Entry::Occupied(mut slot) => {
                let current = *slot.get();
                slot.insert(current.min(op_hlc));
            }
        }
    }

    /// Vrai si `author` n'a pas dépassé son quota de cibles terrain distinctes dans la tranche
    /// de `op_hlc` pour `target`.
    fn within_solo_quota(&self, author: &PublicKey, op_hlc: Hlc, target: &TerrainTarget) -> bool {
        let window = self.window_index(op_hlc);
        let mut earliest: BTreeMap<TerrainTarget, Hlc> = BTreeMap::new();
        for (target_key, entries) in &self.revocations {
            if self.anchor.contains(target_key) {
                continue;
            }
            for (entry_author, entry_hlc, _) in entries {
                if entry_author != author {
                    continue;
                }
                if self.window_index(*entry_hlc) != window {
                    continue;
                }
                Self::add_terrain_entries(
                    &mut earliest,
                    TerrainTarget::Key(*target_key),
                    *entry_hlc,
                );
            }
        }
        for ((target_key, prefix), entries) in &self.acl_retractions {
            for (entry_author, entry_hlc, _) in entries {
                if entry_author != author {
                    continue;
                }
                if self.window_index(*entry_hlc) != window {
                    continue;
                }
                Self::add_terrain_entries(
                    &mut earliest,
                    TerrainTarget::Acl(*target_key, prefix.clone()),
                    *entry_hlc,
                );
            }
        }
        let mut ranked: Vec<(Hlc, TerrainTarget)> = earliest
            .into_iter()
            .map(|(target, hlc)| (hlc, target))
            .collect();
        ranked.sort_unstable();
        ranked
            .iter()
            .take(self.config.solo_revocations_per_window)
            .any(|(_, candidate)| candidate == target)
    }

    fn terrain_horizon(&self, target: &TerrainTarget) -> Option<Hlc> {
        let entries = match target {
            TerrainTarget::Key(key) => self.revocations.get(key)?,
            TerrainTarget::Acl(key, prefix) => self.acl_retractions.get(&(*key, prefix.clone()))?,
        };
        let mut solo: Option<Hlc> = None;
        let mut per_author: BTreeMap<PublicKey, Hlc> = BTreeMap::new();
        for (author, op_hlc, horizon) in entries {
            if !self.record_valid(author, *op_hlc) {
                continue;
            }
            keep_min_horizon(&mut per_author, *author, *horizon);
            if self.is_deep(*op_hlc, *horizon) || !self.within_solo_quota(author, *op_hlc, target) {
                continue;
            }
            solo = Some(match solo {
                Some(current) => current.min(*horizon),
                None => *horizon,
            });
        }
        let threshold = if per_author.len() >= self.config.k_admin {
            let mut horizons: Vec<Hlc> = per_author.into_values().collect();
            horizons.sort_unstable();
            self.config
                .k_admin
                .checked_sub(1)
                .and_then(|index| horizons.get(index).copied())
        } else {
            None
        };
        match (solo, threshold) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (Some(only), None) | (None, Some(only)) => Some(only),
            (None, None) => None,
        }
    }

    /// Horizon effectif de retrait ACL du couple `(target, prefix)`.
    fn acl_retraction_horizon(&self, target: &PublicKey, prefix: &EntityPrefix) -> Option<Hlc> {
        self.terrain_horizon(&TerrainTarget::Acl(*target, prefix.clone()))
    }

    /// Vrai si l'horizon effectif de révocation de `key` est 0 (même pour `hlc` 0) ou
    /// strictement inférieur à `hlc`. Ne dit rien de l'enrôlement.
    #[must_use]
    pub fn is_revoked_at(&self, key: &PublicKey, hlc: Hlc) -> bool {
        self.revocation_horizon(key)
            .is_some_and(|horizon| horizon == Hlc::from_raw(0) || hlc > horizon)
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
        let mut revocations = Vec::new();
        for (target, entries) in &self.revocations {
            for (author, op_hlc, horizon) in entries {
                revocations.push(Value::Array(alloc::vec![
                    Value::Bytes(target.0.to_vec()),
                    Value::Bytes(author.0.to_vec()),
                    Value::Unsigned(op_hlc.to_raw()),
                    Value::Unsigned(horizon.to_raw()),
                ]));
            }
        }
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
        for ((target, prefix), entries) in &self.acl_retractions {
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

    /// Horizon de révocation effectif retenu pour `key`, ou `None` si la clé n'est pas révoquée.
    #[must_use]
    pub fn revocation_horizon(&self, key: &PublicKey) -> Option<Hlc> {
        if self.anchor.contains(key) {
            self.admin_horizon(key)
        } else {
            self.terrain_horizon(&TerrainTarget::Key(*key))
        }
    }

    /// Horizon à partir duquel `key` n'est plus autorisée pour la garde : le plus petit entre
    /// son horizon de révocation effectif et la fin de sa couverture d'enrôlement valide, zéro
    /// si elle n'a plus d'enrôlement valide, `None` si elle reste autorisée sans horizon.
    #[must_use]
    pub fn authorization_cutoff(&self, key: &PublicKey) -> Option<Hlc> {
        if self.anchor.contains(key) {
            return self.revocation_horizon(key);
        }
        let own_horizon = self.revocation_horizon(key);
        match self.enrolment_coverage(key) {
            EnrolmentCoverage::None => Some(Hlc::from_raw(0)),
            EnrolmentCoverage::Until(expires_at) => Some(match own_horizon {
                Some(horizon) => horizon.min(expires_at),
                None => expires_at,
            }),
            EnrolmentCoverage::Unlimited => own_horizon,
        }
    }

    /// Clés cibles d'un enrôlement signé par `admin`, triées par clé publique.
    #[must_use]
    pub fn enrolment_targets(&self, admin: &PublicKey) -> Vec<PublicKey> {
        self.enrolments
            .iter()
            .filter(|(_, entries)| entries.iter().any(|(author, _, _)| author == admin))
            .map(|(target, _)| *target)
            .collect()
    }

    /// Clés cibles dont un enrôlement, une révocation, un octroi ACL ou un retrait ACL a été
    /// signé par `admin` : une révocation de `admin` peut invalider ces règles et impose leur
    /// recalcul. Rend les clés cibles triées par clé publique, sans doublon.
    #[must_use]
    pub fn affected_by_revocation(&self, admin: &PublicKey) -> Vec<PublicKey> {
        self.targets_of_admin(admin).into_iter().collect()
    }

    /// Clés effectivement révoquées et leur horizon effectif, triées par clé publique.
    pub fn revocations(&self) -> impl Iterator<Item = (PublicKey, Hlc)> + '_ {
        self.revocations
            .keys()
            .filter_map(|key| self.revocation_horizon(key).map(|horizon| (*key, horizon)))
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
