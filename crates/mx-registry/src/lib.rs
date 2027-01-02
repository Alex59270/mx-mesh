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
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::borrow::Borrow;
use core::cell::Cell;

use mx_core::{
    AuthorFingerprint, CodecError, DataClass, EntityName, EntityPrefix, EntityPrefixError, Hlc,
    Map, Millis, NameError, Operation, Priority, PublicKey, Value, VerifiedOp,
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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct PrefixKey(EntityPrefix);

impl Borrow<str> for PrefixKey {
    fn borrow(&self) -> &str {
        self.0.as_str()
    }
}

trait AclKey {
    fn key_parts(&self) -> (PublicKey, &str);
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct AclRetractionKey {
    target: PublicKey,
    prefix: EntityPrefix,
}

impl AclKey for AclRetractionKey {
    fn key_parts(&self) -> (PublicKey, &str) {
        (self.target, self.prefix.as_str())
    }
}

impl AclKey for (PublicKey, &str) {
    fn key_parts(&self) -> (PublicKey, &str) {
        *self
    }
}

impl<'a> Borrow<dyn AclKey + 'a> for AclRetractionKey {
    fn borrow(&self) -> &(dyn AclKey + 'a) {
        self
    }
}

impl PartialEq for dyn AclKey + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.key_parts() == other.key_parts()
    }
}

impl Eq for dyn AclKey + '_ {}

impl PartialOrd for dyn AclKey + '_ {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for dyn AclKey + '_ {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.key_parts().cmp(&other.key_parts())
    }
}

type AclGrants = BTreeMap<PublicKey, BTreeMap<PrefixKey, BTreeSet<(PublicKey, Hlc)>>>;
type AclRetractions = BTreeMap<AclRetractionKey, BTreeSet<(PublicKey, Hlc, Hlc)>>;

/// Registre de clés d'un théâtre.
///
/// Ne retient que des opérations entrées par [`Registry::admit`] ou réunies par
/// [`Registry::merge`] : une violation est une
/// erreur et le registre reste inchangé. La validité est évaluée à la requête, pas à
/// l'entrée : l'état ne dépend pas de l'ordre de réception.
#[derive(Debug)]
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
    /// Clé cible, puis préfixe, puis (auteur, HLC de l'opération, horizon) de chaque retrait ACL.
    acl_retractions: AclRetractions,
    cached_fingerprint: Cell<Option<RegistryFingerprint>>,
    #[cfg(test)]
    fingerprint_computations: Cell<usize>,
}

impl Clone for Registry {
    fn clone(&self) -> Self {
        Self {
            theatre: self.theatre.clone(),
            anchor: self.anchor.clone(),
            config: self.config,
            enrolments: self.enrolments.clone(),
            revocations: self.revocations.clone(),
            acl_grants: self.acl_grants.clone(),
            acl_retractions: self.acl_retractions.clone(),
            cached_fingerprint: Cell::new(self.cached_fingerprint.get()),
            #[cfg(test)]
            fingerprint_computations: Cell::new(0),
        }
    }
}

impl PartialEq for Registry {
    fn eq(&self, other: &Self) -> bool {
        self.theatre == other.theatre
            && self.anchor == other.anchor
            && self.config == other.config
            && self.enrolments == other.enrolments
            && self.revocations == other.revocations
            && self.acl_grants == other.acl_grants
            && self.acl_retractions == other.acl_retractions
    }
}

