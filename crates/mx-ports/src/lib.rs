//! Ports de l'architecture hexagonale : le contrat stable entre le cœur et les adaptateurs
//! (D-003).
//!
//! | Port | Implémenté par | Appelé par |
//! |---|---|---|
//! | [`Codec`] | `mx-codec-cbor` | le moteur |
//! | [`Signer`] | `mx-crypto` | le moteur |
//! | [`Store`] | `mx-store-mem`, `mx-store-redb` | le moteur, le journal, la réconciliation |
//! | [`Scheduler`] | `mx-sched` | le moteur |
//! | [`CustodyPolicy`] | `mx-custody` | le moteur |
//! | [`Reconciler`] | `mx-sync` | le moteur |
//! | [`Transport`] | `mx-transport-sim`, `mx-transport-zenoh`, `mx-fec` (décorateur) | la façade |
//! | [`Adapter`] | l'intégrateur (par exemple `mx-adapter-hydris`) | la façade |
//! | [`OrderHandler`] | personne, volontairement (D-011) | personne |
//!
//! Règles communes :
//!
//! - **Synchrones, sans entrées-sorties cachées dans le cœur** (D-002). Le temps arrive en
//!   paramètre ([`Millis`]), jamais lu d'une horloge. Seuls [`Store`], [`Transport`] et
//!   [`Adapter`] touchent au monde extérieur, et ils ne doivent pas bloquer longtemps.
//! - **Budgets en octets** : tout ce qui produit des octets pour le fil reçoit le budget
//!   d'une trame et ne le dépasse jamais.
//! - Statut : contrat **provisoire**, figé à la tranche 1. Les erreurs recevront leur
//!   `Display` et `std::error::Error` à ce moment-là.
#![forbid(unsafe_code)]

use mx_model::{
    EntityName, Hlc, Millis, NodeId, OpId, OpMeta, Operation, Priority, Signature, VerifiedOp,
};

// ---------------------------------------------------------------------------------------
// Types échangés à travers les ports
// ---------------------------------------------------------------------------------------

/// Trame : unité d'émission sur un lien, dont la taille ne dépasse jamais le budget reçu.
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
    /// Opération signée, encodée.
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
    /// Contenu propre à la classe (valeur pour `obs`, delta pour `state`).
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

/// Échec de décodage.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CodecError {
    /// Les octets ne forment pas une opération.
    Malformed,
    /// Opération valide mais pas sous sa forme canonique : rejetée (D-004).
    NonCanonical,
    /// Version de format inconnue.
    UnsupportedVersion(u8),
}

/// Échec du stockage.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StoreError {
    /// Données relues incohérentes.
    Corrupted,
    /// Erreur du moteur de stockage sous-jacent.
    Backend(String),
}

/// Échec d'émission.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TransportError {
    /// Destinataire injoignable pour l'instant.
    Unreachable,
    /// Trame plus grande que ce que le lien accepte.
    FrameTooLarge {
        /// Taille de la trame refusée.
        len: usize,
        /// Taille maximale acceptée par le lien.
        max: usize,
    },
    /// Transport fermé.
    Closed,
}

/// Échec d'un pas de réconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReconcileError {
    /// Message du pair illisible.
    Malformed,
    /// Le stockage a échoué pendant la réconciliation.
    Store(StoreError),
}

// ---------------------------------------------------------------------------------------
// Ports
// ---------------------------------------------------------------------------------------

/// Encodage canonique des opérations (D-004).
///
/// Le codec définit le format sur le fil et donc `OpId` (D-005) : deux implémentations
/// différentes ne peuvent pas cohabiter sur un même réseau. Le trait sert à isoler la
/// dépendance `minicbor` du cœur, pas à permettre plusieurs formats.
pub trait Codec {
    /// Encode l'opération sous sa forme canonique unique.
    fn encode(&self, op: &Operation) -> Vec<u8>;

    /// Décode une opération. Toute entrée qui ne se ré-encode pas à l'identique est rejetée
    /// avec [`CodecError::NonCanonical`].
    fn decode(&self, bytes: &[u8]) -> Result<Operation, CodecError>;
}

/// Signataire du nœud local. Détient la clé privée ; ne l'expose jamais.
///
/// La vérification n'est pas un port : c'est une fonction pure de `mx-crypto`.
pub trait Signer {
    /// Identité du nœud : sa clé publique.
    fn node_id(&self) -> NodeId;

    /// Signe un message. Le moteur ne signe que `contexte_sig ‖ OpId` (séparation de
    /// domaine, docs/ARCHITECTURE.md §3.2).
    fn sign(&self, msg: &[u8]) -> Signature;
}

/// Journal persistant ou en mémoire des opérations vérifiées.
///
/// Le `Store` range et retrouve ; il ne décide pas. La causalité (parents manquants,
/// têtes) est maintenue par `mx-dag`, qui s'appuie sur ces méthodes.
pub trait Store {
    /// Enregistre une opération vérifiée. Idempotent : une opération déjà présente rend
    /// [`Inserted::AlreadyPresent`] sans rien modifier.
    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError>;

    /// Retrouve une opération par son identifiant.
    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError>;

    /// Têtes actuelles du DAG de l'entité : les opérations `state` qu'aucune autre ne cite
    /// comme parent.
    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError>;

    /// Dernière observation retenue pour l'entité, selon l'ordre `(hlc, author)` (D-007).
    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError>;

    /// Parents cités par des opérations stockées mais absents du `Store`.
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError>;

    /// Clés de réconciliation strictement supérieures à `after` (toutes si `None`), dans
    /// l'ordre croissant, au plus `limit`.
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
    fn initiate(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        budget_bytes: usize,
    ) -> Result<SyncMessage, StoreError>;

    /// Traite un message de `peer` et rend la suite : réponse éventuelle, opérations à
    /// envoyer, opérations à demander.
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
