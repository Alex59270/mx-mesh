//! Ports de l'architecture hexagonale : le contrat entre le cœur et les adaptateurs.
//!
//! | Port | Implémenté par | Appelé par |
//! |---|---|---|
//! | [`Signer`] | `mx-crypto` | le moteur |
//! | [`Store`] | `mx-store-mem`, `mx-store-redb` | le moteur, le journal, la réconciliation |
//! | [`Scheduler`] | `mx-sched` | le moteur |
//! | [`CustodyPolicy`] | `mx-custody` | le moteur |
//! | [`AccessPolicy`] | `AllowAll`, `StaticAccessPolicy` | le moteur |
//! | [`Reconciler`] | `mx-sync` | le moteur |
//! | [`Transport`] | `mx-transport-sim`, `mx-transport-zenoh`, `mx-fec` (décorateur) | la façade |
//! | [`SessionTransport`] | `mx-crypto-link` (`NoiseLink`) | la façade |
//! | [`Adapter`] | l'intégrateur (par exemple `mx-adapter-hydris`) | la façade |
//! | [`OrderHandler`] | personne, volontairement | personne |
//!
//! L'encodage n'est pas un port : ce sont des fonctions de `mx-core`.
//!
//! Le contrat est figé : `tests/contract.rs` et `tests/vocabulary.rs` le protègent.
//!
//! Règles communes :
//!
//! - **Synchrones, sans entrées-sorties cachées dans le cœur**. Le temps arrive en
//!   paramètre ([`Millis`]), jamais lu d'une horloge. Seuls [`Store`], [`Transport`] et
//!   [`Adapter`] touchent au monde extérieur, et ils ne doivent pas bloquer longtemps.
//! - **Budgets en octets** : tout ce qui produit des octets pour le fil reçoit le budget
//!   d'une trame et ne le dépasse jamais.
//! - Les erreurs implémentent `Display` et `core::error::Error`.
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

mod access;

use access::RESERVED_CELL;
pub use access::{AccessPolicy, AllowAll, StaticAccessPolicy};

use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec::Vec;

use mx_core::{
    EntityName, Hlc, Millis, NodeId, OpId, OpMeta, ParentPrefix, Priority, PublicKey, Signature,
    VerifiedOp,
};

/// Trame : bloc d'octets remis au transport, dont la taille ne dépasse jamais le budget de
/// trame ; le transport y ajoute son en-tête.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    Peer(NodeId),
    Broadcast,
}

/// Élément prêt à être mis en file pour émission, avec sa priorité.
///
/// Chaque variante porte sa forme encodée ; l'ordonnanceur en lit la priorité et la taille
/// pour le rangement en priorité stricte dans la trame composite. Pour une opération, il lit
/// aussi `meta` (identité, entité, classe) pour l'héritage de priorité et la coalescence des
/// `obs` ; les octets encodés ne sont pas interprétés par l'ordonnanceur.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outgoing {
    /// Opération : sa priorité est celle de `meta`.
    ///
    /// Invariant attendu : `meta.encoded_len == bytes.len()`.
    Operation {
        meta: OpMeta,
        /// Enveloppe encodée ([`mx_core::Envelope`]) : l'opération et son attestation.
        bytes: Vec<u8>,
    },
    /// Accusé de garde, signé par le gardien. Priorité fixée par le moteur.
    CustodyAck { priority: Priority, bytes: Vec<u8> },
    /// Demande de parents manquants. Priorité héritée de l'opération qui attend.
    ParentRequest { priority: Priority, bytes: Vec<u8> },
    /// Indice de nom : identifiant court et nom complet.
    NameHint { priority: Priority, bytes: Vec<u8> },
    /// Message de réconciliation par plages. Priorité héritée de la passe en cours.
    Sync { priority: Priority, bytes: Vec<u8> },
}

impl Outgoing {
    /// Priorité sous laquelle l'ordonnanceur range l'élément.
    #[must_use]
    pub fn priority(&self) -> Priority {
        match self {
            Self::Operation { meta, .. } => meta.priority,
            Self::CustodyAck { priority, .. }
            | Self::ParentRequest { priority, .. }
            | Self::NameHint { priority, .. }
            | Self::Sync { priority, .. } => *priority,
        }
    }

    /// Taille en octets de la forme encodée, celle qui compte dans le budget de trame.
    #[must_use]
    pub fn encoded_len(&self) -> usize {
        match self {
            Self::Operation { bytes, .. }
            | Self::CustodyAck { bytes, .. }
            | Self::ParentRequest { bytes, .. }
            | Self::NameHint { bytes, .. }
            | Self::Sync { bytes, .. } => bytes.len(),
        }
    }
}

