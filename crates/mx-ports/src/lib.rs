//! Ports de l'architecture hexagonale : le contrat stable entre le cœur et les adaptateurs
//! (D-003).
//!
//! | Port | Implémenté par | Appelé par |
//! |---|---|---|
//! | [`Signer`] | `mx-crypto` | le moteur |
//! | [`Store`] | `mx-store-mem`, `mx-store-redb` | le moteur, le journal, la réconciliation |
//! | [`Scheduler`] | `mx-sched` | le moteur |
//! | [`CustodyPolicy`] | `mx-custody` | le moteur |
//! | [`Reconciler`] | `mx-sync` | le moteur |
//! | [`Transport`] | `mx-transport-sim`, `mx-transport-zenoh`, `mx-fec` (décorateur) | la façade |
//! | [`Adapter`] | l'intégrateur (par exemple `mx-adapter-hydris`) | la façade |
//! | [`OrderHandler`] | personne, volontairement (D-011) | personne |
//!
//! L'encodage n'est pas un port : ce sont des fonctions de `mx-core` (D-017, D-031).
//!
//! Règles communes :
//!
//! - **Synchrones, sans entrées-sorties cachées dans le cœur** (D-002). Le temps arrive en
//!   paramètre ([`Millis`]), jamais lu d'une horloge. Seuls [`Store`], [`Transport`] et
//!   [`Adapter`] touchent au monde extérieur, et ils ne doivent pas bloquer longtemps.
//! - **Budgets en octets** : tout ce qui produit des octets pour le fil reçoit le budget
//!   d'une trame et ne le dépasse jamais.
//! - Statut : contrat **figé** (D-031, D-045) : tout changement passe par une décision
//!   D-NNN. Les erreurs implémentent `Display` et `std::error::Error`.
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

use mx_core::{
    EntityName, Hlc, Millis, NodeId, OpId, OpMeta, Priority, PublicKey, Signature, VerifiedOp,
};

// ---------------------------------------------------------------------------------------
// Types échangés à travers les ports
// ---------------------------------------------------------------------------------------

/// Trame : bloc d'octets remis au transport, dont la taille ne dépasse jamais le budget de
/// trame ; le transport y ajoute son en-tête (D-046).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Contenu de la trame.
    pub bytes: Vec<u8>,
}

/// Destinataire d'une trame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// Un voisin précis.
    Peer(NodeId),
    /// Tous les voisins joignables sur le lien.
    Broadcast,
}

/// Opération prête à émettre, remise à l'ordonnanceur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    /// Métadonnées utilisées pour l'ordonnancement et la coalescence.
    pub meta: OpMeta,
    /// Enveloppe encodée ([`mx_core::Envelope`]) : l'opération et son attestation (D-045).
    pub bytes: Vec<u8>,
}

/// Clé d'ordre d'une opération dans la réconciliation : par HLC, puis par identifiant.
///
/// L'ordre dérivé suit les champs : `hlc`, puis `id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SyncKey {
    /// Horodatage logique hybride de l'opération.
    pub hlc: Hlc,
    /// Identifiant de l'opération.
    pub id: OpId,
}

/// Message de réconciliation, opaque pour le moteur. Sa taille respecte le budget reçu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncMessage {
    /// Contenu du message.
    pub bytes: Vec<u8>,
}

/// Résultat d'un pas de réconciliation.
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

/// Issue d'une insertion dans le `Store`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inserted {
    /// L'opération était inconnue et a été enregistrée.
    New,
    /// L'opération était déjà présente : aucun effet (idempotence, D-005).
    AlreadyPresent,
}

/// Écriture demandée par le système hôte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalWrite {
    /// Entité visée ; sa classe est lue dans le nom.
    pub entity: EntityName,
    /// Priorité de transmission demandée.
    pub priority: Priority,
    /// Contenu propre à la classe : valeur pour `obs`, opaque pour mx ; delta sous forme
    /// canonique pour `state` (D-004, D-021).
    pub payload: Vec<u8>,
}

/// État fusionné d'une entité, à publier vers le système hôte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityUpdate {
    /// Entité concernée.
    pub entity: EntityName,
    /// HLC le plus récent pris en compte dans la valeur.
    pub hlc: Hlc,
    /// Valeur fusionnée, encodée selon la classe.
    pub value: Vec<u8>,
}

// ---------------------------------------------------------------------------------------
// Erreurs
// ---------------------------------------------------------------------------------------

/// Échec du stockage.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    /// Données relues incohérentes.
    #[error("données relues incohérentes")]
    Corrupted,
    /// Erreur du moteur de stockage sous-jacent.
    #[error("erreur du moteur de stockage : {0}")]
    Backend(String),
}

/// Échec d'émission.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TransportError {
    /// Destinataire injoignable pour l'instant.
    #[error("destinataire injoignable")]
    Unreachable,
    /// Trame que le transport ne peut pas émettre sans fragmentation.
    #[error("trame de {len} octets, le lien en accepte {max}")]
    FrameTooLarge {
        /// Taille de la trame refusée.
        len: usize,
        /// Taille maximale acceptée par le lien.
        max: usize,
    },
    /// Transport fermé.
    #[error("transport fermé")]
    Closed,
}