impl Eq for Registry {}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TerrainTargetRef<'a> {
    Key(PublicKey),
    Acl(PublicKey, &'a str),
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

fn update_best(floor: Option<Hlc>, candidate: Hlc, best: &mut Option<Hlc>, ties: &mut usize) {
    if floor.is_some_and(|bound| candidate <= bound) {
        return;
    }
    match *best {
        None => {
            *best = Some(candidate);
            *ties = 1;
        }
        Some(current) if candidate < current => {
            *best = Some(candidate);
            *ties = 1;
        }
        Some(current) if candidate == current => {
            *ties = ties.saturating_add(1);
        }
        Some(_) => {}
    }
}

/// Calcule le `k`-ième plus petit des plus petits horizons par auteur distinct présent dans
/// `entries` (trié par auteur) et satisfaisant `include`, sans allocation.
fn kth_smallest_author_horizon(
    entries: &BTreeSet<(PublicKey, Hlc, Hlc)>,
    k: usize,
    mut include: impl FnMut(&PublicKey, Hlc) -> bool,
) -> Option<Hlc> {
    let mut floor: Option<Hlc> = None;
    let mut remaining = k;
    loop {
        let mut best: Option<Hlc> = None;
        let mut ties = 0_usize;
        let mut current: Option<(PublicKey, Hlc)> = None;
        for (author, op_hlc, horizon) in entries {
            if !include(author, *op_hlc) {
                continue;
            }
            match &mut current {
                Some((prev_author, min_horizon)) if prev_author == author => {
                    *min_horizon = (*min_horizon).min(*horizon);
                }
                _ => {
                    if let Some((_, min_horizon)) = current {
                        update_best(floor, min_horizon, &mut best, &mut ties);
                    }
                    current = Some((*author, *horizon));
                }
            }
        }
        if let Some((_, min_horizon)) = current {
            update_best(floor, min_horizon, &mut best, &mut ties);
        }
        let found = best?;
        if remaining <= ties {
            return Some(found);
        }
        remaining = remaining.saturating_sub(ties);
        floor = Some(found);
    }
}

/// Les cinq préfixes relatifs au théâtre qui couvrent `entity`, de `""` au nom relatif complet.
fn entity_prefixes(entity: &EntityName) -> [&str; 5] {
    let Some((_, after_leading)) = entity.as_str().split_once('/') else {
        return [""; 5];
    };
    let Some((_, relative)) = after_leading.split_once('/') else {
        return [""; 5];
    };
    let mut slashes = relative.match_indices('/').map(|(pos, _)| pos);
    let p1 = slashes
        .next()
        .and_then(|pos| relative.get(..pos))
        .unwrap_or(relative);
    let p2 = slashes
        .next()
        .and_then(|pos| relative.get(..pos))
        .unwrap_or(relative);
    let p3 = slashes
        .next()
        .and_then(|pos| relative.get(..pos))
        .unwrap_or(relative);
    ["", p1, p2, p3, relative]
}

#[cfg_attr(test, derive(Debug, PartialEq))]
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
        let anchor = mx_core::ordered::set(anchor);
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
        let anchor = mx_core::ordered::set(anchor);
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
            cached_fingerprint: Cell::new(None),
            #[cfg(test)]
            fingerprint_computations: Cell::new(0),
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
        let (kind, fingerprint) = self.check_header(op)?;
        if !self.anchor.contains(&op.author()) {
            return Err(RegistryError::AuthorOutsideAnchor(op.author()));
        }
        let content = check_target(op, kind, fingerprint)?;
        let target = content.key();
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

    /// Les contrôles d'entrée qui précèdent celui de l'auteur : théâtre, nom, classe, priorité.
    fn check_header(&self, op: &Operation) -> Result<(EntityKind, KeyFingerprint), RegistryError> {
        let name = op.id();
        if name.theatre() != self.theatre {
            return Err(RegistryError::ForeignTheatre {
                expected: self.theatre.clone(),
                found: name.theatre().to_owned(),
            });
        }
        let header =
            name_fingerprint(name).ok_or_else(|| RegistryError::MalformedName(name.clone()))?;
        if op.class() != DataClass::State {
            return Err(RegistryError::WrongClass(op.class()));
        }
        if op.priority() != Priority::Flash {
            return Err(RegistryError::WrongPriority(op.priority()));
        }
        Ok(header)
    }

    /// Clé que `op` vise, si `op` est une révocation bien formée de ce théâtre, qu'une clé de
    /// l'ancre l'ait signée ou non. `op` n'est pas admise.
    ///
    /// `Some` ne dit pas que la clé est révoquée : après admission des opérations de l'ancre,
    /// [`revocation_horizon`](Self::revocation_horizon) le dit.
    #[must_use]
    pub fn revocation_target(&self, op: &VerifiedOp) -> Option<PublicKey> {
        let op = op.op();
        let (kind, fingerprint) = self.check_header(op).ok()?;
        match check_target(op, kind, fingerprint).ok()? {
            Content::Revocation(target, _) => Some(target),
            _ => None,
        }
    }

    /// Applique en place une mise à jour obtenue via [`Registry::validate`].
    ///
    /// Rend les effets observables par le moteur : clés dont l'autorisation ou l'horizon de
    /// révocation effectif a changé, clés cibles dont les règles ACL ont changé, et clés dont
    /// la coupure de garde a apparu ou baissé.
    pub fn apply(&mut self, update: RegistryUpdate) -> RegistryChange {
        let candidates = self.candidates_for(&update);
        let before: BTreeMap<PublicKey, KeyDescriptor> =
            mx_core::ordered::map(candidates.iter().map(|key| (*key, self.describe(key))));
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
                    .entry(AclRetractionKey { target, prefix })
                    .or_default()
                    .insert((author, op_hlc, horizon));
            }
        }
        self.cached_fingerprint.set(None);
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

    /// Vrai si [`apply`](Self::apply) de `update` ne changerait rien : le registre a déjà ce
    /// qu'elle porte.
    #[must_use]
    pub fn holds(&self, update: &RegistryUpdate) -> bool {
        match &update.0 {
            UpdateKind::Enrolment {
                target,
                author,
                hlc,
                expires_at,
            } => self
                .enrolments
                .get(target)
                .is_some_and(|held| held.contains(&(*author, *hlc, *expires_at))),
            UpdateKind::Revocation {
                target,
                author,
                op_hlc,
                horizon,
            } => self
                .revocations
                .get(target)
                .is_some_and(|held| held.contains(&(*author, *op_hlc, *horizon))),
            UpdateKind::AclGrant {
                target,
                author,
                hlc,
                prefix,
            } => self
                .acl_grants
                .get(target)
                .and_then(|grants| grants.get(prefix.as_str()))
                .is_some_and(|held| held.contains(&(*author, *hlc))),
            UpdateKind::AclRetraction {
                target,
                author,
                op_hlc,
                horizon,
                prefix,
            } => self
                .acl_retractions
                .get(&AclRetractionKey {
                    target: *target,
                    prefix: prefix.clone(),
                })
                .is_some_and(|held| held.contains(&(*author, *op_hlc, *horizon))),
        }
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
        for (retraction_key, entries) in &self.acl_retractions {
            for (entry_author, entry_hlc, _) in entries {
                if entry_author != author {
                    continue;
                }
                if self.window_index(*entry_hlc) != window {
                    continue;
                }
                candidates.insert(retraction_key.target);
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
        for (retraction_key, entries) in &self.acl_retractions {
            if entries.iter().any(|(author, _, _)| author == admin) {
                targets.insert(retraction_key.target);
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
            prefixes.extend(by_prefix.keys().map(|prefix| prefix.0.clone()));
        }
        for retraction_key in self.acl_retractions.keys() {
            if retraction_key.target == *key {
                prefixes.insert(retraction_key.prefix.clone());
            }
        }
        let acl = mx_core::ordered::map(prefixes.into_iter().map(|prefix| {
            let has_valid_grant = self
                .acl_grants
                .get(key)
                .and_then(|by_prefix| by_prefix.get(prefix.as_str()))
                .is_some_and(|entries| {
                    entries
                        .iter()
                        .any(|(author, hlc)| !self.is_revoked_at(author, *hlc))
                });
            let cut = self.acl_retraction_horizon(key, prefix.as_str());
            (
                prefix,
                PrefixDescriptor {
                    has_valid_grant,
                    cut,
                },
            )
        }));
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
                    self.keep_acl_grant(*target, *author, *hlc, prefix.0.clone());
                }
            }
        }
        for (retraction_key, entries) in &other.acl_retractions {
            for (author, op_hlc, horizon) in entries {
                self.acl_retractions
                    .entry(retraction_key.clone())
                    .or_default()
                    .insert((*author, *op_hlc, *horizon));
            }
        }
        self.cached_fingerprint.set(None);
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

    /// Vrai si ce sont les révocations qui écartent `key` à `hlc` : un de ses enrôlements la
    /// couvrirait à cet instant, mais elle, ou l'auteur de cet enrôlement, est révoquée. Faux pour
    /// une clé jamais enrôlée, donc pour une clé d'administration, et pour une simple expiration.
    #[must_use]
    pub fn is_cut_by_revocation(&self, key: &PublicKey, hlc: Hlc) -> bool {
        !self.is_authorized(key, hlc)
            && self.enrolments.get(key).is_some_and(|enrolments| {
                enrolments
                    .iter()
                    .any(|(_, _, expires_at)| expires_at.is_none_or(|expires| hlc <= expires))
            })
    }

    /// Vrai si `key` est une clé d'administration de l'ancre : connue du registre, mais jamais
    /// autorisée à écrire hors de la cellule réservée.
    #[must_use]
    pub fn is_anchor(&self, key: &PublicKey) -> bool {
        self.anchor.contains(key)
    }

    /// Clés d'administration de l'ancre, en ordre croissant.
    pub fn anchor(&self) -> impl Iterator<Item = PublicKey> + '_ {
        self.anchor.iter().copied()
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
        mx_core::sort::sort(&mut candidates);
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
            .entry(PrefixKey(prefix))
            .or_default()
            .insert((author, hlc));
    }

    /// Horizon effectif de révocation d'une clé d'administration : le `k_admin`-ième plus petit
    /// des plus petits horizons par auteur distinct ayant voté contre elle, ou `None` si moins
    /// de `k_admin` auteurs distincts ont voté.
    fn admin_horizon(&self, admin: &PublicKey) -> Option<Hlc> {
        let entries = self.revocations.get(admin)?;
        kth_smallest_author_horizon(entries, self.config.k_admin, |_, _| true)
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

    fn earliest_in_window(
        &self,
        entries: &BTreeSet<(PublicKey, Hlc, Hlc)>,
        author: &PublicKey,
        window: u64,
    ) -> Option<Hlc> {
        let start = (*author, Hlc::from_raw(0), Hlc::from_raw(0));
        entries
            .range(start..)
            .take_while(|(entry_author, _, _)| entry_author == author)
            .find_map(|(_, entry_hlc, _)| {
                (self.window_index(*entry_hlc) == window).then_some(*entry_hlc)
            })
    }

    /// Vrai si `author` n'a pas dépassé son quota de cibles terrain distinctes dans la tranche
    /// de `op_hlc` pour `target`.
    fn within_solo_quota(
        &self,
        author: &PublicKey,
        op_hlc: Hlc,
        target: TerrainTargetRef<'_>,
        target_entries: &BTreeSet<(PublicKey, Hlc, Hlc)>,
    ) -> bool {
        let limit = self.config.solo_revocations_per_window;
        if limit == 0 {
            return false;
        }
        let window = self.window_index(op_hlc);
        let Some(target_earliest) = self.earliest_in_window(target_entries, author, window) else {
            return false;
        };
        let mut before = 0_usize;
        for (target_key, entries) in &self.revocations {
            if self.anchor.contains(target_key) {
                continue;
            }
            let candidate = TerrainTargetRef::Key(*target_key);
            if let Some(earliest) = self.earliest_in_window(entries, author, window) {
                if (earliest, candidate) < (target_earliest, target) {
                    before = before.saturating_add(1);
                    if before == limit {
                        return false;
                    }
                }
            }
        }
        for (retraction_key, entries) in &self.acl_retractions {
            let candidate =
                TerrainTargetRef::Acl(retraction_key.target, retraction_key.prefix.as_str());
            if let Some(earliest) = self.earliest_in_window(entries, author, window) {
                if (earliest, candidate) < (target_earliest, target) {
                    before = before.saturating_add(1);
                    if before == limit {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn terrain_horizon(&self, target: TerrainTargetRef<'_>) -> Option<Hlc> {
        let entries = match target {
            TerrainTargetRef::Key(key) => self.revocations.get(&key)?,
            TerrainTargetRef::Acl(key, prefix) => {
                let lookup: &dyn AclKey = &(key, prefix);
                self.acl_retractions.get(lookup)?
            }
        };
        let mut solo: Option<Hlc> = None;
        for (author, op_hlc, horizon) in entries {
            if !self.record_valid(author, *op_hlc) {
                continue;
            }
            if self.is_deep(*op_hlc, *horizon)
                || !self.within_solo_quota(author, *op_hlc, target, entries)
            {
                continue;
            }
            solo = Some(match solo {
                Some(current) => current.min(*horizon),
                None => *horizon,
            });
        }
        let threshold = kth_smallest_author_horizon(entries, self.config.k_admin, |author, hlc| {
            self.record_valid(author, hlc)
        });
        match (solo, threshold) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (Some(only), None) | (None, Some(only)) => Some(only),
            (None, None) => None,
        }
    }

    /// Horizon effectif de retrait ACL du couple `(target, prefix)`.
    fn acl_retraction_horizon(&self, target: &PublicKey, prefix: &str) -> Option<Hlc> {
        self.terrain_horizon(TerrainTargetRef::Acl(*target, prefix))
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
        if let Some(cached) = self.cached_fingerprint.get() {
            return cached;
        }
        let fingerprint = self.compute_fingerprint();
        self.cached_fingerprint.set(Some(fingerprint));
        fingerprint
    }

    fn compute_fingerprint(&self) -> RegistryFingerprint {
        #[cfg(test)]
        self.fingerprint_computations
            .set(self.fingerprint_computations.get().saturating_add(1));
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
                        Value::Text(prefix.0.as_str().to_owned()),
                        Value::Bytes(author.0.to_vec()),
                        Value::Unsigned(hlc.to_raw()),
                    ]));
                }
            }
        }
        let mut acl_retractions = Vec::new();
        for (retraction_key, entries) in &self.acl_retractions {
            for (author, op_hlc, horizon) in entries {
                acl_retractions.push(Value::Array(alloc::vec![
                    Value::Bytes(retraction_key.target.0.to_vec()),
                    Value::Text(retraction_key.prefix.as_str().to_owned()),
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
            self.terrain_horizon(TerrainTargetRef::Key(*key))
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
        entity_prefixes(entity).into_iter().any(|prefix| {
            by_prefix.get(prefix).is_some_and(|entries| {
                entries
                    .iter()
                    .any(|(admin, grant_hlc)| !self.is_revoked_at(admin, *grant_hlc))
                    && !self.acl_cut_at(author, prefix, hlc)
            })
        })
    }
}

impl Registry {
    fn acl_cut_at(&self, target: &PublicKey, prefix: &str, hlc: Hlc) -> bool {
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

/// Le contenu est une map de scalaires et de chaînes.
const CONTENT_DEPTH: usize = 1;

fn check_content(payload: &[u8], kind: EntityKind) -> Result<Content, RegistryError> {
    check_content_within(payload, kind, CONTENT_DEPTH)
}

fn check_content_within(
    payload: &[u8],
    kind: EntityKind,
    depth: usize,
) -> Result<Content, RegistryError> {
    let value = Value::decode_within(payload, depth).map_err(RegistryError::InvalidContent)?;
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

/// Contenu de `op`, dont la clé visée a l'empreinte du nom et est utilisable.
fn check_target(
    op: &Operation,
    kind: EntityKind,
    fingerprint: KeyFingerprint,
) -> Result<Content, RegistryError> {
    let content = check_content(op.payload(), kind)?;
    let target = content.key();
    if key_fingerprint(&target) != fingerprint {
        return Err(RegistryError::KeyMismatch {
            name: op.id().clone(),
            key: target,
        });
    }
    check_usable(target)?;
    Ok(content)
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

#[cfg(test)]
mod depth_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use mx_core::Operation;
    use mx_crypto::{open, seal, Ed25519Signer};
    use mx_ports::Signer;

    fn signed_op(
        signer: &Ed25519Signer,
        entity: EntityName,
        payload: Vec<u8>,
        hlc: u64,
    ) -> VerifiedOp {
        let op = Operation::new(
            entity,
            Vec::new(),
            Hlc::from_raw(hlc),
            signer.public_key(),
            Priority::Flash,
            payload,
        )
        .expect("opération valide");
        open(seal(&op, signer).expect("signature valide")).expect("ouverture valide")
    }

    #[test]
    fn fingerprint_is_cached_and_invalidated_only_on_admitted_mutations() {
        let admin = Ed25519Signer::from_seed([0xa1; 32]);
        let outsider = Ed25519Signer::from_seed([0xee; 32]);
        let node = Ed25519Signer::from_seed([0x01; 32]).public_key();
        let other = Ed25519Signer::from_seed([0x02; 32]).public_key();

        let mut reg = Registry::new("t1", [admin.public_key()]).expect("registre valide");
        let fp0 = reg.fingerprint();
        assert_eq!(reg.fingerprint(), fp0);
        assert_eq!(reg.fingerprint(), fp0);
        assert_eq!(
            reg.fingerprint_computations.get(),
            1,
            "les appels répétés doivent lire le cache sans rehacher"
        );

        // Une admission refusée n'invalide pas le cache.
        let (bad_name, bad_payload) = enrolment("t1", &node).expect("enrôlement");
        let bad_op = signed_op(&outsider, bad_name, bad_payload, 100);
        assert!(reg.admit(&bad_op).is_err());
        assert_eq!(reg.fingerprint(), fp0);
        assert_eq!(reg.fingerprint_computations.get(), 1);

        // Un enrôlement admis invalide le cache et recalcule l'empreinte.
        let (enrol_name, enrol_payload) = enrolment("t1", &node).expect("enrôlement");
        let enrol_op = signed_op(&admin, enrol_name, enrol_payload, 100);
        reg.admit(&enrol_op).expect("enrôlement valide");
        let fp1 = reg.fingerprint();
        assert_ne!(fp1, fp0);
        assert_eq!(reg.fingerprint(), fp1);
        assert_eq!(reg.fingerprint_computations.get(), 2);

        // Un octroi ACL invalide le cache.
        let prefix: EntityPrefix = "c42/state".parse().expect("préfixe");
        let (grant_name, grant_payload) = acl_grant("t1", &node, &prefix).expect("octroi");
        reg.admit(&signed_op(&admin, grant_name, grant_payload, 200))
            .expect("octroi valide");
        let fp2 = reg.fingerprint();
        assert_ne!(fp2, fp1);
        assert_eq!(reg.fingerprint_computations.get(), 3);

        // Un retrait ACL invalide le cache.
        let (ret_name, ret_payload) =
            acl_retraction("t1", &node, &prefix, Hlc::from_raw(150)).expect("retrait");
        reg.admit(&signed_op(&admin, ret_name, ret_payload, 300))
            .expect("retrait valide");
        let fp3 = reg.fingerprint();
        assert_ne!(fp3, fp2);
        assert_eq!(reg.fingerprint_computations.get(), 4);

        // Une révocation invalide le cache.
        let (rev_name, rev_payload) = revocation("t1", &node, Hlc::from_raw(250)).expect("rév.");
        reg.admit(&signed_op(&admin, rev_name, rev_payload, 400))
            .expect("révocation valide");
        let fp4 = reg.fingerprint();
        assert_ne!(fp4, fp3);
        assert_eq!(reg.fingerprint_computations.get(), 5);

        // Un merge invalide le cache ; un merge refusé non.
        let wrong_theatre = Registry::new("t2", [admin.public_key()]).expect("registre t2");
        assert!(reg.merge(&wrong_theatre).is_err());
        assert_eq!(reg.fingerprint(), fp4);
        assert_eq!(reg.fingerprint_computations.get(), 5);

        let mut remote = Registry::new("t1", [admin.public_key()]).expect("registre distant");
        let (other_name, other_payload) = enrolment("t1", &other).expect("enrôlement");
        remote
            .admit(&signed_op(&admin, other_name, other_payload, 500))
            .expect("enrôlement distant");
        reg.merge(&remote).expect("fusion valide");
        let fp5 = reg.fingerprint();
        assert_ne!(fp5, fp4);
        assert_eq!(reg.fingerprint(), fp5);
        assert_eq!(reg.fingerprint_computations.get(), 6);

        // Deux registres de même contenu restent égaux indépendamment de l'état du cache.
        let uncached = reg.clone();
        uncached.cached_fingerprint.set(None);
        assert_eq!(reg, uncached);
        assert_eq!(uncached.fingerprint(), fp5);
        assert_eq!(uncached.fingerprint_computations.get(), 1);

        let fresh_copy = Registry::new("t1", [admin.public_key()]).expect("copie");
        let fresh_cached = fresh_copy.clone();
        let _ = fresh_cached.fingerprint();
        assert_eq!(fresh_copy, fresh_cached);
    }

    #[test]
    fn registry_equality_distinguishes_every_semantic_field() {
        let admin_a = Ed25519Signer::from_seed([0xa1; 32]);
        let admin_b = Ed25519Signer::from_seed([0xa2; 32]);
        let node = Ed25519Signer::from_seed([0x01; 32]).public_key();
        let base = Registry::new("t1", [admin_a.public_key()]).expect("base");

        assert_ne!(
            base,
            Registry::new("t2", [admin_a.public_key()]).expect("t2")
        );
        assert_ne!(
            base,
            Registry::new("t1", [admin_b.public_key()]).expect("ancre")
        );
        assert_ne!(
            base,
            Registry::with_config(
                "t1",
                [admin_a.public_key()],
                RegistryConfig::for_anchor(1).with_solo_revocations_per_window(1),
            )
            .expect("config")
        );

        let mut with_enrol = base.clone();
        let (n, p) = enrolment("t1", &node).expect("enrôlement");
        with_enrol
            .admit(&signed_op(&admin_a, n, p, 10))
            .expect("ok");
        assert_ne!(base, with_enrol);

        let mut with_rev = base.clone();
        let (n, p) = revocation("t1", &node, Hlc::from_raw(5)).expect("rév.");
        with_rev.admit(&signed_op(&admin_a, n, p, 10)).expect("ok");
        assert_ne!(base, with_rev);

        let prefix: EntityPrefix = "c42".parse().expect("préfixe");
        let mut with_grant = base.clone();
        let (n, p) = acl_grant("t1", &node, &prefix).expect("octroi");
        with_grant
            .admit(&signed_op(&admin_a, n, p, 10))
            .expect("ok");
        assert_ne!(base, with_grant);

        let mut with_ret = base.clone();
        let (n, p) = acl_retraction("t1", &node, &prefix, Hlc::from_raw(5)).expect("retrait");
        with_ret.admit(&signed_op(&admin_a, n, p, 10)).expect("ok");
        assert_ne!(base, with_ret);

        let anchor: Vec<PublicKey> = base.anchor().collect();
        assert_eq!(anchor, alloc::vec![admin_a.public_key()]);

        let k1 = AclRetractionKey {
            target: node,
            prefix: "c42".parse().expect("préfixe"),
        };
        let k2 = AclRetractionKey {
            target: node,
            prefix: "c43".parse().expect("préfixe"),
        };
        let r1: &dyn AclKey = &k1;
        let r2: &dyn AclKey = &k2;
        let borrowed: &dyn AclKey = &(node, "c42");
        assert!(r1 == borrowed);
        assert!(r1 != r2);
        assert_eq!(r1.partial_cmp(borrowed), Some(core::cmp::Ordering::Equal));
        assert_eq!(r1.partial_cmp(r2), Some(core::cmp::Ordering::Less));
    }
}