/// Clé d'ordre d'une opération dans la réconciliation : par HLC, puis par identifiant.
///
/// L'ordre dérivé suit les champs : `hlc`, puis `id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SyncKey {
    pub hlc: Hlc,
    pub id: OpId,
}

/// Intervalle semi-ouvert `[lower, upper)` de clés de réconciliation.
///
/// `lower: None` ouvre la plage depuis le début ; `upper: None` l'étend jusqu'à la fin. Un
/// intervalle dont `lower >= upper` est vide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct SyncRange {
    pub lower: Option<SyncKey>,
    pub upper: Option<SyncKey>,
}

impl SyncRange {
    pub const ALL: Self = Self {
        lower: None,
        upper: None,
    };

    #[must_use]
    pub const fn new(lower: Option<SyncKey>, upper: Option<SyncKey>) -> Self {
        Self { lower, upper }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        matches!((self.lower, self.upper), (Some(lo), Some(hi)) if lo >= hi)
    }

    #[must_use]
    pub fn contains(&self, key: &SyncKey) -> bool {
        self.lower.is_none_or(|lo| *key >= lo) && self.upper.is_none_or(|hi| *key < hi)
    }
}

/// Empreinte additive d'une plage d'opérations : nombre d'éléments et somme modulo 2^256
/// (petit-boutiste) de leurs [`OpId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct SyncDigest {
    pub count: u64,
    pub sum: [u8; 32],
}

impl SyncDigest {
    pub const EMPTY: Self = Self {
        count: 0,
        sum: [0; 32],
    };

    #[must_use]
    pub const fn singleton(id: &OpId) -> Self {
        Self {
            count: 1,
            sum: id.0,
        }
    }

    pub fn add_id(&mut self, id: &OpId) {
        self.count = self.count.saturating_add(1);
        self.sum = add_u256_le(self.sum, id.0);
    }

    #[must_use]
    pub fn combine(self, other: Self) -> Self {
        Self {
            count: self.count.saturating_add(other.count),
            sum: add_u256_le(self.sum, other.sum),
        }
    }

    /// Différence `self - prefix` pour deux préfixes emboîtés ; `None` si `self.count < prefix.count`.
    #[must_use]
    pub fn difference(self, prefix: Self) -> Option<Self> {
        let count = self.count.checked_sub(prefix.count)?;
        Some(Self {
            count,
            sum: sub_u256_le(self.sum, prefix.sum),
        })
    }
}

fn to_limbs(bytes: [u8; 32]) -> [u64; 4] {
    let [b0, b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11, b12, b13, b14, b15, b16, b17, b18, b19, b20, b21, b22, b23, b24, b25, b26, b27, b28, b29, b30, b31] =
        bytes;
    [
        u64::from_le_bytes([b0, b1, b2, b3, b4, b5, b6, b7]),
        u64::from_le_bytes([b8, b9, b10, b11, b12, b13, b14, b15]),
        u64::from_le_bytes([b16, b17, b18, b19, b20, b21, b22, b23]),
        u64::from_le_bytes([b24, b25, b26, b27, b28, b29, b30, b31]),
    ]
}

fn from_limbs(limbs: [u64; 4]) -> [u8; 32] {
    let [l0, l1, l2, l3] = limbs;
    let [b0, b1, b2, b3, b4, b5, b6, b7] = l0.to_le_bytes();
    let [b8, b9, b10, b11, b12, b13, b14, b15] = l1.to_le_bytes();
    let [b16, b17, b18, b19, b20, b21, b22, b23] = l2.to_le_bytes();
    let [b24, b25, b26, b27, b28, b29, b30, b31] = l3.to_le_bytes();
    [
        b0, b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11, b12, b13, b14, b15, b16, b17, b18, b19,
        b20, b21, b22, b23, b24, b25, b26, b27, b28, b29, b30, b31,
    ]
}

fn add_u256_le(lhs: [u8; 32], rhs: [u8; 32]) -> [u8; 32] {
    let a = to_limbs(lhs);
    let b = to_limbs(rhs);
    let mut out = [0_u64; 4];
    let mut carry = false;
    for ((slot, x), y) in out.iter_mut().zip(a).zip(b) {
        let (s1, c1) = x.overflowing_add(y);
        let (s2, c2) = s1.overflowing_add(u64::from(carry));
        *slot = s2;
        carry = c1 || c2;
    }
    from_limbs(out)
}