/// Échec d'un pas de réconciliation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReconcileError {
    /// Message du pair illisible.
    #[error("message de réconciliation illisible")]
    Malformed,
    /// Le stockage a échoué pendant la réconciliation.
    #[error("le stockage a échoué pendant la réconciliation")]
    Store(#[source] StoreError),
}

// ---------------------------------------------------------------------------------------
// Ports
// ---------------------------------------------------------------------------------------

/// Signataire du nœud local. Détient la clé privée ; ne l'expose jamais.
///
/// La vérification n'est pas un port : c'est une fonction pure de `mx-crypto`.
pub trait Signer {
    /// Clé publique du signataire : l'auteur de ses opérations (D-036).
    fn public_key(&self) -> PublicKey;

    /// Signe un message. Seuls deux messages sont signés, séparés par domaine (D-039) :
    ///
    /// - signature unitaire : `"mx/v1/sig-op" ‖ OpId` ;
    /// - racine d'un lot : `"mx/v1/sig-batch-root" ‖ N (u32 gros-boutiste) ‖ racine`.
    fn sign(&self, msg: &[u8]) -> Signature;
}

/// Journal persistant ou en mémoire des opérations vérifiées.
///
/// Le `Store` range et retrouve ; il ne décide pas. La causalité (parents manquants,
/// têtes) est maintenue par `mx-dag`, qui s'appuie sur ces méthodes.
pub trait Store {
    /// Enregistre une opération vérifiée. Idempotent : une opération déjà présente rend
    /// [`Inserted::AlreadyPresent`] sans rien modifier.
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

    /// Dernière observation retenue pour l'entité, selon l'ordre `(hlc, author)` (D-007).
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue.
    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError>;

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
}

/// Ordonnanceur d'un lien : décide quoi émettre dans la prochaine trame (D-013).
///
/// Une instance par lien. Priorité stricte `Flash` > `Immediate` > `Routine`, avec une
/// réserve de débit pour `Routine`. Une `obs` en file remplace la précédente de la même
/// entité (coalescence).
pub trait Scheduler {
    /// Met une opération en file selon sa priorité.
    fn enqueue(&mut self, item: Outgoing);

    /// Élève la priorité d'une opération encore en file (héritage de priorité : une
    /// opération `Flash` promeut ses parents). Sans effet si l'opération n'est plus en file
    /// ou si sa priorité est déjà supérieure ou égale.
    fn promote(&mut self, id: &OpId, to: Priority);

    /// Construit la prochaine trame, d'au plus `budget_bytes` octets. `None` si rien n'est
    /// en file.
    fn next_frame(&mut self, budget_bytes: usize) -> Option<Frame>;
}

/// Garde des opérations `state` : on les conserve et on les réémet jusqu'à acquittement.
pub trait CustodyPolicy {
    /// Décide de prendre une opération sous garde, reçue de `from` (le nœud local pour une
    /// écriture locale). Si oui, arme sa réémission à partir de `now`.
    fn take_custody(&mut self, op: &OpMeta, from: &NodeId, now: Millis) -> bool;

    /// Enregistre l'acquittement de `op` par `by`.
    fn on_ack(&mut self, op: &OpId, by: &NodeId);

    /// Opérations dont la réémission est échue à `now`.
    fn due_for_retransmit(&mut self, now: Millis) -> Vec<OpId>;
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
}

/// Lien vers les voisins. Implémenté par les adaptateurs, piloté par la façade.
///
/// Ne bloque pas : un transport asynchrone (Zenoh) bufferise de son côté.
pub trait Transport {
    /// Émet une trame. Ne garantit pas la livraison : la fiabilité relève de la garde.
    ///
    /// # Errors
    ///
    /// [`TransportError`] si la trame ne peut pas être émise.
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError>;

    /// Rend une trame reçue, s'il y en a une, avec l'émetteur annoncé par le lien.
    ///
    /// Cet émetteur n'est pas authentifié : seule la signature des opérations fait foi.
    fn poll_recv(&mut self) -> Option<(NodeId, Frame)>;
}

/// Côté système hôte : ce que l'intégrateur implémente (docs/INTEGRATION.md).
///
/// La façade relève les écritures de l'hôte et lui publie l'état fusionné. Aucune méthode
/// ne doit bloquer.
pub trait Adapter {
    /// Rend la prochaine écriture de l'hôte en attente, s'il y en a une.
    fn poll_write(&mut self) -> Option<LocalWrite>;

    /// Publie vers l'hôte l'état fusionné d'une entité. Peut être appelé plusieurs fois pour
    /// la même valeur : l'hôte doit le tolérer.
    fn publish(&mut self, update: EntityUpdate);
}

/// Classe `order` : interface **volontairement vide** (D-011).
///
/// Aucune implémentation n'existe ni ne doit exister dans ce dépôt : aucune logique de
/// contrôle d'armes ou de décision d'engagement. Toute opération `order` reçue est rejetée
/// à l'ingestion, sans stockage ni relais.
pub trait OrderHandler {}