fn sub_u256_le(lhs: [u8; 32], rhs: [u8; 32]) -> [u8; 32] {
    let a = to_limbs(lhs);
    let b = to_limbs(rhs);
    let mut out = [0_u64; 4];
    let mut borrow = false;
    for ((slot, x), y) in out.iter_mut().zip(a).zip(b) {
        let (d1, b1) = x.overflowing_sub(y);
        let (d2, b2) = d1.overflowing_sub(u64::from(borrow));
        *slot = d2;
        borrow = b1 || b2;
    }
    from_limbs(out)
}

/// Message de réconciliation, opaque pour le moteur. Sa taille respecte le budget reçu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncMessage {
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReconcileStep {
    /// Message à renvoyer au pair ; `None` quand la réconciliation est terminée.
    pub reply: Option<SyncMessage>,
    /// Opérations que le pair n'a pas : à lui envoyer (par l'ordonnanceur, priorité
    /// respectée).
    pub to_send: Vec<OpId>,
    /// Opérations que nous n'avons pas : à demander au pair.
    pub to_request: Vec<OpId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inserted {
    New,
    /// L'opération était déjà présente, ou supplantée par une `obs` plus récente de son entité : aucun effet.
    AlreadyPresent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalWrite {
    /// Sa classe est lue dans le nom.
    pub entity: EntityName,
    pub priority: Priority,
    /// Contenu propre à la classe : valeur pour `obs`, opaque pour mx ; delta sous forme
    /// canonique pour `state`.
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityUpdate {
    pub entity: EntityName,
    /// HLC le plus récent pris en compte dans la valeur.
    pub hlc: Hlc,
    /// Contenu opaque de la dernière observation pour `obs`, ou état fusionné du CRDT pour
    /// `state`.
    pub value: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    #[error("données relues incohérentes")]
    Corrupted,
    #[error("erreur du moteur de stockage : {0}")]
    Backend(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TransportError {
    #[error("destinataire injoignable")]
    Unreachable,
    /// Trame que le transport ne peut pas émettre sans fragmentation.
    #[error("trame de {len} octets, le lien en accepte {max}")]
    FrameTooLarge {
        /// Taille de la trame, en octets.
        len: usize,
        /// Taille maximale que le lien accepte, en octets.
        max: usize,
    },
    #[error("transport fermé")]
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReconcileError {
    #[error("message de réconciliation illisible")]
    Malformed,
    #[error("le stockage a échoué pendant la réconciliation")]
    Store(#[source] StoreError),
}

/// Signataire du nœud local. Détient la clé privée ; ne l'expose jamais.
///
/// La vérification n'est pas un port : c'est une fonction pure de `mx-crypto`.
pub trait Signer {
    /// Clé publique du signataire : l'auteur de ses opérations.
    fn public_key(&self) -> PublicKey;

    /// Signe un message. Seuls quatre messages sont signés, séparés par domaine :
    ///
    /// - signature unitaire : `"mx/v1/sig-op" ‖ OpId` ;
    /// - racine d'un lot : `"mx/v1/sig-batch-root" ‖ N (u32 gros-boutiste) ‖ racine` ;
    /// - accusé de garde : `"mx/v1/sig-custody" ‖ empreinte (4 o) ‖ HLC (u64
    ///   gros-boutiste) ‖ préfixes (16 o chacun)` ;
    /// - attestation de la clé d'un lien chiffré : `"mx/v1/link-x25519" ‖ clé X25519 (32 o)`.
    fn sign(&self, msg: &[u8]) -> Signature;
}

/// Journal persistant ou en mémoire des opérations vérifiées.
///
/// Le `Store` range et retrouve ; il ne décide pas. La causalité (parents manquants,
/// têtes) est maintenue par `mx-dag`, qui s'appuie sur ces méthodes.
pub trait Store {
    /// Enregistre une opération vérifiée : les lectures la rendent aussitôt, mais elle n'est durable
    /// qu'après un [`Self::commit`] réussi. Idempotent : une opération déjà présente rend
    /// [`Inserted::AlreadyPresent`] sans rien modifier. Une `obs` n'est conservée que si elle est
    /// la plus récente de son entité selon `(hlc, author, OpId)` : l'`obs` qu'elle supplante est
    /// retirée, [`Self::get`] ne la rend plus, et une `obs` plus ancienne que la dernière connue
    /// rend aussi [`Inserted::AlreadyPresent`].
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError>;

    /// Retrouve une opération par son identifiant.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError>;

    /// Têtes actuelles du DAG de l'entité : les opérations `state` qu'aucune autre ne cite
    /// comme parent.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError>;

    /// Dernière observation retenue pour l'entité, selon l'ordre `(hlc, author)` (départagé
    /// par [`OpId`] à même HLC et même auteur).
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError>;

    /// Enlève du journal l'`obs` retenue pour `entity` : plus aucune lecture ne la rend, et une
    /// `obs` plus ancienne, comme elle, est de nouveau acceptée. Sans `obs` retenue sous ce nom,
    /// rien n'est fait et c'est `Ok` : une `state` n'est jamais enlevée.
    ///
    /// Comme [`Self::insert`], le retrait n'est durable qu'après un [`Self::commit`] réussi.
    ///
    /// `Ok` ne dit pas que ses octets sont effacés du support.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue ; les lectures rendent alors encore l'`obs`.
    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError>;

    /// Rend durable tout ce que [`Self::insert`] et [`Self::remove_obs`] ont changé depuis la
    /// dernière validation réussie ; sans rien à écrire, rien n'est écrit. D'ici là, les lectures
    /// voient ces changements mais un arrêt peut les perdre : détruire le journal ne valide pas.
    ///
    /// `Ok` ne dit pas que quoi que ce soit survit au processus : un journal en mémoire n'a rien
    /// à écrire.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue. Les lectures peuvent alors être en avance sur le
    /// support, et rien ne dit ce qu'il porte : n'envoyez ni n'accusez rien de ce qui en dépend,
    /// et n'employez plus ce journal avant de l'avoir rouvert.
    fn commit(&mut self) -> Result<(), StoreError>;

    /// Parents cités par des opérations stockées mais absents du `Store`.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError>;

    /// Clés de réconciliation strictement supérieures à `after` (toutes si `None`), dans
    /// l'ordre croissant, au plus `limit`.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError>;

    /// Identifiants des opérations stockées dont l'[`OpId`] commence par `prefix`, triés par
    /// [`OpId`].
    ///
    /// L'implémentation par défaut parcourt tout le journal via [`Self::sync_keys`] ; un
    /// adaptateur indexé devrait la surcharger.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn ops_by_prefix(&self, prefix: ParentPrefix) -> Result<Vec<OpId>, StoreError> {
        let mut found = Vec::new();
        scan_sync_keys(self, |key| {
            if key.id.prefix() == prefix {
                found.push(key.id);
            }
            Ok(())
        })?;
        mx_core::sort::sort(&mut found);
        Ok(found)
    }

    /// Identifiants des opérations stockées portant le nom `entity`, triés par [`OpId`].
    ///
    /// L'implémentation par défaut parcourt tout le journal via [`Self::sync_keys`] et
    /// [`Self::get`] ; un adaptateur indexé devrait la surcharger.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn entity_ops(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        let mut found = Vec::new();
        scan_sync_keys(self, |key| {
            if self
                .get(&key.id)?
                .is_some_and(|held| held.op().id() == entity)
            {
                found.push(key.id);
            }
            Ok(())
        })?;
        mx_core::sort::sort(&mut found);
        Ok(found)
    }

    /// Noms d'entités distincts pour lesquels au moins une opération de `author` est présente
    /// dans le journal, triés par [`EntityName`].
    ///
    /// L'implémentation par défaut parcourt tout le journal via [`Self::sync_keys`] et
    /// [`Self::get`] ; un adaptateur indexé devrait la surcharger.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn entities_by_author(&self, author: &PublicKey) -> Result<Vec<EntityName>, StoreError> {
        let mut found = BTreeSet::new();
        scan_sync_keys(self, |key| {
            if let Some(held) = self.get(&key.id)? {
                if held.op().author() == *author {
                    found.insert(held.op().id().clone());
                }
            }
            Ok(())
        })?;
        Ok(found.into_iter().collect())
    }

    /// Page de noms d'entités distincts pour lesquels au moins une opération de `author` est
    /// présente dans le journal, triés par [`EntityName`], strictement après `after` (depuis le
    /// début si `None`), au plus `limit`.
    ///
    /// L'implémentation par défaut replie sur [`Self::entities_by_author`] ; un adaptateur indexé
    /// devrait la surcharger pour ne pas matérialiser toute la liste de l'auteur.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn entities_by_author_page(
        &self,
        author: &PublicKey,
        after: Option<&EntityName>,
        limit: usize,
    ) -> Result<Vec<EntityName>, StoreError> {
        Ok(self
            .entities_by_author(author)?
            .into_iter()
            .filter(|entity| after.is_none_or(|after| entity > after))
            .take(limit)
            .collect())
    }

    /// Clés de réconciliation de priorité `priority` strictement supérieures à `after` (toutes si
    /// `None`), dans l'ordre croissant, au plus `limit`, en excluant la cellule réservée `_mx`.
    ///
    /// L'implémentation par défaut parcourt le journal via [`Self::sync_keys`] et [`Self::get`] ;
    /// un adaptateur indexé devrait la surcharger.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn sync_keys_by_priority(
        &self,
        priority: Priority,
        after: Option<&SyncKey>,
        limit: usize,
    ) -> Result<Vec<SyncKey>, StoreError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let mut found = Vec::new();
        let mut cursor = after.copied();
        while found.len() < limit {
            let page = self.sync_keys(cursor.as_ref(), DEFAULT_SCAN_PAGE)?;
            let Some(last) = page.last().copied() else {
                break;
            };
            for key in page {
                if let Some(held) = self.get(&key.id)? {
                    let op = held.op();
                    if op.priority() == priority && op.id().cell() != RESERVED_CELL {
                        found.push(key);
                        if found.len() == limit {
                            break;
                        }
                    }
                }
            }
            cursor = Some(last);
        }
        Ok(found)
    }

    /// Empreinte additive de la plage semi-ouverte `range` pour les opérations applicatives de
    /// priorité `priority` (hors cellule réservée `_mx`).
    ///
    /// L'implémentation par défaut parcourt [`Self::sync_keys_by_priority`] ; un adaptateur indexé
    /// devrait la surcharger pour répondre sans balayage linéaire.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn sync_digest(&self, range: SyncRange, priority: Priority) -> Result<SyncDigest, StoreError> {
        if range.is_empty() {
            return Ok(SyncDigest::EMPTY);
        }
        let mut digest = SyncDigest::EMPTY;
        let mut cursor = None;
        loop {
            let page = self.sync_keys_by_priority(priority, cursor.as_ref(), DEFAULT_SCAN_PAGE)?;
            let Some(last) = page.last().copied() else {
                break;
            };
            for key in page {
                if let Some(upper) = range.upper {
                    if key >= upper {
                        return Ok(digest);
                    }
                }
                if range.lower.is_none_or(|lower| key >= lower) {
                    digest.add_id(&key.id);
                }
            }
            cursor = Some(last);
        }
        Ok(digest)
    }

    /// Plus grand [`Hlc`] parmi les opérations présentes dans le journal dont l'auteur est
    /// `author`, ou `None` si aucune opération de cet auteur n'y figure.
    ///
    /// Ignore toute opération d'un autre auteur. L'implémentation par défaut parcourt le journal
    /// via [`Self::sync_keys`] et [`Self::get`] ; un adaptateur indexé devrait la surcharger.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn max_local_hlc(&self, author: &PublicKey) -> Result<Option<Hlc>, StoreError> {
        let mut best: Option<Hlc> = None;
        scan_sync_keys(self, |key| {
            if let Some(held) = self.get(&key.id)? {
                if held.op().author() == *author {
                    let hlc = held.op().hlc();
                    best = Some(best.map_or(hlc, |prev| prev.max(hlc)));
                }
            }
            Ok(())
        })?;
        Ok(best)
    }
}

const DEFAULT_SCAN_PAGE: usize = 256;

fn scan_sync_keys<S: Store + ?Sized>(
    store: &S,
    mut visit: impl FnMut(&SyncKey) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let mut after = None;
    loop {
        let page = store.sync_keys(after.as_ref(), DEFAULT_SCAN_PAGE)?;
        let Some(last) = page.last().copied() else {
            return Ok(());
        };
        page.iter().try_for_each(&mut visit)?;
        after = Some(last);
    }
}

/// Ordonnanceur d'un lien : décide quoi émettre dans la prochaine trame.
///
/// Une instance par lien. Range les éléments [`Outgoing`] (opérations, accusés de garde,
/// demandes de parents, indices de nom, messages de réconciliation) en priorité stricte
/// `Flash` > `Immediate` > `Routine`, avec une réserve de débit pour `Routine`. Une `obs` en file
/// remplace la précédente de la même entité (coalescence).
pub trait Scheduler {
    /// Met un élément [`Outgoing`] en file : il sera rangé selon sa priorité.
    fn enqueue(&mut self, item: Outgoing);

    /// Élève la priorité d'une opération encore en file (héritage de priorité : une
    /// opération `Flash` promeut ses parents). Sans effet si l'opération n'est plus en file
    /// ou si sa priorité est déjà supérieure ou égale.
    fn promote(&mut self, id: &OpId, to: Priority);

    /// Construit la prochaine trame, d'au plus `budget_bytes` octets. `None` si rien n'est
    /// en file.
    ///
    /// Un élément dont la trame simple dépasse à lui seul `budget_bytes` ne peut pas être émis :
    /// il est écarté de la file sans bloquer les éléments suivants, et l'implémentation expose un
    /// compteur des éléments ainsi écartés. Un budget nul rend `None` sans rien écarter.
    fn next_frame(&mut self, budget_bytes: usize) -> Option<Frame>;

    /// Vrai si la trame suivante revient d'abord à ce qui est déjà en file : un `Flash` ou un
    /// `Immediate` attend, ou elle est due à une `Routine`. Toujours faux quand la file est vide.
    #[must_use]
    fn next_frame_claimed(&self) -> bool;
}

/// Garde des opérations `state` : on les conserve et on les réémet de proche en proche
/// jusqu'à acquittement, puis jusqu'à la sécurisation par les accusés de garde de `k`
/// gardiens distincts de l'auteur ; la sécurisation est distincte de l'acquittement de
/// proche en proche.
pub trait CustodyPolicy {
    /// Décide de prendre une opération sous garde, reçue de `from` (le nœud local pour une
    /// écriture locale). Si oui, arme sa réémission à partir de `now`.
    fn take_custody(&mut self, op: &OpMeta, from: &NodeId, now: Millis) -> bool;

    /// Acquittement de proche en proche par le voisin `by` : arrête la réémission de `op` vers
    /// ce voisin (distinct d'un accusé de garde).
    fn on_ack(&mut self, op: &OpId, by: &NodeId);

    /// Vrai si `op` est sécurisée : au moins `k` gardiens distincts de l'auteur ont confirmé
    /// sa garde par un accusé qui compte ; une opération inconnue n'est pas sécurisée.
    #[must_use]
    fn is_secured(&self, op: &OpId) -> bool;

    /// Enregistre l'accusé de garde de `guardian` pour `op`, daté de `hlc` (HLC signé par le
    /// gardien). Le moteur a déjà vérifié la signature et l'autorisation du gardien :
    /// le port tient le compte par gardien, ne compte qu'une fois un même gardien, ignore
    /// l'auteur de l'opération et écarte un accusé postérieur à l'horizon de révocation de
    /// ce gardien (voir [`Self::on_guardian_revoked`]). Idempotent. Distinct de
    /// [`Self::on_ack`].
    fn on_custody_ack(&mut self, op: &OpId, guardian: &NodeId, hlc: Hlc);

    /// Révocation de `guardian` : ses accusés postérieurs à `horizon` ne comptent plus, ceux
    /// qui arriveront ensuite non plus. Sur plusieurs révocations d'un même gardien, le plus
    /// petit horizon l'emporte. Rend les opérations qui, de ce fait, passent de sécurisées à
    /// non sécurisées, chacune une seule fois, triées par [`OpId`] ; les opérations déjà non
    /// sécurisées n'y figurent pas.
    fn on_guardian_revoked(&mut self, guardian: &NodeId, horizon: Hlc) -> Vec<OpId>;

    /// Opérations dont la réémission est échue à `now` ; met à jour les échéances internes de
    /// réémission.
    fn due_for_retransmit(&mut self, now: Millis) -> Vec<OpId>;

    /// Gardiens déclarés de `op` qui ne l'ont pas encore accusée, triés par [`NodeId`] ; vide
    /// si `op` est sécurisée ou inconnue.
    #[must_use]
    fn pending_guardians(&self, op: &OpId) -> Vec<NodeId>;

    /// La plus proche échéance de réémission connue, ou `None` s'il n'y en a pas.
    #[must_use]
    fn next_retransmit_deadline(&self) -> Option<Millis> {
        None
    }

    /// Réarme l'attente de réémission des opérations dont le voisin `neighbor` est un gardien
    /// déclaré non encore accusé : l'attente repart du minimum à `now`, sans repousser une
    /// échéance déjà fixée.
    fn on_link_up(&mut self, neighbor: &NodeId, now: Millis);

    /// Vrai s'il reste moins de `k` gardiens valides pour atteindre le facteur de garde ;
    /// faux par défaut.
    #[must_use]
    fn is_k_unreachable(&self) -> bool {
        false
    }

    /// Vrai si la réémission de `op` est arrêtée : la politique ne la date plus, et un envoi déjà
    /// différé attend qu'elle reprenne. Faux pour une opération inconnue ou sécurisée ; faux par
    /// défaut.
    #[must_use]
    fn is_retransmit_stopped(&self, _op: &OpId) -> bool {
        false
    }

    /// Signale si `guardian` est expiré (au-delà de son `expires_at`) ou redevenu valide
    /// (renouvellement d'enrôlement) : un gardien expiré est exclu de [`Self::pending_guardians`]
    /// et ne compte plus pour l'atteignabilité de `k`, sans invalider ses accusés antérieurs.
    /// Sans effet par défaut.
    fn set_guardian_expired(&mut self, _guardian: &NodeId, _expired: bool) {}
}

/// Réconciliation d'ensembles avec un pair après une partition.
///
/// Chaque message produit tient dans `budget_bytes` : la réconciliation doit progresser sur
/// des trames de quelques centaines d'octets.
pub trait Reconciler {
    /// Ouvre une réconciliation avec `peer` et rend le premier message.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn initiate(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        budget_bytes: usize,
    ) -> Result<SyncMessage, StoreError>;

    /// Traite un message de `peer` et rend la suite : réponse éventuelle, opérations à
    /// envoyer, opérations à demander.
    ///
    /// # Errors
    ///
    /// [`ReconcileError::Malformed`] si le message du pair est illisible ;
    /// [`ReconcileError::Store`] si le stockage échoue.
    fn handle(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        msg: &SyncMessage,
        budget_bytes: usize,
    ) -> Result<ReconcileStep, ReconcileError>;

    /// Abandonne les sessions ouvertes avec le pair : leurs messages ultérieurs sont ignorés.
    ///
    /// Sans effet par défaut, pour une implémentation sans état de session.
    fn close_sessions(&mut self, _peer: &NodeId) {}
}

/// Octets de trames mx qu'un lien a fini d'écouler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReleasedBytes(pub usize);

/// Lien vers les voisins. Implémenté par les adaptateurs, piloté par la façade.
///
/// Ne bloque pas : un transport asynchrone (Zenoh) bufferise de son côté.
pub trait Transport {
    /// Voisin, et octets de trames mx émis pour lui depuis l'appel précédent, surcoûts déduits ;
    /// `None` quand rien ne reste à annoncer. `now` est un temps monotone. Par défaut le lien
    /// n'annonce rien.
    ///
    /// L'appelant interroge à chaque tour, à période courte et bornée, avant d'émettre ; il peut
    /// avoir d'abord ouvert ou relancé ses liens. Le port ne dit pas quand des octets seront
    /// écoulés. Il rappelle jusqu'à `None`, quitte à borner le nombre d'appels d'un tour. Un lien
    /// qui annonce doit finir par compter toute trame remise à [`send`](Self::send), refusée ou
    /// perdue comprise, sinon le crédit du moteur ne revient pas. Un transport qui en enveloppe un
    /// autre transmet l'annonce.
    fn poll_released(&mut self, _now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        None
    }

    /// Émet une trame. Ne garantit pas la livraison : la fiabilité relève de la garde.
    ///
    /// # Errors
    ///
    /// [`TransportError::Unreachable`] si le destinataire est injoignable ;
    /// [`TransportError::FrameTooLarge`] si la trame dépasse la taille acceptée par le lien
    /// sans fragmentation ; [`TransportError::Closed`] si le transport est fermé.
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError>;

    /// Rend une trame reçue, s'il y en a une, avec l'émetteur annoncé par le lien.
    ///
    /// Cet émetteur n'est pas authentifié : seule la signature des opérations fait foi.
    fn poll_recv(&mut self) -> Option<(NodeId, Frame)>;
}

/// Ce que l'hôte relaie à son moteur quand la session de lien avec un voisin change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkChange {
    /// À relayer en `LinkUp`.
    Opened,
    /// Une session de lien remplace l'établie : à relayer comme une fermeture puis une ouverture.
    Replaced,
    /// À relayer en `LinkDown`.
    Closed,
    /// La session de lien a été renouvelée : ne relayer ni fermeture ni ouverture, mais signaler
    /// au moteur le retour du lien (`LinkRestored`), qui relance l'échange sans rien jeter.
    Renewed,
}

/// Transport dont les trames passent sous une session de lien, ouverte avec un voisin et que
/// l'hôte mène.
///
/// L'hôte lit ([`Transport::poll_recv`]) en retirant les événements au fur et à mesure, puis
/// appelle [`poll`](Self::poll) ; au tout premier tour, `poll` vient d'abord. `poll_recv` rend
/// `None` tant qu'un événement attend, et peut rendre `None` alors qu'il reste à lire
/// ([`more_to_read`](Self::more_to_read)).
///
/// Un lien épuisé, dont `send` rend [`TransportError::Closed`], n'est plus ouvert
/// ([`is_up`](Self::is_up)) et ne rend pas [`LinkChange::Closed`] pour le dire : l'hôte le
/// ferme ([`close`](Self::close)) puis le rouvre ([`reopen`](Self::reopen)).
pub trait SessionTransport: Transport {
    /// Ce que [`poll`](Self::poll) peut refuser.
    type Error: core::error::Error;

    /// Vrai si le lien vers `peer` est ouvert, d'après les événements déjà retirés par
    /// [`poll_event`](Self::poll_event) : un hôte qui le lit puis relaie les événements
    /// n'annonce pas deux ouvertures de suite.
    fn is_up(&self, peer: &NodeId) -> bool;

    /// Mène les sessions de lien. `now` est un temps monotone.
    ///
    /// # Errors
    /// Propres à l'implémentation. `Ok` ne dit pas qu'une session de lien est ouverte.
    fn poll(&mut self, now: Millis) -> Result<(), Self::Error>;

    /// Le plus ancien événement pas encore retiré, et le voisin qu'il concerne.
    fn poll_event(&mut self) -> Option<(NodeId, LinkChange)>;

    /// Vrai quand la lecture s'est arrêtée à une borne et que des trames attendent peut-être.
    fn more_to_read(&self) -> bool;

    /// Ferme le lien vers `peer` jusqu'à [`reopen`](Self::reopen). Fermé, le lien oublie ses clés
    /// de session et les événements non retirés, ne remet plus rien au lien de dessous et jette ce
    /// qu'il lit, demandes d'ouverture comprises : l'hôte continue de l'appeler
    /// ([`Transport::poll_recv`]). Aucun changement n'est rendu : l'hôte remet lui-même `LinkDown`
    /// à son moteur. Le voisin n'est pas prévenu. Ce qui était déjà remis au lien de dessous peut
    /// encore partir.
    ///
    /// [`Transport::send`] vers ce voisin rend alors [`TransportError::Unreachable`] ;
    /// [`TransportError::Closed`] reste le propre d'un lien épuisé, que l'hôte ferme puis rouvre.
    /// La fermeture ne survit pas à un redémarrage : un lien construit de nouveau n'est pas fermé.
    ///
    /// Sans effet, et sans le dire, pour un voisin inconnu ; sans effet pour un lien déjà fermé.
    fn close(&mut self, peer: &NodeId);

    /// Rouvre un lien fermé par [`close`](Self::close) : la poignée de main repart au
    /// [`poll`](Self::poll) suivant. Ce que le lien de dessous a reçu pendant la fermeture et que
    /// [`Transport::poll_recv`] n'a pas encore jeté est alors lu comme une trame en retard.
    ///
    /// Sans effet pour un voisin inconnu ou un lien que `close` n'a pas fermé.
    fn reopen(&mut self, peer: &NodeId);
}

/// Côté système hôte : ce que l'intégrateur implémente (docs/INTEGRATION.md).
///
/// La façade relève les écritures de l'hôte et lui publie l'état fusionné. Aucune méthode
/// ne doit bloquer ni paniquer : une erreur de l'hôte se traite côté hôte.
pub trait Adapter {
    /// Rend la prochaine écriture de l'hôte en attente, s'il y en a une.
    fn poll_write(&mut self) -> Option<LocalWrite>;

    /// Publie vers l'hôte l'état fusionné d'une entité, qu'il vienne d'une écriture locale ou
    /// d'un autre nœud. Peut être appelé plusieurs fois pour la même valeur : l'hôte doit le
    /// tolérer en remplaçant sa valeur courante, pas en le traitant comme un événement.
    fn publish(&mut self, update: EntityUpdate);
}

/// Classe `order` : interface **volontairement vide**.
///
/// Aucune implémentation n'existe ni ne doit exister dans ce dépôt (périmètre d'usage :
/// `docs/ARCHITECTURE.md` §1). Toute opération `order` reçue est rejetée à l'ingestion, sans
/// stockage ni relais.
pub trait OrderHandler {}
