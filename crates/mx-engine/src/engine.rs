use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::num::{NonZeroU32, NonZeroUsize};

use mx_core::{
    CustodyAck, DataClass, EntityName, Envelope, EquivocationProof, Hlc, HlcError, Millis, NameRef,
    NodeId, OpId, OpMeta, Operation, OperationError, ParentPrefix, Priority, PublicKey,
    ShortNameId, UnixMillis, VerifiedOp, WireEnvelope,
};
use mx_crdt::{validate_payload, MutationError, StateError};
use mx_crypto::{
    author_fingerprint, envelope_digest, open_wire_limited, seal_verified, sign_custody_ack,
    verify_custody_ack, BatchResolveError, CustodyVerifyError, EnvelopeDigest, MissingRefs,
    OpenError, ResolveError, SealError, WireOpenError, WireOpened,
};
use mx_custody::StaticPolicy;
use mx_dag::{fold_heads, DagError};
use mx_metrics::{wide, Levels, LinkKey, Metrics, RejectReason, Snapshot};
use mx_ports::{
    AccessPolicy, CustodyPolicy, EntityUpdate, Frame, Inserted, LocalWrite, Outgoing,
    ReconcileError, Reconciler, Scheduler, Signer, Store, StoreError,
};
use mx_registry::{Registry, RegistryError, RegistryUpdate, RESERVED_CELL};
use mx_sched::{LinkScheduler, RoutineReserve, MAX_COMPOSITE_ITEMS, TYPE_COMPOSITE, TYPE_SYNC};
use mx_sync::RangeReconciler;

use crate::admission::AdmissionConfig;
use crate::bootstrap::{HeldItem, LinkBootstrap, RegistrySync, RetryStep};
use crate::bucket::{Member, ShareBucket};
use crate::clock_guard::{shifted, ClockFault, ClockGuard, ClockGuardConfig, HostTime};
use crate::custody::{CustodyState, DeferredSend};
use crate::emission::{encode_link_body, encode_reply_body, ShortNameUse};
use crate::frame::{
    decode_frame, encode_frame_body, encode_name_hint_body, encode_parents_request_body,
    encode_registry_fingerprint_frame, split_composite_item, sync_message, FrameBody, FrameError,
    NameHint, ParentsRequest, MAX_REQUEST_REFS,
};
use crate::link_table::LinkTable;
use crate::merge::{is_merged, journal_publications, withdraw_authored, Merged};
use crate::metrics::{split_frame, verify_calls};
use crate::names::NameTable;
use crate::parents::{
    frame_priority, AnswerQueue, ParentRequest, ParentRequestEmission, PushOutcome,
};
use crate::pending::{Pending, Progress};
use crate::resolver::EngineResolver;
pub(crate) use aside::{body_cites, Aside};
use cut_parents::{Blocks, Retained, MAX_CUT_PARENTS};
use registry_link::RegistryLink;
use sync::{ResendDelays, SyncSchedule};

mod aside;
mod cut_parents;
pub(crate) use cut_parents::CutCount;
mod recognise;
mod registry_link;
mod relay;
mod repeat;
mod sync;

/// Identifiant d'un lien du nœud. Le moteur ne l'interprète pas : l'appelant associe chaque
/// identifiant à une instance de `Transport`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LinkId(pub u32);

/// Budget de trame, en octets, en-tête de transport non compris.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameBudget(pub usize);

/// Octets libérés sur un lien lorsqu'une trame achève sa sérialisation ou sa transmission,
/// portés par [`Event::LinkReady`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReleasedBytes(pub usize);

/// Budget de trame par défaut : 200 o.
pub const DEFAULT_FRAME_BUDGET: FrameBudget = FrameBudget(200);

/// Budget d'octets des réémissions de garde, partagé par une fenêtre de `Tick` : somme des
/// octets encodés des opérations réémises, chaque envoi vers un lien de destination compté
/// séparément.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RetransmitBudget(pub usize);

/// Nombre de noms que le dictionnaire du moteur retient par défaut.
pub const DEFAULT_NAME_DICTIONARY_CAPACITY: NonZeroUsize = match NonZeroUsize::new(1_024) {
    Some(capacity) => capacity,
    None => NonZeroUsize::MIN,
};

/// Nombre d'opérations vérifiées que le moteur garde en attente de parents par défaut.
pub const DEFAULT_PARENTS_WAIT_CAPACITY: NonZeroUsize = match NonZeroUsize::new(64) {
    Some(capacity) => capacity,
    None => NonZeroUsize::MIN,
};

/// Nombre de trames non vérifiées que le moteur garde en attente de références par défaut.
pub const DEFAULT_UNVERIFIED_WAIT_CAPACITY: NonZeroUsize = match NonZeroUsize::new(16) {
    Some(capacity) => capacity,
    None => NonZeroUsize::MIN,
};

/// Nombre de réponses en attente par lien avant que l'excédent soit écarté et compté.
pub const DEFAULT_PARENTS_ANSWER_CAPACITY: NonZeroUsize = match NonZeroUsize::new(64) {
    Some(capacity) => capacity,
    None => NonZeroUsize::MIN,
};

/// Rafale des travaux de réconciliation d'un lien, messages reçus et demandes de parents, remplie
/// en [`EngineConfig::sync_refill`] au plus. Sans jeton, un travail attend dans une file de ce même
/// nombre de places ; les demandes de parents en attente y sont regroupées, et ce qui ne tient pas
/// est écarté.
pub const DEFAULT_SYNC_MESSAGES_PER_TICK: NonZeroUsize = match NonZeroUsize::new(16) {
    Some(capacity) => capacity,
    None => NonZeroUsize::MIN,
};

/// Rafale du seau d'octets de réconciliation d'un lien, en trames de son budget.
pub const DEFAULT_SYNC_FRAMES_PER_TICK: NonZeroUsize = match NonZeroUsize::new(64) {
    Some(capacity) => capacity,
    None => NonZeroUsize::MIN,
};

/// Rafale des identifiants que la réconciliation peut demander à un pair sur un lien.
pub const DEFAULT_SYNC_REQUESTS_PER_TICK: NonZeroUsize = match NonZeroUsize::new(64) {
    Some(capacity) => capacity,
    None => NonZeroUsize::MIN,
};

/// Valeur de [`EngineConfig::sync_refill`] par défaut. Choisie sur simulation, non mesurée sur un
/// transport réel. À cette valeur, l'arrondi du débit ne joue pas.
pub const DEFAULT_SYNC_REFILL: Millis = Millis(100);

/// Délai par défaut entre deux réconciliations ouvertes sur un même lien (30 secondes).
pub const DEFAULT_SYNC_PERIOD: Millis = Millis(30_000);

/// Délai par défaut avant l'envoi d'une écriture locale `Routine`, pour laisser le temps de
/// regrouper plusieurs opérations ou coalescer les `obs` (100 ms).
pub const DEFAULT_ROUTINE_FLUSH_DELAY: Millis = Millis(100);
/// Attente maximale d'un accusé de garde par défaut ([`EngineConfig::custody_ack_delay`]) :
/// nulle, les accusés ne se regroupent qu'entre deux `Tick`.
pub const DEFAULT_CUSTODY_ACK_DELAY: Millis = Millis(0);

/// Crédit d'octets en vol par défaut sur un lien, exprimé en nombre de trames du budget du
/// lien : 4 trames (`4 × budget` octets).
pub const DEFAULT_LINK_CREDIT_FRAMES: NonZeroUsize = match NonZeroUsize::new(4) {
    Some(frames) => frames,
    None => NonZeroUsize::MIN,
};

/// Plafond de la période d'un lien dont les réconciliations restent vaines (une heure).
pub const DEFAULT_SYNC_PERIOD_MAX: Millis = Millis(3_600_000);
/// Valeur de [`EngineConfig::sync_resend_min`] par défaut, choisie par mesure
/// (`docs/RESULTATS.md`).
pub const DEFAULT_SYNC_RESEND_MIN: Millis = Millis(500);
/// Valeur de [`EngineConfig::sync_resend_max_backoff`] par défaut, choisie par mesure
/// (`docs/RESULTATS.md`).
pub const DEFAULT_SYNC_RESEND_MAX_BACKOFF: NonZeroU32 = match NonZeroU32::new(4) {
    Some(factor) => factor,
    None => NonZeroU32::MIN,
};
/// [`EngineConfig::sync_resend_min`] de [`EngineConfig::class_0`].
const CLASS_0_SYNC_RESEND_MIN: Millis = Millis(2_000);

/// Nombre de relances d'une demande de parents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryLimit(pub u32);

/// Nombre d'échecs sur un même voisin avant de basculer une demande de parents vers un autre
/// lien direct ouvert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FailoverAfter(pub u32);

/// Seuil de bascule par défaut : 3 échecs.
pub const DEFAULT_PARENTS_FAILOVER_AFTER: FailoverAfter = FailoverAfter(3);

/// Décalage de la graine de l'aléa des relances, fourni par l'appelant. Le moteur le combine à
/// la clé publique du nœud : la valeur 0 suffit à ce que deux nœuds ne relancent pas ensemble.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RetrySeed(pub u64);

/// Nombre de relances par défaut avant l'abandon d'une opération en attente.
pub const DEFAULT_PARENTS_RETRY_LIMIT: RetryLimit = RetryLimit(8);

/// Délai par défaut avant la première relance d'une demande de parents.
pub const DEFAULT_PARENTS_RETRY_DELAY: Millis = Millis(1_000);

/// Durée par défaut sans opération reçue ni écrite au bout de laquelle une entité est marquée
/// inactive dans le dictionnaire de noms (5 minutes).
pub const DEFAULT_ENTITY_INACTIVITY: Millis = Millis(300_000);

/// Défauts d'horloge retenus quand les événements qui les ont constatés échouent : 4.
pub const MAX_PENDING_CLOCK_FAULTS: usize = 4;

/// Avance maximale, en millisecondes, de l'HLC d'une `obs` reçue sur le temps de l'événement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClockDriftMs(pub u64);

/// Plafond de dérive par défaut des `obs` : 10 minutes.
pub const DEFAULT_MAX_CLOCK_DRIFT: ClockDriftMs = ClockDriftMs(600_000);

/// Avance maximale, en millisecondes, que l'horloge locale prend sur le temps de l'événement en
/// recevant un HLC plus avancé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClockPullMs(pub u64);

/// Plafond de tirage par défaut : 5 secondes.
pub const DEFAULT_MAX_CLOCK_PULL: ClockPullMs = ClockPullMs(5_000);

/// Nombre maximal de têtes concurrentes non fusionnées qu'un même auteur peut maintenir sur une
/// entité `state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MaxHeadsPerAuthor(NonZeroUsize);

/// Refus d'un plafond de têtes nul.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MaxHeadsError {
    #[error("le plafond de têtes par auteur doit être au moins 1")]
    Zero,
}

/// Plafond de têtes par auteur hors classe 0 : 16.
pub const DEFAULT_MAX_HEADS_PER_AUTHOR: MaxHeadsPerAuthor = match NonZeroUsize::new(16) {
    Some(max) => MaxHeadsPerAuthor(max),
    None => MaxHeadsPerAuthor(NonZeroUsize::MIN),
};

const CLASS_0_MAX_HEADS_PER_AUTHOR: MaxHeadsPerAuthor = match NonZeroUsize::new(8) {
    Some(max) => MaxHeadsPerAuthor(max),
    None => MaxHeadsPerAuthor(NonZeroUsize::MIN),
};

impl MaxHeadsPerAuthor {
    /// Construit un plafond à partir du nombre maximal de têtes concurrentes par auteur.
    ///
    /// # Errors
    ///
    /// [`MaxHeadsError::Zero`] si `count` vaut 0.
    pub fn try_new(count: usize) -> Result<Self, MaxHeadsError> {
        NonZeroUsize::new(count)
            .map(Self)
            .ok_or(MaxHeadsError::Zero)
    }

    #[must_use]
    pub fn get(self) -> usize {
        self.0.get()
    }
}

impl TryFrom<usize> for MaxHeadsPerAuthor {
    type Error = MaxHeadsError;

    fn try_from(count: usize) -> Result<Self, Self::Error> {
        Self::try_new(count)
    }
}

impl core::fmt::Display for MaxHeadsPerAuthor {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Display::fmt(&self.0, formatter)
    }
}

/// Réglages du moteur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct EngineConfig {
    /// Plafond de dérive : une `obs` reçue plus avancée est refusée. `state` et `_mx` n'en ont
    /// pas.
    pub max_clock_drift: ClockDriftMs,
    /// Plafond de tirage : l'horloge locale ne suit un HLC reçu que jusqu'à ce plafond.
    pub max_clock_pull: ClockPullMs,
    /// Taille maximale d'une trame émise.
    pub frame_budget: FrameBudget,
    /// Capacité du dictionnaire des noms d'entité appris.
    pub name_dictionary_capacity: NonZeroUsize,
    /// Durée sans opération reçue ni écrite avant qu'une entité soit marquée inactive.
    pub entity_inactivity: Millis,
    /// Capacité du tampon des opérations vérifiées en attente de parents.
    pub parents_wait_capacity: NonZeroUsize,
    /// Capacité du tampon des trames non vérifiées, en attente d'une référence ou d'un auteur.
    pub unverified_wait_capacity: NonZeroUsize,
    /// Nombre de réponses à des demandes de parents en attente par lien ; au-delà, l'excédent
    /// est écarté et compté par [`Engine::answers_dropped`], même urgent : sur un lien sans
    /// crédit, des réponses `Routine` retenues occupent ces places.
    pub parents_answer_capacity: NonZeroUsize,
    /// Relances d'une demande de parents sans réponse, avant l'abandon de l'opération.
    pub parents_retry_limit: RetryLimit,
    /// Délai avant la première relance ; il double à chaque relance, plus un aléa d'au plus la
    /// moitié du délai.
    pub parents_retry_delay: Millis,
    /// Échecs sur un même voisin avant de basculer une demande de parents vers un autre lien
    /// direct ouvert.
    pub parents_failover_after: FailoverAfter,
    /// Nombre maximal d'entités dont l'état fusionné reste en mémoire ; `None` pour aucune borne.
    /// Une entité évincée est reconstruite depuis le journal quand on en a de nouveau besoin :
    /// la borne ne change pas les valeurs fusionnées. Pour une entité hors cache, évincée ou
    /// recalculée (révocation, retrait ACL) sans avoir été chargée, le moteur retient une
    /// empreinte de sa valeur et n'émet rien si le recalcul la retrouve. Il émet un `Publish` ou un
    /// `Retract` peut-être à valeur inchangée quand l'empreinte manque :
    /// - au premier recalcul, après un redémarrage, d'une entité pas encore rechargée ;
    /// - avec une borne, quand l'empreinte a été oubliée : au plus `4 × capacity` sont retenues.
    ///
    /// Sans borne, les empreintes ne sont pas plafonnées : la mémoire en garde une par entité
    /// recalculée et pas encore rechargée.
    ///
    /// Hors borne, le moteur retient aussi, par entité `obs`, la dernière `obs` appliquée sans
    /// être stockée : ces entrées n'existent qu'après une révocation.
    pub state_cache_capacity: Option<NonZeroUsize>,
    /// Entités recalculées au plus par `Tick` après une révocation ou un retrait ACL ; `None` :
    /// le recalcul a lieu en entier dans l'événement qui abaisse l'horizon. Une entité en
    /// attente que touche un événement est recalculée avant usage, hors de ce budget.
    pub max_recalc_per_tick: Option<NonZeroUsize>,
    /// Réglages d'admission d'un nœud contraint.
    pub admission: AdmissionConfig,
    /// Décalage de la graine de l'aléa des relances ; la graine dérive de la clé publique du
    /// nœud, le cœur ne tire aucun hasard lui-même.
    pub parents_retry_seed: RetrySeed,
    /// Part du débit de chaque lien réservée à `Routine`.
    pub routine_reserve: RoutineReserve,
    /// Budget d'octets des réémissions de garde par fenêtre de `Tick`, en octets encodés
    /// d'opération et par envoi vers un lien de destination ; `None` : sans budget.
    pub custody_retransmit_budget: Option<RetransmitBudget>,
    /// Attente maximale d'un accusé de garde, à partir du premier préfixe de son lot ;
    /// [`Engine::next_deadline`] l'annonce. Un lot plein ou qui porte un accusé `Flash` part sans
    /// attendre. Nulle, le lot part au `Tick` suivant. Un lot en attente est perdu si son lien se
    /// ferme ou se rouvre : il n'est accusé de nouveau que si l'auteur réémet.
    pub custody_ack_delay: Millis,
    /// Mode feuille : le nœud n'émet ni accusé de garde ni réponse de relais (demandes de
    /// parents, demandes de noms, relais à la réception) pour les opérations des autres ; il
    /// continue d'émettre ses propres écritures, d'annoncer son empreinte de registre et de
    /// recevoir et fusionner celles des autres. Le registre fait exception : quand l'empreinte d'un
    /// voisin diffère, il envoie toutes les opérations `_mx` stockées, celles des autres comprises.
    /// `false` par défaut, `true` dans [`EngineConfig::class_0`].
    ///
    /// Il fixe aussi les places de l'antichambre ([`Ingestion::KeptAside`]) : 12 en mode feuille,
    /// 96 sinon.
    pub leaf: bool,
    /// Nombre maximal de têtes concurrentes non fusionnées qu'un même auteur peut maintenir sur
    /// une entité `state` ; une opération entrante qui le dépasserait est refusée localement.
    pub max_heads_per_author: MaxHeadsPerAuthor,
    /// Garde-fou de l'horloge physique locale : plancher au démarrage, *holdover* et quorum de
    /// pairs.
    pub clock_guard: ClockGuardConfig,
    /// Réconciliation avec les voisins par le `Reconciler` : ouverte à l'ouverture des liens et
    /// périodiquement, et répondue quand le voisin l'ouvre. `false` : aucun message de
    /// réconciliation n'est émis et ceux qui arrivent sont ignorés. Le relais de `_mx` et
    /// l'empreinte de registre périodique ne dépendent pas de ce réglage.
    pub reconcile: bool,
    /// Délai entre deux réconciliations ouvertes par ce nœud sur un même lien, à partir de
    /// l'ouverture de la précédente. Elles partent au `Tick` ou à la trame suivant l'échéance :
    /// [`Engine::next_deadline`] ne l'annonce pas, l'hôte envoie un `Tick` au moins une fois par
    /// période. Une session dont le pair a déjà répondu et qui attend encore une réponse n'est
    /// pas remplacée à l'échéance : sa dernière requête est renvoyée à l'instant que
    /// [`Engine::next_deadline`] annonce, quatre fois au plus ; une session sans aucune réponse
    /// est remplacée.
    ///
    /// C'est aussi la période de l'empreinte de registre `05`, émise au `Tick` sur chaque lien
    /// ouvert hors amorçage ; [`Engine::next_deadline`] ne l'annonce pas non plus. Hors amorçage,
    /// un lien ne porte qu'une empreinte par période, annonce ou réponse à celle du voisin, plus
    /// une avec chaque envoi de `_mx` accordé parce que les registres diffèrent ; celle de
    /// l'ouverture du lien et ses relances ne comptent pas, et [`Event::LinkRestored`] en émet une
    /// sans attendre la période, nulle ou non, au plus une par seconde et par lien. Un lien dont le
    /// budget ne porte pas la trame est passé sans erreur. Nulle, elle ne fait émettre aucune `05`
    /// périodique, et une seule réponse par ouverture de lien : une perte de `_mx` n'est alors
    /// réparée que si le voisin annonce la sienne. Nulle, elle ne borne pas non plus les envois de
    /// `_mx` : chaque empreinte différente reçue en fait partir un complet, dès que le précédent a
    /// quitté la file du lien.
    pub sync_period: Millis,
    /// Plus court délai avant le renvoi d'une requête de réconciliation sans réponse, quand
    /// l'aller-retour du lien est mesuré : le délai est 4 fois l'aller-retour, sans descendre
    /// sous cette valeur ni dépasser 120 s. Une valeur nulle compte pour 1 ms, une valeur au-delà
    /// de 120 s pour 120 s. Sans mesure, le premier délai reste de 2 s. Après une requête renvoyée,
    /// répondue ou abandonnée, l'attente allongée sert encore à la suivante, jusqu'à la mesure
    /// suivante, prise sur un échange sans renvoi.
    pub sync_resend_min: Millis,
    /// Plafond de l'attente, doublée à chaque renvoi, en multiple du délai tiré de
    /// l'aller-retour mesuré ; à 1, elle ne double pas. Elle ne dépasse jamais 120 s, seul
    /// plafond quand l'aller-retour n'est pas mesuré. Quatre renvois au plus, quelle que soit
    /// la valeur.
    pub sync_resend_max_backoff: NonZeroU32,
    /// Plafond de la période d'un lien : quand une réconciliation terminée ne transfère rien
    /// d'utile alors que les ensembles diffèrent, la période du lien double jusque-là ; elle
    /// revient à `sync_period` à l'ouverture du lien ou à l'insertion d'une opération nouvelle.
    /// Une valeur inférieure à `sync_period` laisse la période inchangée.
    ///
    /// Il borne de même l'espacement des envois de `_mx` à un voisin dont l'empreinte de registre
    /// reste différente : les trois premiers envois sont séparés de `sync_period`, puis l'attente
    /// double. Le compte repart de zéro à l'ouverture du lien, à la réception d'une empreinte
    /// égale ou à l'insertion d'une opération `_mx` nouvelle. Un envoi perdu peut donc, après
    /// trois pertes, n'être repris qu'après cette borne.
    pub sync_period_max: Millis,
    /// Rafale des travaux de réconciliation d'un lien : messages reçus et demandes de parents.
    /// Elle se remplit en entier en [`Self::sync_refill`] au plus, en temps monotone. Un travail sans
    /// jeton attend, dans une file de ce même nombre de travaux par lien, et
    /// [`Engine::next_deadline`] annonce l'instant où il pourra être fait. Une demande de parents
    /// rejoint d'abord les demandes en attente qui ont de la place ; ce qui ne tient pas dans la
    /// file pleine est écarté, sans réponse ni compteur. La file et les seaux du lien sont oubliés à
    /// sa fermeture et à sa réouverture.
    pub sync_messages_per_tick: NonZeroUsize,
    /// Rafale du seau d'octets d'un lien : ce nombre de trames de son budget, en octets de corps
    /// d'opération que la réconciliation met en file d'envoi ; elle se remplit en entier en
    /// [`Self::sync_refill`] au plus. Un message part en entier, et le seau peut finir endetté : le
    /// message de réconciliation suivant du lien n'est traité que quand la dette est payée et qu'une
    /// trame tient de nouveau. Une opération trop grande pour le budget n'est pas envoyée, ni ses
    /// descendants.
    pub sync_frames_per_tick: NonZeroUsize,
    /// Rafale des identifiants que la réconciliation demande à un pair sur un lien, remplie en
    /// [`Self::sync_refill`] au plus. Les suivants ne sont pas demandés ; la réconciliation suivante
    /// les redemande, et la période n'est pas allongée.
    pub sync_requests_per_tick: NonZeroUsize,
    /// Durée maximale dans laquelle chacun des trois seaux d'un lien se remplit entièrement. Chaque
    /// seau reçoit un nombre entier de jetons par seconde, arrondi au-dessus, donc au moins un : il
    /// se remplit plus vite que réglé quand l'arrondi joue. À éviter au-delà d'une seconde pour une
    /// petite rafale : avec une rafale de 4 et 60 s, 63 messages sont traités en une minute au lieu
    /// de 8.
    pub sync_refill: Millis,
    /// Délai de regroupement avant l'envoi d'une écriture locale `Routine` :
    /// [`Engine::next_deadline`] annonce `now + routine_flush_delay` dès qu'une écriture `Routine`
    /// est mise en file sur au moins un lien prêt (hors amorçage) ; `Flash` et `Immediate`
    /// déclenchent un vidage immédiat dans la sortie de `Event::LocalWrite`, dans la limite du
    /// crédit disponible sur chaque lien.
    pub routine_flush_delay: Millis,
    /// Crédit d'octets en vol autorisé par lien, en nombre de trames du budget du lien (`Some(n)`
    /// = `n × budget` octets ; `None` = sans limite, pour un transport qui n'émet pas
    /// [`Event::LinkReady`]). Surchargeable par lien via [`Engine::set_link_credit_frames`].
    pub link_credit_frames: Option<NonZeroUsize>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_clock_drift: DEFAULT_MAX_CLOCK_DRIFT,
            max_clock_pull: DEFAULT_MAX_CLOCK_PULL,
            frame_budget: DEFAULT_FRAME_BUDGET,
            name_dictionary_capacity: DEFAULT_NAME_DICTIONARY_CAPACITY,
            entity_inactivity: DEFAULT_ENTITY_INACTIVITY,
            parents_wait_capacity: DEFAULT_PARENTS_WAIT_CAPACITY,
            unverified_wait_capacity: DEFAULT_UNVERIFIED_WAIT_CAPACITY,
            parents_answer_capacity: DEFAULT_PARENTS_ANSWER_CAPACITY,
            parents_retry_limit: DEFAULT_PARENTS_RETRY_LIMIT,
            parents_retry_delay: DEFAULT_PARENTS_RETRY_DELAY,
            parents_failover_after: DEFAULT_PARENTS_FAILOVER_AFTER,
            state_cache_capacity: None,
            max_recalc_per_tick: None,
            admission: AdmissionConfig::default(),
            parents_retry_seed: RetrySeed(0),
            routine_reserve: RoutineReserve::DEFAULT,
            custody_retransmit_budget: None,
            custody_ack_delay: DEFAULT_CUSTODY_ACK_DELAY,
            leaf: false,
            max_heads_per_author: DEFAULT_MAX_HEADS_PER_AUTHOR,
            clock_guard: ClockGuardConfig::default(),
            reconcile: true,
            sync_period: DEFAULT_SYNC_PERIOD,
            sync_resend_min: DEFAULT_SYNC_RESEND_MIN,
            sync_resend_max_backoff: DEFAULT_SYNC_RESEND_MAX_BACKOFF,
            sync_period_max: DEFAULT_SYNC_PERIOD_MAX,
            sync_messages_per_tick: DEFAULT_SYNC_MESSAGES_PER_TICK,
            sync_frames_per_tick: DEFAULT_SYNC_FRAMES_PER_TICK,
            sync_requests_per_tick: DEFAULT_SYNC_REQUESTS_PER_TICK,
            sync_refill: DEFAULT_SYNC_REFILL,
            routine_flush_delay: DEFAULT_ROUTINE_FLUSH_DELAY,
            link_credit_frames: Some(DEFAULT_LINK_CREDIT_FRAMES),
        }
    }
}

impl EngineConfig {
    /// Profil d'un nœud de classe 0 (microcontrôleur, 128 à 512 Ko de RAM) : tampons réduits,
    /// peu de relances, vérifications et résolutions plafonnées, mode feuille actif, donc 12
    /// places d'antichambre. Les valeurs sont celles de `docs/INTEGRATION.md` §4.
    #[must_use]
    pub fn class_0() -> Self {
        let sized = |count| NonZeroUsize::new(count).unwrap_or(NonZeroUsize::MIN);
        Self {
            max_clock_drift: DEFAULT_MAX_CLOCK_DRIFT,
            max_clock_pull: DEFAULT_MAX_CLOCK_PULL,
            frame_budget: DEFAULT_FRAME_BUDGET,
            name_dictionary_capacity: sized(64),
            entity_inactivity: DEFAULT_ENTITY_INACTIVITY,
            parents_wait_capacity: sized(16),
            unverified_wait_capacity: sized(16),
            parents_answer_capacity: sized(8),
            parents_retry_limit: RetryLimit(3),
            parents_retry_delay: DEFAULT_PARENTS_RETRY_DELAY,
            parents_failover_after: DEFAULT_PARENTS_FAILOVER_AFTER,
            state_cache_capacity: Some(sized(8)),
            max_recalc_per_tick: Some(sized(8)),
            admission: AdmissionConfig::class_0(),
            parents_retry_seed: RetrySeed(0),
            routine_reserve: RoutineReserve::DEFAULT,
            custody_retransmit_budget: Some(RetransmitBudget(DEFAULT_FRAME_BUDGET.0)),
            custody_ack_delay: DEFAULT_CUSTODY_ACK_DELAY,
            leaf: true,
            max_heads_per_author: CLASS_0_MAX_HEADS_PER_AUTHOR,
            clock_guard: ClockGuardConfig::default(),
            reconcile: true,
            sync_period: Millis(DEFAULT_SYNC_PERIOD.0.saturating_mul(4)),
            sync_resend_min: CLASS_0_SYNC_RESEND_MIN,
            sync_resend_max_backoff: DEFAULT_SYNC_RESEND_MAX_BACKOFF,
            sync_period_max: DEFAULT_SYNC_PERIOD_MAX,
            sync_messages_per_tick: sized(4),
            sync_frames_per_tick: sized(16),
            sync_requests_per_tick: sized(16),
            sync_refill: DEFAULT_SYNC_REFILL,
            routine_flush_delay: DEFAULT_ROUTINE_FLUSH_DELAY,
            link_credit_frames: Some(DEFAULT_LINK_CREDIT_FRAMES),
        }
    }
}

/// Ce que l'appelant remet au moteur. `now` est l'instant de l'hôte : le temps Unix et le temps
/// monotone, lus ensemble.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    LocalWrite {
        write: LocalWrite,
        now: HostTime,
    },
    /// `from` est le lien d'où la trame est arrivée ; `peer` est le voisin qui l'a émise,
    /// tel que l'annonce le transport.
    FrameReceived {
        from: LinkId,
        peer: NodeId,
        frame: Frame,
        now: HostTime,
    },
    Tick {
        now: HostTime,
    },
    /// Lien ouvert à `now`. Si le voisin du lien est inconnu (aucune trame reçue sur ce lien),
    /// `CustodyPolicy::on_link_up` n'est pas appelé et le lien n'est pas une cible de
    /// réémission tant qu'aucune trame ne l'a désigné.
    LinkUp {
        link: LinkId,
        now: HostTime,
    },
    LinkDown {
        link: LinkId,
    },
    /// L'hôte dit que le voisin d'un lien ouvert est de nouveau joignable : l'empreinte du
    /// registre repart, un amorçage en attente retrouve toutes ses relances, et sinon une session
    /// de réconciliation s'ouvre sans attendre la période, sauf si une requête attend encore en
    /// file. Rien de ce qui attend n'est jeté, et ni crédit ni quota de travail reçu n'est rendu.
    ///
    /// Une relance au plus par lien et par seconde monotone : une demande arrivée trop tôt est
    /// faite par le premier `Tick` passé la seconde, à l'échéance qu'annonce
    /// [`Engine::next_deadline`] ; plusieurs demandes n'en font qu'une, et `LinkDown` l'oublie.
    /// Sans effet sur un lien jamais ouvert ou fermé. Rien ne confirme que le voisin a reçu quoi
    /// que ce soit. Pendant un amorçage, une empreinte que le budget du lien ne porte pas est
    /// abandonnée sans erreur : [`EngineError::Frame`] sort au `Tick` qui atteint la relance
    /// suivante de l'amorçage, [`EngineConfig::parents_retry_delay`] plus tard.
    LinkRestored {
        link: LinkId,
        now: HostTime,
    },
    /// Le lien a fini de sérialiser ou transmettre `bytes` octets : recharge le crédit d'octets
    /// en vol et vide la file d'envoi du lien jusqu'au crédit disponible.
    LinkReady {
        link: LinkId,
        bytes: ReleasedBytes,
        now: HostTime,
    },
}

impl Event {
    /// L'instant de l'hôte ; `LinkDown` n'en porte pas.
    fn dated_at(&self) -> Option<HostTime> {
        match *self {
            Self::LocalWrite { now, .. }
            | Self::FrameReceived { now, .. }
            | Self::Tick { now }
            | Self::LinkUp { now, .. }
            | Self::LinkRestored { now, .. }
            | Self::LinkReady { now, .. } => Some(now),
            Self::LinkDown { .. } => None,
        }
    }
}

/// Ce que le moteur demande à l'appelant de faire.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Action {
    Send {
        to: LinkId,
        frame: Frame,
    },
    Publish(EntityUpdate),
    /// L'entité n'a plus de valeur : toute écriture qui la portait est au-delà d'un horizon de
    /// révocation ou d'un retrait ACL. L'hôte oublie la valeur qu'il tenait.
    Retract(EntityName),
    /// L'opération a atteint le facteur de garde : `k` gardiens distincts de l'auteur l'ont
    /// accusée.
    Secured(OpId),
    /// L'opération a cessé d'être sécurisée après la révocation d'un gardien dont l'accusé est
    /// écarté par son horizon (y compris en coupure totale à horizon 0).
    Unsecured(OpId),
    /// Deux opérations `state` d'un même auteur sur une même entité sont deux racines ou
    /// partagent un parent : la preuve d'équivoque est émise une fois par couple
    /// `(auteur, entité)`.
    Equivocation(EquivocationProof),
    /// Aucun lien ouvert ne peut porter cette opération locale : elle est stockée, mais elle
    /// dépasse le budget de chaque lien ouvert.
    NoLinkFits(OpId),
    /// L'horloge physique locale ne tient pas : le nœud reste disponible et rien n'est rejeté à
    /// cause d'elle. `BelowFloor` et `Jump` mettent le moteur en *holdover* : il utilise le temps
    /// dérivé du temps monotone jusqu'à la sortie. `LocalLate` et `LocalEarly` ne sont qu'un
    /// diagnostic.
    ClockFault(ClockFault),
    /// Une écriture `state` de `author` est bloquée : plus de 12 écritures retirées par une
    /// révocation la séparent des écritures les plus proches qui ne le sont pas, ou elle descend
    /// d'une écriture bloquée. Le nœud ne la cite plus et ne la met plus en file d'envoi ; ce qui
    /// y était déjà peut partir. Elle est à refaire. Rendu une fois par démarrage pour chaque
    /// écriture : l'hôte peut le revoir après un redémarrage.
    ///
    /// Elle ne sert jamais de moitié à une preuve d'équivoque. Dans un ensemble ou
    /// un dictionnaire, une suppression non bloquée, datée strictement après elle, efface aussi
    /// son ajout : il est à refaire, et le nœud ne le refait pas.
    WriteBlocked {
        entity: EntityName,
        op: OpId,
        author: PublicKey,
    },
}

/// Sort de l'opération présentée au journal.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Ingestion {
    Inserted(OpId),
    /// Une `obs` écartée par le journal à cause d'une `obs` plus récente qu'une règle d'accès, ou
    /// une expiration, exclut : appliquée à l'état et publiée, mais absente du journal, donc ni
    /// relayée ni réconciliée. Celle qu'une révocation écarte est enlevée, et la plus ancienne
    /// rend [`Self::Inserted`].
    AppliedNotStored(OpId),
    AlreadyPresent(OpId),
    /// Écriture retirée qu'une écriture en attente cite : gardée en mémoire, dans une antichambre
    /// bornée, sans valeur publiée. Elle n'entre au journal qu'avec une écriture qui en descend.
    KeptAside(OpId),
    /// L'opération est vérifiée mais des parents manquent : elle attend dans le tampon, et ces
    /// parents ont été demandés au lien d'origine.
    AwaitingParents {
        id: OpId,
        missing: Vec<OpId>,
    },
    /// La trame n'est pas vérifiable : une référence (nom, parent) ou l'auteur n'est pas résolu.
    /// Elle attend dans le tampon des trames non vérifiées ; les noms et parents ont été
    /// demandés au lien d'origine, l'auteur jamais.
    AwaitingReferences {
        digest: EnvelopeDigest,
        missing: MissingData,
    },
    /// La part de vérifications du lien est vide, ou des trames de ce lien attendent déjà : la
    /// trame, ou ce qui reste d'une composite ou d'un accusé de garde à plusieurs clés
    /// candidates, attend un `Tick` suivant. Ne garantit pas son traitement : la file est bornée
    /// et évince.
    Deferred,
    Refused(Refusal),
}

/// Motif pour lequel une trame reçue n'entre pas dans le journal.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Refusal {
    #[error("trame refusée : {0}")]
    Frame(#[from] FrameError),
    #[error("enveloppe non vérifiée : {0}")]
    Unverified(OpenError),
    #[error("opération de classe {0:?}, que cette version du moteur ne traite pas")]
    UnsupportedClass(DataClass),
    #[error("auteur {author:?} non autorisé à {hlc:?}")]
    Unauthorized { author: PublicKey, hlc: Hlc },
    #[error("auteur {author:?} sans droit d'écriture sur {entity:?} à {hlc:?}")]
    AccessDenied {
        author: PublicKey,
        entity: EntityName,
        hlc: Hlc,
    },
    #[error("horloge : {0}")]
    Clock(HlcError),
    #[error("opération de registre refusée à la réception : {0}")]
    Registry(#[from] RegistryError),
    #[error("le parent {parent:?} n'appartient pas à l'entité {entity:?}")]
    ForeignParent { parent: OpId, entity: EntityName },
    #[error(
        "l'auteur {author:?} aurait {heads} têtes concurrentes sur {entity:?}, au-delà du plafond de {max}"
    )]
    TooManyHeads {
        author: PublicKey,
        entity: EntityName,
        heads: usize,
        max: MaxHeadsPerAuthor,
    },
    #[error("plus d'écritures retirées sous {id:?} que ce que le nœud range")]
    TooManyCutParents { id: OpId },
    #[error("mutation refusée : {0}")]
    Mutation(#[from] MutationError),
    #[error("forme compressée refusée : {0}")]
    Resolve(#[from] ResolveError),
    #[error("lot compressé refusé : {0}")]
    ResolveBatch(#[from] BatchResolveError),
    #[error("enveloppe sur le fil refusée : {0}")]
    Wire(WireOpenError),
}

impl From<WireOpenError> for Refusal {
    fn from(error: WireOpenError) -> Self {
        match error {
            WireOpenError::Canonical(error) => Self::Unverified(error),
            WireOpenError::Compressed(error) => Self::Resolve(error),
            WireOpenError::CompressedBatch(error) => Self::ResolveBatch(error),
            other => Self::Wire(other),
        }
    }
}

/// Références d'une forme compressée que le récepteur ne sait pas résoudre, dans l'ordre du
/// fil et sans doublon.
pub type MissingData = MissingRefs;

/// Ce qu'ouvrir le corps d'une trame donne : les opérations vérifiées, ou ce qu'il manque pour
/// les vérifier.
enum Opened {
    Ops(Vec<VerifiedOp>),
    Unresolved(MissingData, Priority),
}

/// Le plus pressé de ce que le journal porte depuis la dernière validation réussie
/// ([`Engine::uncommitted`]). L'ordre des variantes est celui de l'urgence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[non_exhaustive]
pub enum Uncommitted {
    #[default]
    Nothing,
    /// Des `obs` non `Flash`, ou des retraits d'`obs` : la validation peut attendre.
    Obs,
    /// Au moins une `obs` `Flash`, sans `state` : à valider sans attendre, l'envoi pouvant
    /// précéder la validation.
    FlashObs,
    /// Au moins un `state`, `_mx` compris : à valider avant tout envoi ou accusé.
    State,
}

/// Résultat de [`Engine::handle`] : les actions, dans l'ordre, et le sort de chaque opération
/// présentée au journal par l'événement, dans l'ordre du fil (une trame refusée avant toute
/// opération compte pour un refus).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Output {
    pub actions: Vec<Action>,
    pub ingestions: Vec<Ingestion>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EngineError {
    #[error("écriture locale de classe {0:?}, que cette version du moteur ne traite pas")]
    UnsupportedClass(DataClass),
    #[error("horloge : {0}")]
    Clock(#[from] HlcError),
    #[error("opération locale invalide : {0}")]
    Operation(#[from] OperationError),
    #[error("scellement de l'opération locale : {0}")]
    Seal(#[from] SealError),
    #[error("ouverture de l'opération locale : {0}")]
    Open(#[from] OpenError),
    #[error("stockage : {0}")]
    Store(#[from] StoreError),
    #[error("trame : {0}")]
    Frame(#[from] FrameError),
    #[error("journal : {0}")]
    Journal(DagError),
    #[error("écriture de registre refusée : {0}")]
    Registry(#[from] RegistryError),
    #[error("auteur {author:?} sans droit d'écriture sur {entity:?} à {hlc:?}")]
    AccessDenied {
        author: PublicKey,
        entity: EntityName,
        hlc: Hlc,
    },
    #[error("mutation locale refusée : {0}")]
    Mutation(#[from] MutationError),
    #[error("fusion : {0}")]
    Merge(StateError<StoreError>),
    #[error("réconciliation : {0}")]
    Reconcile(#[from] ReconcileError),
}

impl From<DagError> for EngineError {
    fn from(error: DagError) -> Self {
        match error {
            DagError::Store(error) => Self::Store(error),
            other => Self::Journal(other),
        }
    }
}

/// Nœud mx sans entrées-sorties : une machine à états synchrone.
#[derive(Debug)]
pub struct Engine<S, G, A = Registry, Q = LinkScheduler, C = StaticPolicy, R = RangeReconciler> {
    store: S,
    signer: G,
    registry: Registry,
    access: Option<Box<A>>,
    names: NameTable,
    config: EngineConfig,
    scheduler: Q,
    schedulers: LinkTable<Q>,
    link_budgets: LinkTable<FrameBudget>,
    link_credit_overrides: LinkTable<Option<NonZeroUsize>>,
    link_credits: LinkTable<usize>,
    bootstraps: LinkTable<LinkBootstrap>,
    registry_syncs: LinkTable<RegistrySync>,
    /// Liens à vider dans la sortie de la réception en cours : ils portent une opération relayée.
    relayed: BTreeSet<LinkId>,
    /// Liens sur lesquels l'intégrateur a activé le relais des opérations `Flash`.
    flash_relays: BTreeSet<LinkId>,
    /// Liens dont le voisin relance l'échange en se faisant de nouveau entendre.
    auto_restores: BTreeSet<LinkId>,
    repeats: repeat::Repeats,
    registry_links: LinkTable<RegistryLink>,
    peers: BTreeMap<LinkId, NodeId>,
    custody: CustodyState<C>,
    clock: Hlc,
    pending: Pending,
    aside: Aside,
    answer_queues: LinkTable<AnswerQueue>,
    answer_used: LinkTable<usize>,
    emit_due: Option<UnixMillis>,
    routine_flush_due: Option<UnixMillis>,
    answers_dropped: u64,
    /// `None` sans borne sur les vérifications.
    verifs: Option<ShareBucket>,
    /// Liens dont une trame à rouvrir attend un jeton.
    reopen_blocked: Vec<LinkId>,
    /// Instant physique du prochain jeton attendu par un travail en file.
    verif_due: Option<UnixMillis>,
    equivocations: BTreeMap<PublicKey, u64>,
    reported_equivocations: BTreeSet<(PublicKey, EntityName)>,
    merged: Merged,
    blocks: Blocks,
    retained: Retained,
    clock_anomalies: BTreeMap<PublicKey, u64>,
    guard: ClockGuard,
    boot_pending: bool,
    /// Les valeurs du journal restent à rendre à l'hôte.
    republish_pending: bool,
    uncommitted: Uncommitted,
    pending_faults: Vec<ClockFault>,
    reconciler: R,
    syncs: SyncSchedule,
    metrics: Metrics,
}

/// Plancher de l'horloge locale : le premier HLC de la date de construction, `0` sans plancher.
fn boot_floor(build_epoch: UnixMillis) -> Hlc {
    if build_epoch.0 == 0 {
        return Hlc::default();
    }
    Hlc::default().local_write(build_epoch).unwrap_or_default()
}

/// Graine de l'aléa des relances dérivée de la clé du nœud : deux nœuds de clés différentes
/// n'ont pas la même, sans réglage de l'appelant.
fn retry_seed_of(key: &PublicKey) -> u64 {
    let mut word = [0; 8];
    word.copy_from_slice(&key.0[..8]);
    u64::from_le_bytes(word)
}

impl<S: Store, G: Signer, C: CustodyPolicy> Engine<S, G, Registry, LinkScheduler, C> {
    /// `registry` décide quels auteurs sont admis à la réception et porte, par défaut, la
    /// politique d'accès *fail-closed* ; `custody` est la politique de garde explicite du nœud
    /// (`StaticPolicy::unsecured()` pour `k = 0`).
    #[must_use]
    pub fn new(store: S, signer: G, registry: Registry, config: EngineConfig, custody: C) -> Self {
        let scheduler = LinkScheduler::new(config.routine_reserve);
        Self::with_policies(store, signer, registry, config, scheduler, custody)
    }
}

impl<S: Store, G: Signer, A: AccessPolicy, C: CustodyPolicy> Engine<S, G, A, LinkScheduler, C> {
    /// Assemble le moteur avec une politique d'accès explicite `access` (`AllowAll`,
    /// `StaticAccessPolicy`, ou toute autre implémentation) ; sans elle, [`Engine::new`] applique
    /// la politique *fail-closed* du registre.
    #[must_use]
    pub fn with_access(
        store: S,
        signer: G,
        registry: Registry,
        config: EngineConfig,
        custody: C,
        access: A,
    ) -> Self {
        let scheduler = LinkScheduler::new(config.routine_reserve);
        Self::with_policies_and_access(store, signer, registry, config, scheduler, custody, access)
    }
}

impl<S: Store, G: Signer, Q: Scheduler + Clone, C: CustodyPolicy> Engine<S, G, Registry, Q, C> {
    /// Assemble le moteur avec l'ordonnanceur `scheduler`, la politique de garde `custody` et la
    /// politique d'accès *fail-closed* du registre.
    #[must_use]
    pub fn with_policies(
        store: S,
        signer: G,
        registry: Registry,
        config: EngineConfig,
        scheduler: Q,
        custody: C,
    ) -> Self {
        Self::assemble(store, signer, registry, config, scheduler, custody, None)
    }
}

impl<S: Store, G: Signer, A: AccessPolicy, Q: Scheduler + Clone, C: CustodyPolicy>
    Engine<S, G, A, Q, C>
{
    /// Assemble le moteur avec l'ordonnanceur `scheduler`, la politique de garde `custody` et la
    /// politique d'accès explicite `access`.
    #[must_use]
    pub fn with_policies_and_access(
        store: S,
        signer: G,
        registry: Registry,
        config: EngineConfig,
        scheduler: Q,
        custody: C,
        access: A,
    ) -> Self {
        Self::assemble(
            store,
            signer,
            registry,
            config,
            scheduler,
            custody,
            Some(Box::new(access)),
        )
    }
}

impl<S: Store, G: Signer, A: AccessPolicy, Q: Scheduler + Clone, C: CustodyPolicy>
    Engine<S, G, A, Q, C>
{
    fn assemble(
        store: S,
        signer: G,
        registry: Registry,
        config: EngineConfig,
        scheduler: Q,
        custody: C,
        access: Option<Box<A>>,
    ) -> Self {
        let retry_seed = retry_seed_of(&signer.public_key()) ^ config.parents_retry_seed.0;
        let mut custody = CustodyState::new(custody);
        for (key, horizon) in registry.revocations() {
            let _ = custody.on_guardian_revoked(&NodeId(key.0), horizon);
            if registry.is_anchor(&key) {
                for target in registry.enrolment_targets(&key) {
                    if let Some(horizon) = registry.authorization_cutoff(&target) {
                        let _ = custody.on_guardian_revoked(&NodeId(target.0), horizon);
                    }
                }
            }
        }
        for admin in registry.anchor() {
            for target in registry.enrolment_targets(&admin) {
                custody.set_guardian_expiry(target, registry.authorization_cutoff(&target));
            }
        }
        Self {
            store,
            signer,
            registry,
            access,
            names: NameTable::new(config.name_dictionary_capacity, config.entity_inactivity),
            config,
            scheduler,
            schedulers: LinkTable::default(),
            link_budgets: LinkTable::default(),
            link_credit_overrides: LinkTable::default(),
            link_credits: LinkTable::default(),
            bootstraps: LinkTable::default(),
            registry_syncs: LinkTable::default(),
            relayed: BTreeSet::new(),
            flash_relays: BTreeSet::new(),
            auto_restores: BTreeSet::new(),
            repeats: repeat::Repeats::default(),
            registry_links: LinkTable::default(),
            peers: BTreeMap::new(),
            custody,
            clock: boot_floor(config.clock_guard.build_epoch),
            aside: Aside::default(),
            pending: Pending::new(
                config.parents_wait_capacity,
                config.unverified_wait_capacity,
                config.parents_retry_limit,
                config.parents_retry_delay,
                retry_seed,
                config.parents_failover_after,
            ),
            answer_queues: LinkTable::default(),
            answer_used: LinkTable::default(),
            emit_due: None,
            routine_flush_due: None,
            answers_dropped: 0,
            verifs: config
                .admission
                .verif_budget
                .map(|budget| ShareBucket::new(budget.burst.get(), budget.per_second.get())),
            reopen_blocked: Vec::new(),
            verif_due: None,
            equivocations: BTreeMap::new(),
            reported_equivocations: BTreeSet::new(),
            merged: Merged::new(config.state_cache_capacity),
            blocks: Blocks::default(),
            retained: Retained::new(config.state_cache_capacity),
            clock_anomalies: BTreeMap::new(),
            guard: ClockGuard::new(
                config.clock_guard,
                config.max_clock_pull.0,
                config.max_clock_drift.0,
            ),
            boot_pending: true,
            republish_pending: true,
            uncommitted: Uncommitted::Nothing,
            pending_faults: Vec::new(),
            reconciler: RangeReconciler::default(),
            syncs: SyncSchedule::new(ResendDelays {
                min: config.sync_resend_min,
                max_backoff: config.sync_resend_max_backoff,
            }),
            metrics: Metrics::default(),
        }
    }
}

impl<
        S: Store,
        G: Signer,
        A: AccessPolicy,
        Q: Scheduler + Clone,
        C: CustodyPolicy,
        R: Reconciler,
    > Engine<S, G, A, Q, C, R>
{
    /// Remplace la réconciliation par défaut ([`RangeReconciler`]) par `reconciler`, par exemple
    /// `NaiveIds`, une ligne de base des mesures. À appeler avant le premier événement : les
    /// sessions ouvertes avec la précédente sont perdues.
    ///
    /// `NaiveIds` ne borne pas le nombre d'opérations qu'un message rend à envoyer : un court
    /// message peut faire charger et trier tout le journal. Ne pas l'exposer à un pair non fiable.
    #[must_use]
    pub fn with_reconciler<R2: Reconciler>(self, reconciler: R2) -> Engine<S, G, A, Q, C, R2> {
        Engine {
            store: self.store,
            signer: self.signer,
            registry: self.registry,
            access: self.access,
            names: self.names,
            config: self.config,
            scheduler: self.scheduler,
            schedulers: self.schedulers,
            link_budgets: self.link_budgets,
            link_credit_overrides: self.link_credit_overrides,
            link_credits: self.link_credits,
            bootstraps: self.bootstraps,
            registry_syncs: self.registry_syncs,
            relayed: self.relayed,
            flash_relays: self.flash_relays,
            auto_restores: self.auto_restores,
            repeats: self.repeats,
            registry_links: self.registry_links,
            peers: self.peers,
            custody: self.custody,
            clock: self.clock,
            pending: self.pending,
            aside: self.aside,
            answer_queues: self.answer_queues,
            answer_used: self.answer_used,
            emit_due: self.emit_due,
            routine_flush_due: self.routine_flush_due,
            answers_dropped: self.answers_dropped,
            verifs: self.verifs,
            reopen_blocked: self.reopen_blocked,
            verif_due: self.verif_due,
            equivocations: self.equivocations,
            reported_equivocations: self.reported_equivocations,
            merged: self.merged,
            blocks: self.blocks,
            retained: self.retained,
            clock_anomalies: self.clock_anomalies,
            guard: self.guard,
            boot_pending: self.boot_pending,
            republish_pending: self.republish_pending,
            uncommitted: self.uncommitted,
            pending_faults: self.pending_faults,
            reconciler,
            syncs: self.syncs,
            metrics: self.metrics,
        }
    }

    #[must_use]
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Fixe le budget de trame de `link`, en octets, en-tête de transport non compris. Il
    /// survit à `LinkDown` ; sans réglage, le lien suit [`EngineConfig::frame_budget`].
    pub fn set_link_frame_budget(&mut self, link: LinkId, budget: FrameBudget) {
        let old_max = self.max_link_credit(link);
        if self.budget_of(link) != budget.0 {
            self.syncs.drop_buckets(link);
        }
        self.link_budgets.insert(link, budget);
        self.syncs.drop_oversized_awaiting(link, budget.0);
        // Une réponse qui ne tient plus resterait en tête et ferait annoncer un `Tick` sans fin.
        if let Some(queue) = self.answer_queues.get_mut(&link) {
            let dropped = u64::try_from(queue.drop_oversized(budget.0)).unwrap_or(u64::MAX);
            self.answers_dropped = self.answers_dropped.saturating_add(dropped);
        }
        if let (Some(old_max), Some(new_max)) = (old_max, self.max_link_credit(link)) {
            if let Some(credit) = self.link_credits.get_mut(&link) {
                let in_flight = old_max.saturating_sub(*credit);
                *credit = new_max.saturating_sub(in_flight);
            }
        }
    }

    /// Budget de trame de `link` : celui qui lui est fixé, sinon [`EngineConfig::frame_budget`].
    #[must_use]
    pub fn link_frame_budget(&self, link: LinkId) -> FrameBudget {
        self.link_budgets
            .get(&link)
            .copied()
            .unwrap_or(self.config.frame_budget)
    }

    /// Fixe le crédit d'octets en vol de `link`, en nombre de trames du budget du lien (`None` :
    /// sans limite de crédit). Il survit à `LinkDown` ; sans réglage, le lien suit
    /// [`EngineConfig::link_credit_frames`].
    pub fn set_link_credit_frames(&mut self, link: LinkId, frames: Option<NonZeroUsize>) {
        let old_max = self.max_link_credit(link);
        self.link_credit_overrides.insert(link, frames);
        if !self.schedulers.contains_key(&link) {
            return;
        }
        match self.max_link_credit(link) {
            Some(new_max) => {
                let in_flight = old_max
                    .zip(self.link_credits.get(&link).copied())
                    .map_or(0, |(old_max, credit)| old_max.saturating_sub(credit));
                self.link_credits
                    .insert(link, new_max.saturating_sub(in_flight));
            }
            None => {
                self.link_credits.remove(&link);
            }
        }
    }

    /// Crédit d'octets en vol de `link`, en nombre de trames du budget du lien : celui qui lui
    /// est fixé, sinon [`EngineConfig::link_credit_frames`].
    #[must_use]
    pub fn link_credit_frames(&self, link: LinkId) -> Option<NonZeroUsize> {
        self.link_credit_overrides
            .get(&link)
            .copied()
            .unwrap_or(self.config.link_credit_frames)
    }

    fn max_link_credit(&self, link: LinkId) -> Option<usize> {
        self.link_credit_frames(link)
            .map(|frames| frames.get().saturating_mul(self.budget_of(link)))
    }

    fn budget_of(&self, link: LinkId) -> usize {
        self.link_frame_budget(link).0
    }

    fn widest_budget(&self) -> usize {
        self.link_budgets
            .values()
            .map(|budget| budget.0)
            .fold(self.config.frame_budget.0, usize::max)
    }

    fn can_write(&self, author: &PublicKey, entity: &EntityName, hlc: Hlc) -> bool {
        match &self.access {
            Some(policy) => policy.can_write(author, entity, hlc),
            None => self.registry.can_write(author, entity, hlc),
        }
    }

    /// Instant du prochain `Tick` utile, le plus proche de : la prochaine relance ou le prochain
    /// abandon dû ; la relance de l'empreinte de registre d'un lien ouvert qui attend celle du
    /// voisin ; l'échéance de regroupement des écritures locales `Routine` ; la prochaine échéance
    /// de réémission de garde ; l'échéance du plus ancien lot d'accusés de garde en attente ; le
    /// prochain renvoi d'une requête de réconciliation restée sans réponse ; le prochain jeton d'un
    /// message de réconciliation ou d'une demande de parents en attente ; la relance reportée d'un
    /// [`Event::LinkRestored`]. Il vaut l'instant courant
    /// quand attendent la fenêtre de `Tick` suivante : des réponses d'un lien qui a du crédit, la
    /// synchronisation de `_mx` sur un tel lien, des réémissions de garde différées ou des
    /// recalculs. Les réponses d'un lien sans crédit ne le rendent pas immédiat : elles partent
    /// quand un [`Event::LinkReady`] rend le crédit. `None` quand rien n'attend.
    ///
    /// Quand des trames reçues, ou des trames à rouvrir, attendent une vérification
    /// ([`AdmissionConfig::verif_budget`]), l'instant annoncé pour elles est celui du prochain
    /// jeton de la part de leur lien ; il n'est immédiat que si cette part en contient déjà un. Il
    /// suppose que l'hôte fait avancer le temps monotone autant que le temps Unix. `LinkDown` ne le
    /// recalcule pas : il peut rester plus tardif que nécessaire jusqu'au prochain événement daté.
    ///
    /// L'instant est dans l'horloge murale **brute** de l'hôte, telle qu'il l'a lue au dernier
    /// événement daté (`LinkDown` ne l'est pas) : pendant un *holdover*, le moteur date en temps
    /// dérivé du monotone, et l'échéance est rendue décalée de l'écart entre les deux. Hors
    /// *holdover* la valeur est celle du temps physique, inchangée. Un instant immédiat reste
    /// échu et jamais négatif. Si l'horloge murale saute ou dérive ensuite, la valeur n'en sait
    /// rien : le prochain événement daté la recalcule.
    #[must_use]
    pub fn next_deadline(&self) -> Option<UnixMillis> {
        self.physical_deadline()
            .map(|deadline| self.guard.to_wall(deadline))
    }

    fn physical_deadline(&self) -> Option<UnixMillis> {
        let mut deadline = [
            self.pending.next_deadline(),
            self.verif_due,
            self.emit_due,
            self.routine_flush_due,
            self.custody.next_retransmit_deadline(),
            self.custody.deferred_deadline(),
            self.custody.next_ack_deadline(),
            self.syncs.next_resend(),
            self.syncs.next_work(),
            self.next_repeat(),
            self.next_paced_send(),
        ]
        .into_iter()
        .flatten()
        .min();
        for bootstrap in self.bootstraps.values() {
            let at = bootstrap.next_deadline();
            deadline = Some(deadline.map_or(at, |current| UnixMillis(current.0.min(at.0))));
        }
        for at in self
            .registry_links
            .values()
            .filter_map(RegistryLink::restore_due)
        {
            deadline = Some(deadline.map_or(at, |current| UnixMillis(current.0.min(at.0))));
        }
        deadline
    }

    /// Échéance de la prochaine opération d'un envoi cadencé du registre, en temps physique.
    fn next_paced_send(&self) -> Option<UnixMillis> {
        let due = self
            .registry_syncs
            .values()
            .filter_map(RegistrySync::due)
            .min()?;
        let wait = due.0.saturating_sub(self.guard.monotonic().0);
        Some(UnixMillis(
            self.guard.last_physical().0.saturating_add(wait),
        ))
    }

    /// Entrées abandonnées faute de réponse après toutes les relances, depuis la création,
    /// dans les deux tampons d'attente.
    #[must_use]
    pub fn abandoned(&self) -> u64 {
        self.pending.abandoned()
    }

    /// Entrées évincées d'un tampon d'attente plein, depuis la création, dans les deux
    /// tampons ; distinct de [`Engine::abandoned`].
    #[must_use]
    pub fn evicted(&self) -> u64 {
        self.pending.evicted()
    }

    /// Réponses à des demandes de parents écartées, depuis la création : faute de place dans la
    /// file d'un lien, ou parce que le budget de trame du lien a baissé sous leur taille.
    #[must_use]
    pub fn answers_dropped(&self) -> u64 {
        self.answers_dropped
    }

    /// Entités marquées inactives dans le dictionnaire de noms sur `Tick`, depuis la création.
    #[must_use]
    pub fn deactivated(&self) -> u64 {
        self.names.deactivated()
    }

    /// Nombre d'entités dont l'état fusionné est en mémoire ; au plus
    /// [`EngineConfig::state_cache_capacity`] quand elle est fixée.
    #[must_use]
    pub fn cached_states(&self) -> usize {
        self.merged.len()
    }

    /// Entités dont l'état attend d'être recalculé après une révocation ou un retrait ACL, voir
    /// [`EngineConfig::max_recalc_per_tick`]. Le compte n'est qu'une indication : quand l'auteur
    /// révoqué écrit d'avant son horizon pendant le parcours, il peut tomber à 0, et
    /// [`Engine::next_deadline`] ne plus l'annoncer, alors qu'une `obs` révoquée reste à
    /// recalculer ; les `Tick` suivants l'achèvent, au rythme du budget.
    #[must_use]
    pub fn awaiting_recalc(&self) -> usize {
        self.merged.awaiting_len()
    }

    /// Équivoques prouvées pour `author`, une par entité, depuis la création (hors opérations
    /// de registre sous `_mx`).
    #[must_use]
    pub fn equivocations(&self, author: &PublicKey) -> u64 {
        self.equivocations.get(author).copied().unwrap_or(0)
    }

    /// Fois où l'HLC d'une opération de `author` a dépassé le plafond de tirage, depuis la
    /// création, pour les opérations insérées.
    #[must_use]
    pub fn clock_anomalies(&self, author: &PublicKey) -> u64 {
        self.clock_anomalies.get(author).copied().unwrap_or(0)
    }

    /// Vrai si `op` est sécurisée : `k` gardiens distincts de l'auteur l'ont accusée.
    #[must_use]
    pub fn is_secured(&self, op: &OpId) -> bool {
        self.custody.is_secured(op)
    }

    /// Vrai s'il reste moins de `k` gardiens valides pour atteindre le facteur de garde.
    #[must_use]
    pub fn is_k_unreachable(&self) -> bool {
        self.custody.is_k_unreachable()
    }

    /// Instantané des compteurs du nœud : octets et trames comptés à l'émission
    /// effective de chaque `Action::Send`, appels `verify_strict` et signatures réellement faits,
    /// rejets par motif, réémissions de garde et de demandes de parents, et les niveaux et
    /// compteurs déjà exposés par le moteur. Ni horloge ni export.
    #[must_use]
    pub fn metrics(&self) -> Snapshot {
        let mut levels = Levels::default();
        levels.awaiting_parents = wide(self.pending.awaiting_len());
        levels.awaiting_references = wide(self.pending.unverified_len());
        levels.deferred_frames = wide(self.pending.deferred_len());
        levels.cached_states = wide(self.merged.len());
        levels.awaiting_recalc = wide(self.merged.awaiting_len());
        levels.abandoned = self.pending.abandoned();
        levels.evicted = self.pending.evicted();
        levels.answers_dropped = self.answers_dropped;
        levels.deactivated = self.names.deactivated();
        levels.flash_repeats_capped = self.flash_repeats_capped();
        self.metrics.snapshot(levels)
    }

    /// Rend durable ce que les événements traités ont changé au journal ([`Store::commit`]).
    ///
    /// `Ok` ne dit pas que quoi que ce soit survit au processus avec un journal en mémoire.
    ///
    /// # Errors
    ///
    /// [`StoreError`] si le stockage échoue : jetez les actions rendues depuis la dernière
    /// validation réussie et arrêtez le nœud.
    pub fn commit(&mut self) -> Result<(), StoreError> {
        self.store.commit()?;
        self.uncommitted = Uncommitted::Nothing;
        Ok(())
    }

    /// Ce qui attend [`Engine::commit`], même après un événement en erreur, qui peut toutefois ne
    /// pas compter ses retraits d'`obs`. Le moteur ne valide pas de lui-même.
    #[must_use]
    pub fn uncommitted(&self) -> Uncommitted {
        self.uncommitted
    }

    fn note_uncommitted(&mut self, change: Uncommitted) {
        self.uncommitted = self.uncommitted.max(change);
    }

    /// Traite un événement.
    ///
    /// Un hôte qui emploie le moteur sans la façade `matrix` appelle [`Engine::commit`] après
    /// chaque `handle`, erreur comprise, avant d'envoyer, de publier ou de tenir pour durable quoi
    /// que ce soit : `handle` ne valide jamais le journal. [`Engine::uncommitted`] dit ce qui
    /// attend.
    ///
    /// La première sortie réussie commence, après les défauts d'horloge, par un
    /// [`Action::Publish`] pour chaque entité qui a une valeur dans le journal avant
    /// l'événement, avant ce que celui-ci produit. Rien ne l'annonce à
    /// [`Engine::next_deadline`] : un hôte envoie un premier événement au démarrage. Une `obs`
    /// appliquée sans être stockée ([`Ingestion::AppliedNotStored`]) n'est pas rendue, ni, sans
    /// erreur, une entité dont un contenu est illisible.
    ///
    /// # Errors
    ///
    /// [`EngineError`] pour une écriture locale impossible, une ouverture de lien dont la trame
    /// d'empreinte dépasse le budget, une panne du stockage ou un encodage de trame impossible.
    /// Une trame reçue refusée n'est pas une erreur : c'est [`Ingestion::Refused`].
    ///
    /// Un défaut d'horloge constaté sur un événement qui échoue n'est pas perdu : il est rendu en
    /// tête des actions de la prochaine sortie réussie, une seule fois. Le moteur en retient
    /// [`MAX_PENDING_CLOCK_FAULTS`] au plus ; au-delà, les plus anciens sont oubliés.
    pub fn handle(&mut self, event: Event) -> Result<Output, EngineError> {
        let handled = self.handle_event(event);
        self.retained.end_event();
        handled
    }

    fn handle_event(&mut self, event: Event) -> Result<Output, EngineError> {
        // Une sortie en erreur, ou un `Tick` qui vide déjà tous les liens, a pu en laisser.
        self.relayed.clear();
        self.complete_boot()?;
        let (event, fault) = self.guard_clock(event);
        self.rebase();
        if let Some(fault) = fault {
            if self.pending_faults.len() >= MAX_PENDING_CLOCK_FAULTS {
                self.pending_faults.remove(0);
            }
            self.pending_faults.push(fault);
        }
        let now = event.dated_at();
        if let Some(now) = now {
            self.refill_verifs(now.monotonic);
            self.syncs.refill(now.monotonic);
        }
        // Reprend un retrait en échec avant que l'événement n'écrive : une `obs` écartée encore au
        // journal ferait écarter une plus ancienne.
        self.remove_withdrawn()?;
        // Le démarrage, et ce qu'une erreur a laissé à annoncer.
        self.report_blocked()?;
        // Avant que l'événement ne change le journal ou le registre.
        let republished = self.republication()?;
        let dispatched = self.dispatch(event);
        // Après tous les parcours de l'événement. Une erreur laisse les noms notés : l'événement
        // suivant la rend avant tout traitement, alors que la rendre ici perdrait les actions.
        let _ = self.remove_withdrawn();
        // De même : les entités non lues restent notées.
        let _ = self.report_blocked();
        // Aussi après une erreur : ce qui reste en file garde une échéance à venir.
        if let Some(now) = now {
            self.arm_verifs(now.unix);
            self.arm_sync(now.unix);
        }
        let mut output = dispatched?;
        // Une sortie en erreur n'a rien rendu : l'événement suivant relit tout.
        self.republish_pending = false;
        output.actions.splice(0..0, republished);
        output.actions.extend(self.blocks.take_notices());
        self.record_output(&output);
        let due = core::mem::take(&mut self.pending_faults);
        output
            .actions
            .splice(0..0, due.into_iter().map(Action::ClockFault));
        Ok(output)
    }

    fn republication(&self) -> Result<Vec<Action>, EngineError> {
        if !self.republish_pending {
            return Ok(Vec::new());
        }
        journal_publications(&self.store, &self.registry, self.access.as_deref())
    }

    /// Enlève du journal les `obs` que les recalculs ont trouvées écartées par une révocation, et
    /// relance alors la réconciliation : une `obs` plus ancienne d'un voisin peut être reprise.
    fn remove_withdrawn(&mut self) -> Result<(), EngineError> {
        if self.merged.has_withdrawn() {
            self.syncs.restart(self.config.sync_period);
            if self
                .merged
                .remove_withdrawn(&mut self.store, &self.registry)?
            {
                self.note_uncommitted(Uncommitted::Obs);
            }
        }
        Ok(())
    }

    /// Amorce l'horloge locale à `max(date de construction, plus grand HLC des opérations de ce
    /// signataire)`, jamais au maximum du journal entier, puis achève les retraits d'`obs` qu'un
    /// arrêt a laissés. Une panne du stockage est rendue à chaque événement jusqu'à ce que tout
    /// réussisse.
    fn complete_boot(&mut self) -> Result<(), EngineError> {
        if !self.boot_pending {
            return Ok(());
        }
        let local = self.store.max_local_hlc(&self.signer.public_key())?;
        self.clock = self.clock.max(local.unwrap_or_default());
        self.guard.set_floor(self.clock);
        // Après la lecture de l'horloge : une `obs` de ce signataire peut être enlevée.
        self.withdraw_at_boot()?;
        self.boot_pending = false;
        Ok(())
    }

    /// Enlève les `obs` des clés que le registre tient pour révoquées, et de celles qu'un
    /// administrateur révoqué avait enrôlées. Le travail grandit avec le nombre de leurs entités.
    fn withdraw_at_boot(&mut self) -> Result<(), EngineError> {
        let mut authors = BTreeSet::new();
        for (key, _) in self.registry.revocations() {
            authors.insert(key);
            authors.extend(self.registry.enrolment_targets(&key));
        }
        for author in &authors {
            self.check_authored(author)?;
            if withdraw_authored(&mut self.store, &self.registry, author)? {
                self.note_uncommitted(Uncommitted::Obs);
            }
        }
        Ok(())
    }

    fn guard_clock(&mut self, event: Event) -> (Event, Option<ClockFault>) {
        match event {
            Event::LocalWrite { write, now } => {
                let fault = self.guard.event(now.unix, now.monotonic);
                (
                    Event::LocalWrite {
                        write,
                        now: self.dated(now),
                    },
                    fault,
                )
            }
            Event::FrameReceived {
                from,
                peer,
                frame,
                now,
            } => {
                let fault = self.guard.event(now.unix, now.monotonic);
                (
                    Event::FrameReceived {
                        from,
                        peer,
                        frame,
                        now: self.dated(now),
                    },
                    fault,
                )
            }
            Event::Tick { now } => {
                let fault = self.guard.tick(now.unix, now.monotonic, self.clock);
                (
                    Event::Tick {
                        now: self.dated(now),
                    },
                    fault,
                )
            }
            Event::LinkUp { link, now } => {
                let fault = self.guard.event(now.unix, now.monotonic);
                (
                    Event::LinkUp {
                        link,
                        now: self.dated(now),
                    },
                    fault,
                )
            }
            Event::LinkReady { link, bytes, now } => {
                let fault = self.guard.event(now.unix, now.monotonic);
                (
                    Event::LinkReady {
                        link,
                        bytes,
                        now: self.dated(now),
                    },
                    fault,
                )
            }
            Event::LinkRestored { link, now } => {
                let fault = self.guard.event(now.unix, now.monotonic);
                (
                    Event::LinkRestored {
                        link,
                        now: self.dated(now),
                    },
                    fault,
                )
            }
            down @ Event::LinkDown { .. } => (down, None),
        }
    }

    /// Déplace chaque échéance armée de l'écart que la dernière correction de l'horloge a
    /// introduit dans le temps physique : elle reste au même temps monotone. Les
    /// HLC ne sont jamais déplacés, ni les délais ; un instant immédiat (`0`) reste immédiat.
    fn rebase(&mut self) {
        let shift = self.guard.take_shift();
        if shift == 0 {
            return;
        }
        self.pending.shift(shift);
        self.verif_due = self.verif_due.map(|due| shifted(due, shift));
        self.emit_due = self.emit_due.map(|due| shifted(due, shift));
        self.routine_flush_due = self.routine_flush_due.map(|due| shifted(due, shift));
        for bootstrap in self.bootstraps.values_mut() {
            bootstrap.shift(shift);
        }
        self.custody.shift(shift);
        for state in self.registry_links.values_mut() {
            state.shift(shift);
        }
        self.syncs.shift(shift);
        self.names.shift(shift);
    }

    fn dated(&self, at: HostTime) -> HostTime {
        HostTime::new(self.guard.physical(at.unix), at.monotonic)
    }

    /// Vrai tant que le moteur dérive le temps physique du temps monotone parce que l'horloge
    /// murale a sauté ou démarré sous son plancher.
    #[must_use]
    pub fn in_holdover(&self) -> bool {
        self.guard.in_holdover()
    }

    /// L'hôte confirme le temps Unix de `now` (après NTP ou GPS), lu en même temps que le temps
    /// monotone : le *holdover* prend fin et les preuves retenues sont oubliées. Vaut aussi quand
    /// ce temps précède l'HLC local : l'HLC reste monotone, seul le temps physique est corrigé.
    pub fn confirm_wall_clock(&mut self, now: HostTime) {
        self.guard.confirm(now.unix, now.monotonic);
        self.rebase();
    }

    /// Preuves de pairs retenues par le garde-fou d'horloge, tous sens confondus.
    #[must_use]
    pub fn clock_evidence_len(&self) -> usize {
        self.guard.evidence_len()
    }

    /// Point de passage unique de tout ce que le moteur émet : toute `Action::Send` sort par
    /// `handle`, c'est donc ici, et non à la mise en file, que les octets sont comptés.
    fn record_output(&mut self, output: &Output) {
        for action in &output.actions {
            if let Action::Send { to, frame } = action {
                let split = split_frame(frame, &self.names);
                self.metrics
                    .record_sent(LinkKey(to.0), frame.bytes.len(), &split);
            }
        }
        for ingestion in &output.ingestions {
            if let Ingestion::Refused(refusal) = ingestion {
                self.metrics.record_rejection(reject_reason(refusal));
            }
        }
    }

    // Mesuré sur un prototype : sans l'attribut, le pic de pile monte de 2 744 o.
    #[inline(never)]
    fn dispatch(&mut self, event: Event) -> Result<Output, EngineError> {
        match event {
            Event::LocalWrite { write, now } => {
                self.custody.sync_guardian_expiries(now.unix);
                let output = self.local_write(write, now.unix)?;
                self.custody.sync_guardian_expiries(now.unix);
                Ok(output)
            }
            Event::FrameReceived {
                from,
                peer,
                frame,
                now,
            } => {
                self.peers.insert(from, peer);
                self.custody.sync_guardian_expiries(now.unix);
                let first = self.pending.deferred_len() == 0;
                let output = self.receive(from, &frame, now.unix, Progress::default(), first)?;
                self.custody.sync_guardian_expiries(now.unix);
                Ok(output)
            }
            Event::Tick { now } => {
                self.custody.sync_guardian_expiries(now.unix);
                // `tick` reste l'appel terminal, avec ces seuls arguments : sinon le cadre de
                // `dispatch` reste sur la pile pendant tout le `Tick`.
                self.tick(now.unix)
            }
            Event::LinkUp { link, now } => {
                self.custody.sync_guardian_expiries(now.unix);
                self.bring_up(link, now.unix)
            }
            Event::LinkRestored { link, now } => {
                self.custody.sync_guardian_expiries(now.unix);
                let mut output = Output::default();
                self.restore_link(link, now, true, &mut output)?;
                Ok(output)
            }
            Event::LinkReady { link, bytes, now } => {
                self.custody.sync_guardian_expiries(now.unix);
                Ok(self.on_link_ready(link, bytes.0, now.unix))
            }
            Event::LinkDown { link } => {
                self.metrics.close_link(LinkKey(link.0));
                self.schedulers.remove(&link);
                if let Some(bucket) = self.verifs.as_mut() {
                    bucket.leave(Some(link));
                }
                self.link_credits.remove(&link);
                self.repeats.forget(link, false);
                self.syncs.forget(link);
                self.close_sessions_if_gone(link);
                self.bootstraps.remove(&link);
                self.registry_syncs.remove(&link);
                self.registry_links.remove(&link);
                self.answer_queues.remove(&link);
                self.answer_used.remove(&link);
                self.custody.drop_deferred_for_link(link);
                self.custody.drop_pending_acks_for_link(link);
                if !self.has_immediate_work() {
                    self.emit_due = None;
                }
                if self
                    .schedulers
                    .keys()
                    .all(|open| self.bootstraps.contains_key(open))
                {
                    self.routine_flush_due = None;
                }
                Ok(Output::default())
            }
        }
    }

    fn bring_up(&mut self, link: LinkId, now: UnixMillis) -> Result<Output, EngineError> {
        let frame =
            encode_registry_fingerprint_frame(&self.registry.fingerprint(), self.budget_of(link))?;
        self.metrics.open_link(LinkKey(link.0));
        self.schedulers.insert(link, self.scheduler.clone());
        if let Some(bucket) = self.verifs.as_mut() {
            bucket.join(Some(link));
        }
        match self.max_link_credit(link) {
            Some(max) => {
                self.link_credits.insert(link, max);
            }
            None => {
                self.link_credits.remove(&link);
            }
        }
        self.repeats.forget(link, false);
        self.syncs.forget(link);
        self.bootstraps.insert(
            link,
            LinkBootstrap::new(
                self.config.parents_retry_limit,
                self.config.parents_retry_delay,
                now,
            ),
        );
        self.registry_syncs.remove(&link);
        self.registry_links
            .insert(link, RegistryLink::new(now, self.guard.monotonic()));
        self.answer_queues.remove(&link);
        self.answer_used.remove(&link);
        self.custody.drop_deferred_for_link(link);
        self.custody.drop_pending_acks_for_link(link);
        if self
            .schedulers
            .keys()
            .all(|open| self.bootstraps.contains_key(open))
        {
            self.routine_flush_due = None;
        }
        if let Some(neighbor) = self.peers.get(&link).copied() {
            self.custody.on_link_up(&neighbor, Millis(now.0));
        }
        let mut actions = Vec::new();
        self.emit_control_frame(link, frame, &mut actions);
        Ok(Output {
            actions,
            ingestions: Vec::new(),
        })
    }

    fn emit_control_frame(&mut self, link: LinkId, frame: Frame, actions: &mut Vec<Action>) {
        if self.max_link_credit(link).is_some() {
            if let Some(credit) = self.link_credits.get_mut(&link) {
                *credit = credit.saturating_sub(frame.bytes.len());
            }
        }
        actions.push(Action::Send { to: link, frame });
    }

    fn release_bootstrap(&mut self, link: LinkId, sync_registry: bool) -> Result<(), EngineError> {
        let Some(bootstrap) = self.bootstraps.remove(&link) else {
            return Ok(());
        };
        let held_ids = mx_core::ordered::set(bootstrap.held_operation_ids());
        let held = bootstrap.into_held();
        if sync_registry {
            self.start_registry_sync(link, held_ids, held)?;
        } else {
            self.enqueue_held(link, held, false);
        }
        Ok(())
    }

    fn enqueue_held(&mut self, link: LinkId, held: Vec<HeldItem>, registry_first: bool) {
        if registry_first {
            let (registry, rest): (Vec<_>, Vec<_>) = held.into_iter().partition(|held| {
                matches!(
                    &held.item,
                    Outgoing::Operation { meta, .. } if meta.entity.cell() == RESERVED_CELL
                )
            });
            for held in registry.into_iter().chain(rest) {
                self.enqueue_direct(link, held.item, &held.parents);
            }
        } else {
            for held in held {
                self.enqueue_direct(link, held.item, &held.parents);
            }
        }
    }

    fn start_registry_sync(
        &mut self,
        link: LinkId,
        skip: BTreeSet<OpId>,
        held: Vec<HeldItem>,
    ) -> Result<(), EngineError> {
        let admins: Vec<PublicKey> = self.registry.anchor().collect();
        let paced = self
            .registry_links
            .get(&link)
            .is_some_and(RegistryLink::repeats_resend);
        let mut sync = RegistrySync::new(admins, skip, held, paced);
        if self.step_registry_sync(link, &mut sync)? {
            self.enqueue_held(link, sync.into_held(), true);
        } else {
            self.registry_syncs.insert(link, sync);
        }
        Ok(())
    }

    fn pump_registry_syncs(&mut self) -> Result<(), EngineError> {
        let links: Vec<LinkId> = self.registry_syncs.keys().copied().collect();
        for link in links {
            let Some(mut sync) = self.registry_syncs.remove(&link) else {
                continue;
            };
            if self.step_registry_sync(link, &mut sync)? {
                self.enqueue_held(link, sync.into_held(), true);
            } else {
                self.registry_syncs.insert(link, sync);
            }
        }
        Ok(())
    }

    fn step_registry_sync(
        &mut self,
        link: LinkId,
        sync: &mut RegistrySync,
    ) -> Result<bool, EngineError> {
        const ENTITY_PAGE: usize = 16;
        if !sync.start_step(self.guard.monotonic()) {
            return Ok(false);
        }
        let limit = self.config.parents_answer_capacity.get();
        let mut enqueued = 0_usize;

        while let Some(&admin) = sync.admins.get(sync.admin_index) {
            if let Some(entity) = sync.current_entity.clone() {
                if !self.enqueue_registry_entity(
                    link,
                    admin,
                    &entity,
                    sync,
                    limit,
                    &mut enqueued,
                )? {
                    return Ok(false);
                }
                sync.after_entity = Some(entity);
                sync.current_entity = None;
                sync.after_op = None;
            }
            let page = self.store.entities_by_author_page(
                &admin,
                sync.after_entity.as_ref(),
                ENTITY_PAGE,
            )?;
            if page.is_empty() {
                sync.admin_index = sync.admin_index.saturating_add(1);
                sync.after_entity = None;
                continue;
            }
            for entity in page {
                if entity.cell() != RESERVED_CELL {
                    sync.after_entity = Some(entity);
                    continue;
                }
                sync.current_entity = Some(entity.clone());
                sync.after_op = None;
                if !self.enqueue_registry_entity(
                    link,
                    admin,
                    &entity,
                    sync,
                    limit,
                    &mut enqueued,
                )? {
                    return Ok(false);
                }
                sync.after_entity = Some(entity);
                sync.current_entity = None;
                sync.after_op = None;
            }
        }
        Ok(true)
    }

    fn enqueue_registry_entity(
        &mut self,
        link: LinkId,
        admin: PublicKey,
        entity: &EntityName,
        sync: &mut RegistrySync,
        limit: usize,
        enqueued: &mut usize,
    ) -> Result<bool, EngineError> {
        for id in self.store.entity_ops(entity)? {
            if sync.after_op.is_some_and(|after| id <= after) {
                continue;
            }
            if sync.skip.contains(&id) {
                continue;
            }
            let Some(held) = self.store.get(&id)? else {
                continue;
            };
            if held.op().author() != admin {
                continue;
            }
            let Some(body) = encode_reply_body(&held.to_envelope(), self.budget_of(link)) else {
                continue;
            };
            if *enqueued == limit || !sync.take_slot(self.guard.monotonic()) {
                return Ok(false);
            }
            if let Some(state) = self.registry_links.get_mut(&link) {
                state.note_queued(&body);
            }
            let item = Outgoing::Operation {
                meta: op_meta(&held, body.len()),
                bytes: body,
            };
            self.enqueue_direct(link, item, &[]);
            *enqueued = enqueued.saturating_add(1);
            sync.after_op = Some(id);
        }
        Ok(true)
    }

    fn tick_bootstraps(
        &mut self,
        now: UnixMillis,
        actions: &mut Vec<Action>,
    ) -> Result<(), EngineError> {
        let links: Vec<LinkId> = self.bootstraps.keys().copied().collect();
        for link in links {
            let Some(step) = self
                .bootstraps
                .get_mut(&link)
                .map(|bootstrap| bootstrap.retry_step(now))
            else {
                continue;
            };
            match step {
                RetryStep::Wait => {}
                RetryStep::Resend => {
                    let frame = encode_registry_fingerprint_frame(
                        &self.registry.fingerprint(),
                        self.budget_of(link),
                    )?;
                    self.emit_control_frame(link, frame, actions);
                }
                RetryStep::Release => self.release_bootstrap(link, true)?,
            }
        }
        Ok(())
    }

    // Garde les variables de l'écriture locale hors du cadre de pile de `dispatch`.
    #[inline(never)]
    fn local_write(&mut self, write: LocalWrite, now: UnixMillis) -> Result<Output, EngineError> {
        let mut signed = 0;
        let planned = self.plan_write(&write, now, &mut signed);
        self.metrics.record_signs(signed);
        let (mut built, last, short) = planned?;
        if write.entity.cell() != RESERVED_CELL {
            let author = self.signer.public_key();
            let hlc = last.verified.op().hlc();
            if !self.can_write(&author, &write.entity, hlc) {
                return Err(EngineError::AccessDenied {
                    author,
                    entity: write.entity.clone(),
                    hlc,
                });
            }
        }
        if is_merged(&write.entity) {
            validate_payload(&write.entity, &write.payload)?;
        }
        let registry = self.stage_registry(&last.verified)?;
        let id = last.verified.id();
        built.push(last);
        let mut actions: Vec<Action> = Vec::new();
        let merging = is_merged(&write.entity);
        let mut recalculated = None;
        if merging {
            recalculated = self.merged.load(
                &mut self.store,
                &self.registry,
                self.access.as_deref(),
                &write.entity,
            )?;
        }
        let mut inserted = Vec::new();
        let mut outgoing = Vec::with_capacity(built.len());
        for item in built {
            let hlc = item.verified.op().hlc();
            let meta = op_meta(&item.verified, item.envelope.encode().len());
            let parents = item.verified.op().parents().to_vec();
            // `_mx`, seul à ne pas être fusionné, n'est jamais retenu.
            let added = merging.then(|| item.verified.clone());
            if mx_dag::insert(&mut self.store, item.verified)?.inserted == Inserted::New {
                self.note_uncommitted(uncommitted_by(meta.class, meta.priority));
                if let Some(added) = &added {
                    self.note_inserted(added);
                }
                if meta.priority == Priority::Flash {
                    self.syncs.outdate_requests();
                }
            }
            inserted.extend(added);
            self.syncs.restart(self.config.sync_period);
            self.clock = hlc;
            if meta.class == DataClass::State {
                let from = NodeId(self.signer.public_key().0);
                self.custody.take_custody(&meta, &from, Millis(now.0));
            }
            outgoing.push(Emission {
                meta,
                envelope: item.envelope,
                parents,
            });
        }
        self.names.learn(&write.entity, now);
        if registry.is_some() {
            self.end_registry_spacing();
        }
        self.apply_registry(registry, &mut actions)?;
        for op in &inserted {
            self.merged.clear_unstored(op);
        }
        if merging {
            let update = self.merge_inserted(&write.entity, &inserted)?;
            actions.splice(0..0, update.map(Action::Publish));
        }
        actions.splice(0..0, recalculated);
        let enqueued_ready = self.enqueue_all(&outgoing, short, &mut actions);
        let mut output = Output {
            actions,
            ingestions: vec![Ingestion::Inserted(id)],
        };
        match write.priority {
            Priority::Flash | Priority::Immediate => {
                self.flush_all(now, &mut output);
            }
            Priority::Routine => {
                if enqueued_ready {
                    let due = UnixMillis(now.0.saturating_add(self.config.routine_flush_delay.0));
                    self.routine_flush_due = Some(match self.routine_flush_due {
                        Some(current) => UnixMillis(current.0.min(due.0)),
                        None => due,
                    });
                }
            }
        }
        self.refresh_emit_due(now);
        Ok(output)
    }

    fn enqueue_all(
        &mut self,
        outgoing: &[Emission],
        short: ShortNameUse,
        actions: &mut Vec<Action>,
    ) -> bool {
        let links: Vec<LinkId> = self.schedulers.keys().copied().collect();
        let mut enqueued_ready = false;
        for emission in outgoing {
            let mut bodies: BTreeMap<usize, Option<Vec<u8>>> = BTreeMap::new();
            let mut carried = false;
            for &link in &links {
                let budget = self.budget_of(link);
                let body = bodies
                    .entry(budget)
                    .or_insert_with(|| encode_link_body(&emission.envelope, short, budget).ok());
                let Some(bytes) = body.clone() else {
                    continue;
                };
                carried = true;
                self.plan_repeat(link, &emission.meta, &bytes);
                let item = operation_item(&emission.meta, bytes);
                if self.queue(link, item, &emission.parents) {
                    enqueued_ready = true;
                }
            }
            if !carried && !links.is_empty() {
                actions.push(Action::NoLinkFits(emission.meta.id));
            }
        }
        enqueued_ready
    }

    fn queue(&mut self, link: LinkId, item: Outgoing, parents: &[OpId]) -> bool {
        if self.bootstraps.contains_key(&link) {
            if let Some(bootstrap) = self.bootstraps.get_mut(&link) {
                bootstrap.hold(item, parents.to_vec());
            }
            false
        } else {
            self.enqueue_direct(link, item, parents);
            true
        }
    }

    fn enqueue_direct(&mut self, link: LinkId, item: Outgoing, parents: &[OpId]) {
        let Some(scheduler) = self.schedulers.get_mut(&link) else {
            return;
        };
        let priority = item.priority();
        for parent in parents {
            scheduler.promote(parent, priority);
        }
        scheduler.enqueue(item);
    }

    fn plan_write(
        &mut self,
        write: &LocalWrite,
        now: UnixMillis,
        signed: &mut u64,
    ) -> Result<(Vec<Built>, Built, ShortNameUse), EngineError> {
        let class = write.entity.class();
        let parents = match class {
            DataClass::Obs => Vec::new(),
            DataClass::State if write.entity.cell() == RESERVED_CELL => Vec::new(),
            DataClass::State => self.parents_to_cite(&write.entity)?,
            DataClass::Order => return Err(EngineError::UnsupportedClass(class)),
        };
        let short = self.names.short_name_use(&write.entity);
        let mut clock = self.clock;
        let mut merges = Vec::new();
        let parents = fold_heads(parents, |group| {
            clock = clock.local_write(now)?;
            let merge = self.build(&write.entity, group, clock, write.priority, Vec::new())?;
            *signed = signed.saturating_add(1);
            encode_link_body(&merge.envelope, short, self.widest_budget())?;
            let id = merge.verified.id();
            merges.push(merge);
            Ok::<_, EngineError>(id)
        })?;
        clock = clock.local_write(now)?;
        let last = self.build(
            &write.entity,
            &parents,
            clock,
            write.priority,
            write.payload.clone(),
        )?;
        *signed = signed.saturating_add(1);
        encode_link_body(&last.envelope, short, self.widest_budget())?;
        Ok((merges, last, short))
    }

    fn build(
        &self,
        entity: &EntityName,
        parents: &[OpId],
        hlc: Hlc,
        priority: Priority,
        payload: Vec<u8>,
    ) -> Result<Built, EngineError> {
        let op = Operation::new(
            entity.clone(),
            parents.to_vec(),
            hlc,
            self.signer.public_key(),
            priority,
            payload,
        )?;
        let (envelope, verified) = seal_verified(op, &self.signer)?;
        Ok(Built { verified, envelope })
    }

    fn receive(
        &mut self,
        from: LinkId,
        frame: &Frame,
        now: UnixMillis,
        progress: Progress,
        // Vrai si aucune trame en file ne précède celle-ci : file vide, ou trame qui en sort.
        first: bool,
    ) -> Result<Output, EngineError> {
        let body = match decode_frame(frame) {
            Ok(FrameBody::RegistryFingerprint(fingerprint)) => {
                let mut output = Output::default();
                self.on_registry_fingerprint(from, &fingerprint, now, &mut output.actions)?;
                self.start_sync(from, now)?;
                self.flush_link(from, now, &mut output);
                return Ok(output);
            }
            Ok(FrameBody::ParentsRequest(request)) => {
                self.on_parents_request(from, request)?;
                let mut output = Output::default();
                self.start_sync(from, now)?;
                self.flush_link(from, now, &mut output);
                return Ok(output);
            }
            Ok(FrameBody::Sync(message)) => {
                let mut output = Output::default();
                self.on_sync(from, &message, now, &mut output)?;
                self.start_sync(from, now)?;
                self.flush_link(from, now, &mut output);
                return Ok(output);
            }
            Ok(body) => body,
            Err(error) => return Ok(refused(error.into())),
        };
        // Une trame neuve ne passe pas devant celles de son lien qui attendent un jeton.
        let behind = !first && self.pending.has_deferred_from(from);
        let composite = matches!(body, FrameBody::Composite(_));
        let items = match body {
            FrameBody::Composite(items) => items,
            body => vec![body],
        };
        let mut output = Output::default();
        let mut names_learned = false;
        let mut ack_after = progress.ack_after;
        for (at, item) in items.into_iter().enumerate().skip(progress.done) {
            // Reconnue, elle ne vérifie rien : ni jeton entier ni place dans la file, sauf si un
            // accusé est à signer.
            let tried = self.may_recognise(&item, from);
            let known = if tried {
                self.take_known(&item, from, now, behind, &mut output.actions)?
            } else {
                None
            };
            let cut = if let Some(ingestion) = known {
                output.ingestions.push(ingestion);
                None
            } else if self.verifs.is_some()
                && self.costs_verification(&item)
                && (behind || self.verifs_exhausted(from))
            {
                // Un essai que ne suit aucune vérification se paie ici, sinon il serait gratuit.
                if tried {
                    self.pay_recognition(from);
                }
                Some(None)
            } else if let FrameBody::CustodyAck(ack) = item {
                self.receive_custody_ack(&ack, from, ack_after.take(), now, &mut output.actions)?
                    .map(Some)
            } else {
                let single = if composite {
                    Cow::Owned(encode_frame_body(&item, usize::MAX).map_err(EngineError::Frame)?)
                } else {
                    Cow::Borrowed(frame)
                };
                self.receive_item(item, from, &single, now, &mut output, &mut names_learned)?;
                None
            };
            let Some(ack_after) = cut else {
                continue;
            };
            let rest = Progress {
                done: at,
                ack_after,
            };
            // Personne devant : le reste garde sa place en tête.
            if first {
                self.pending.defer_first(frame.clone(), from, rest);
            } else {
                self.pending.defer(frame.clone(), from, rest);
            }
            output.ingestions.push(Ingestion::Deferred);
            if at == progress.done && ack_after.is_none() {
                return Ok(output);
            }
            break;
        }
        // Avant `settle`, dont les opérations libérées ne viennent pas d'être reçues.
        self.restore_on_return(from, now, &mut output)?;
        self.settle(now, names_learned, &mut output)?;
        self.start_sync(from, now)?;
        self.flush_link(from, now, &mut output);
        for link in core::mem::take(&mut self.relayed) {
            self.flush_link(link, now, &mut output);
        }
        Ok(output)
    }

    fn receive_item(
        &mut self,
        body: FrameBody,
        from: LinkId,
        frame: &Frame,
        now: UnixMillis,
        output: &mut Output,
        names_learned: &mut bool,
    ) -> Result<(), EngineError> {
        let body = match body {
            FrameBody::NameHint(hint) => {
                self.names.learn(hint.name(), now);
                *names_learned = true;
                return Ok(());
            }
            FrameBody::RegistryFingerprint(fingerprint) => {
                self.on_registry_fingerprint(from, &fingerprint, now, &mut output.actions)?;
                return Ok(());
            }
            FrameBody::Sync(message) => {
                self.on_sync(from, &message, now, output)?;
                return Ok(());
            }
            other => other,
        };
        if let FrameBody::ParentsRequest(request) = body {
            self.on_parents_request(from, request)?;
            return Ok(());
        }
        let opened = match self.open_body(body, from)? {
            Ok(opened) => opened,
            Err(refusal) => {
                output.ingestions.push(Ingestion::Refused(refusal));
                return Ok(());
            }
        };
        match opened {
            Opened::Ops(ops) => {
                for verified in ops {
                    let ingestion = self.ingest(verified, from, now, &mut output.actions)?;
                    output.ingestions.push(ingestion);
                }
            }
            Opened::Unresolved(missing, priority) => {
                let ingestion = self.wait_for_references(frame, missing, from, now, priority)?;
                output.ingestions.push(ingestion);
            }
        }
        Ok(())
    }

    fn receive_custody_ack(
        &mut self,
        ack: &CustodyAck,
        from: LinkId,
        after: Option<PublicKey>,
        now: UnixMillis,
        actions: &mut Vec<Action>,
    ) -> Result<Option<PublicKey>, EngineError> {
        let guardian = match self.verify_ack_guardian(ack, from, after) {
            AckCheck::Guardian(guardian) => guardian,
            AckCheck::Unknown => return Ok(None),
            AckCheck::Suspended(tried) => return Ok(Some(tried)),
        };
        for prefix in ack.prefixes() {
            for id in self.store.ops_by_prefix(*prefix)? {
                if self.custody.on_custody_ack(&id, &guardian, ack.hlc()) {
                    actions.push(Action::Secured(id));
                }
                self.observe_ack_clock(&id, &guardian, ack.hlc(), now, actions)?;
            }
        }
        Ok(None)
    }

    fn observe_ack_clock(
        &mut self,
        id: &OpId,
        guardian: &NodeId,
        ack_hlc: Hlc,
        now: UnixMillis,
        actions: &mut Vec<Action>,
    ) -> Result<(), EngineError> {
        let Some(held) = self.store.get(id)? else {
            return Ok(());
        };
        if held.op().author() != self.signer.public_key() {
            return Ok(());
        }
        let fault = self
            .guard
            .observe_ack(PublicKey(guardian.0), held.op().hlc(), ack_hlc, now);
        actions.extend(fault.map(Action::ClockFault));
        Ok(())
    }

    /// Essaie, en ordre croissant, les clés candidates après `after` ; part de `from` épuisée
    /// avant la fin, rend la dernière essayée pour reprendre au prochain jeton.
    fn verify_ack_guardian(
        &mut self,
        ack: &CustodyAck,
        from: LinkId,
        after: Option<PublicKey>,
    ) -> AckCheck {
        let mut tried = after;
        for candidate in self.registry.author_candidates(ack.guardian()) {
            if after.is_some_and(|after| candidate <= after)
                || !self.registry.is_authorized(&candidate, ack.hlc())
            {
                continue;
            }
            if let (true, Some(last)) = (self.verifs_exhausted(from), tried) {
                return AckCheck::Suspended(last);
            }
            tried = Some(candidate);
            self.spend_verif(from);
            let verdict = verify_custody_ack(&candidate, ack);
            self.metrics.record_verifies(u64::from(matches!(
                verdict,
                Ok(()) | Err(CustodyVerifyError::InvalidSignature)
            )));
            if verdict.is_ok() {
                return AckCheck::Guardian(NodeId(candidate.0));
            }
        }
        AckCheck::Unknown
    }

    fn enqueue_ack(&mut self, link: LinkId, prefixes: Vec<ParentPrefix>, priority: Priority) {
        let signed = sign_custody_ack(self.clock, prefixes, &self.signer);
        self.metrics.record_signs(1);
        let Ok(ack) = signed else {
            return;
        };
        let bytes = ack.encode();
        self.queue(link, Outgoing::CustodyAck { priority, bytes }, &[]);
    }

    fn tick(&mut self, now: UnixMillis) -> Result<Output, EngineError> {
        self.answer_used.clear();
        self.syncs.forget_cut();
        let mut output = Output::default();
        self.pump_registry_syncs()?;
        self.tick_bootstraps(now, &mut output.actions)?;
        self.handle_deferred_work(now, &mut output)?;
        self.start_sync_all(now)?;
        self.resend_due(now)?;
        let open: Vec<LinkId> = self.schedulers.keys().copied().collect();
        let due = self.pending.tick(now, &open);
        self.metrics.record_parent_retries(wide(due.len()));
        for emission in due {
            self.enqueue_request(emission);
        }
        self.names.deactivate_due(now);
        // Une trame ne repasse en file qu'une fois la part de son lien épuisée : un tour par
        // trame suffit.
        for _ in 0..self.pending.deferred_len() {
            let (verifs, open) = (&mut self.verifs, &self.schedulers);
            let Some(deferred) = self.pending.take_deferred(|link| {
                verifs
                    .as_mut()
                    .is_none_or(|bucket| bucket.ready(member_of(open, link)))
            }) else {
                break;
            };
            let received = self.receive(
                deferred.origin,
                &deferred.frame,
                now,
                deferred.progress,
                true,
            )?;
            output.actions.extend(received.actions);
            output.ingestions.extend(received.ingestions);
        }
        self.settle(now, false, &mut output)?;
        for (link, prefixes, priority) in self.custody.take_due_acks(now) {
            self.enqueue_ack(link, prefixes, priority);
        }
        if let Some(budget) = self.config.max_recalc_per_tick {
            output.actions.extend(self.merged.recompute_due(
                &self.store,
                &self.registry,
                self.access.as_deref(),
                budget.get(),
            )?);
        }
        self.retransmit(now)?;
        self.flush_all(now, &mut output);
        // Après le vidage : les données en file se servent du crédit avant que la `05` le débite.
        self.announce_registry(now, &mut output.actions);
        self.refresh_emit_due(now);
        let at = HostTime::new(now, self.guard.monotonic());
        self.restore_postponed(at, &mut output)?;
        Ok(output)
    }

    fn retransmit(&mut self, now: UnixMillis) -> Result<(), EngineError> {
        let deferred = self.custody.take_deferred_sends();
        let due = self.custody.due_ops(Millis(now.0));
        let mut postponed: Vec<DeferredSend> = Vec::new();
        let mut ids: BTreeSet<OpId> = BTreeSet::new();
        for send in &deferred {
            ids.insert(send.op);
        }
        ids.extend(due.iter().copied());
        let mut data: BTreeMap<OpId, RetransmitData> = BTreeMap::new();
        for id in ids {
            if let Some(entry) = self.retransmit_data(&id)? {
                data.insert(id, entry);
            }
        }

        let mut candidates: Vec<DeferredSend> = Vec::new();
        let mut seen: BTreeSet<(OpId, LinkId)> = BTreeSet::new();
        for send in deferred {
            if !seen.insert((send.op, send.link)) {
                continue;
            }
            let Some(entry) = data.get(&send.op) else {
                continue;
            };
            if !self.schedulers.contains_key(&send.link) {
                continue;
            }
            let Some(neighbor) = self.peers.get(&send.link) else {
                continue;
            };
            if !entry.pending.contains(neighbor) {
                continue;
            }
            // Arrêtée, elle attend ici sans consommer le budget.
            if self.custody.is_retransmit_stopped(&send.op) {
                postponed.push(send);
            } else {
                candidates.push(send);
            }
        }
        let mut fresh: Vec<OpId> = due.into_iter().filter(|id| data.contains_key(id)).collect();
        mx_core::sort::sort_by(&mut fresh, |left, right| {
            let left_priority = data
                .get(left)
                .map_or(Priority::Routine, |entry| entry.priority);
            let right_priority = data
                .get(right)
                .map_or(Priority::Routine, |entry| entry.priority);
            right_priority
                .cmp(&left_priority)
                .then_with(|| left.cmp(right))
        });
        for id in fresh {
            let Some(entry) = data.get(&id) else {
                continue;
            };
            let targets: Vec<LinkId> = self
                .schedulers
                .keys()
                .copied()
                .filter(|link| {
                    self.peers
                        .get(link)
                        .is_some_and(|neighbor| entry.pending.contains(neighbor))
                })
                .collect();
            for link in targets {
                if seen.insert((id, link)) {
                    candidates.push(DeferredSend { op: id, link });
                }
            }
        }

        let mut admitted: Vec<(DeferredSend, Vec<u8>)> = Vec::new();
        let mut remaining = self.config.custody_retransmit_budget.map(|budget| budget.0);
        let mut sent_any = false;
        for send in candidates {
            let Some(entry) = data.get(&send.op) else {
                continue;
            };
            let Ok(body) =
                encode_link_body(&entry.envelope, entry.short, self.budget_of(send.link))
            else {
                continue;
            };
            let cost = body.len();
            let fits = match remaining {
                None => true,
                Some(rest) => !sent_any || cost <= rest,
            };
            if fits {
                if let Some(rest) = remaining.as_mut() {
                    *rest = rest.saturating_sub(cost);
                }
                sent_any = true;
                admitted.push((send, body));
            } else {
                postponed.push(send);
            }
        }
        self.metrics
            .record_custody_retransmits(wide(admitted.len()));
        for (send, bytes) in admitted {
            let Some(entry) = data.get(&send.op) else {
                continue;
            };
            let item = operation_item(&entry.meta, bytes);
            self.queue(send.link, item, &[]);
        }
        self.custody.defer_sends(postponed, now);
        Ok(())
    }

    fn retransmit_data(&mut self, id: &OpId) -> Result<Option<RetransmitData>, EngineError> {
        let Some(verified) = self.relayable(id)? else {
            return Ok(None);
        };
        if verified.op().author() != self.signer.public_key() {
            return Ok(None);
        }
        let pending = self.custody.pending_guardians(id);
        if pending.is_empty() {
            return Ok(None);
        }
        let envelope = verified.to_envelope();
        let short = self.names.short_name_use(verified.op().id());
        Ok(Some(RetransmitData {
            priority: verified.op().priority(),
            meta: op_meta(&verified, envelope.encode().len()),
            envelope,
            short,
            pending,
        }))
    }

    fn enqueue_request(&mut self, emission: ParentRequestEmission) {
        self.queue(
            emission.to,
            Outgoing::ParentRequest {
                priority: emission.request.priority,
                bytes: emission.request.bytes,
            },
            &[],
        );
    }

    fn admit_answers(&mut self, link: LinkId) {
        // Sans crédit, la file d'envoi ne sort pas : voir `queue_urgent_answers`.
        if !self.schedulers.contains_key(&link) || !self.has_credit(link) {
            return;
        }
        let used = self.answer_used.get(&link).copied().unwrap_or(0);
        let remaining = self.budget_of(link).saturating_sub(used);
        let Some(queue) = self.answer_queues.get_mut(&link) else {
            return;
        };
        let (admitted, wire) = queue.admit(remaining, false);
        if admitted.is_empty() {
            return;
        }
        if let Some(scheduler) = self.schedulers.get_mut(&link) {
            for item in admitted {
                scheduler.enqueue(item);
            }
        }
        self.answer_used.insert(link, used.saturating_add(wire));
    }

    /// Verse dans la file d'envoi toutes les réponses urgentes d'un lien sans crédit, hors de la
    /// part de la fenêtre : rien n'en sort avant le retour du crédit, et elles y passent alors
    /// devant les `Routine`. Sans cela, leur tour demanderait un `Tick` immédiat.
    fn queue_urgent_answers(&mut self) {
        let urgent: Vec<LinkId> = self
            .answer_queues
            .iter()
            .filter(|(_, queue)| queue.has_urgent())
            .map(|(link, _)| *link)
            .collect();
        for link in urgent {
            if self.has_credit(link) {
                continue;
            }
            let budget = self.budget_of(link);
            let (Some(queue), Some(scheduler)) = (
                self.answer_queues.get_mut(&link),
                self.schedulers.get_mut(&link),
            ) else {
                continue;
            };
            // Chaque tour retire au moins une réponse de la file.
            loop {
                let (admitted, _) = queue.admit(budget, true);
                if admitted.is_empty() {
                    break;
                }
                for item in admitted {
                    scheduler.enqueue(item);
                }
            }
        }
    }

    fn on_link_ready(&mut self, link: LinkId, bytes: usize, now: UnixMillis) -> Output {
        if !self.schedulers.contains_key(&link) {
            return Output::default();
        }
        if let Some(max) = self.max_link_credit(link) {
            self.link_credits.update_or_insert_with(
                link,
                || max,
                |credit| *credit = credit.saturating_add(bytes).min(max),
            );
        }
        // Le crédit rendu rouvre la part des réponses sans attendre un `Tick`.
        if self.has_credit(link) {
            self.answer_used.remove(&link);
        }
        let mut output = Output::default();
        self.flush_link(link, now, &mut output);
        output
    }

    /// Vrai si `link` peut émettre une trame : sans crédit géré, ou avec au moins un budget de
    /// trame de crédit.
    fn has_credit(&self, link: LinkId) -> bool {
        self.max_link_credit(link).is_none()
            || self.link_credits.get(&link).copied().unwrap_or(0) >= self.budget_of(link)
    }

    fn drain_link(&mut self, link: LinkId, now: UnixMillis, output: &mut Output) {
        if self.bootstraps.contains_key(&link) {
            return;
        }
        self.admit_answers(link);
        let budget = self.budget_of(link);
        self.syncs.drop_oversized_awaiting(link, budget);
        let limited = self.max_link_credit(link).is_some();
        loop {
            if !self.has_credit(link) {
                break;
            }
            // `next_frame` écarte ce que le budget ne porte plus : un corps écarté n'est plus
            // en file. Une file qui ne rend rien ne contient plus aucun envoi.
            if let Some(state) = self.registry_links.get_mut(&link) {
                state.drop_oversized(now, budget);
            }
            self.release_repeat(link);
            let next = self
                .schedulers
                .get_mut(&link)
                .and_then(|scheduler| scheduler.next_frame(budget));
            let Some(frame) = next else {
                if let Some(state) = self.registry_links.get_mut(&link) {
                    state.forget_queued(now);
                }
                // L'envoi du registre en cours tient encore des corps hors de la file.
                if !self.registry_syncs.contains_key(&link) {
                    self.repeats.forget(link, true);
                }
                break;
            };
            let len = frame.bytes.len();
            if limited {
                if let Some(credit) = self.link_credits.get_mut(&link) {
                    *credit = credit.saturating_sub(len);
                }
            }
            self.on_frame_sent(link, &frame, now);
            output.actions.push(Action::Send { to: link, frame });
        }
        if let Some(state) = self.registry_links.get_mut(&link) {
            state.note_drained();
        }
    }

    /// Ne lit que le découpage de la trame : seul un message de réconciliation est reconstruit.
    fn on_frame_sent(&mut self, link: LinkId, frame: &Frame, now: UnixMillis) {
        match frame.bytes.split_first() {
            Some((&TYPE_COMPOSITE, mut rest)) => {
                // Au plus autant de tours qu'une composite porte d'éléments.
                for _ in 0..MAX_COMPOSITE_ITEMS {
                    let Ok((tag, body, remaining)) = split_composite_item(rest) else {
                        break;
                    };
                    self.on_item_sent(link, tag, body, now);
                    rest = remaining;
                }
            }
            Some((&tag, body)) => self.on_item_sent(link, tag, body, now),
            None => {}
        }
    }

    fn on_item_sent(&mut self, link: LinkId, tag: u8, body: &[u8], now: UnixMillis) {
        if tag == TYPE_SYNC {
            if let Ok(message) = sync_message(body) {
                self.syncs.on_sync_sent(link, &message, now);
            }
        } else {
            let monotonic = self.guard.monotonic();
            self.repeats.note_sent(link, monotonic, body);
            if let Some(state) = self
                .registry_links
                .get_mut(&link)
                .filter(|state| state.holds_queued())
            {
                state.note_sent(now, body);
            }
        }
    }

    fn flush_link(&mut self, link: LinkId, now: UnixMillis, output: &mut Output) {
        self.drain_link(link, now, output);
        self.refresh_emit_due(now);
    }

    fn flush_all(&mut self, now: UnixMillis, output: &mut Output) {
        let links: Vec<LinkId> = self.schedulers.keys().copied().collect();
        for &link in &links {
            self.drain_link(link, now, output);
        }
        self.routine_flush_due = None;
        self.refresh_emit_due(now);
    }

    fn has_immediate_work(&self) -> bool {
        let answers_waiting = self.answer_queues.iter().any(|(link, queue)| {
            self.schedulers.contains_key(link)
                && !self.bootstraps.contains_key(link)
                && !queue.is_empty()
                && self.has_credit(*link)
        });
        answers_waiting
            || self
                .registry_syncs
                .iter()
                .any(|(&link, sync)| sync.due().is_none() && self.has_credit(link))
            || self.merged.awaiting_len() > 0
    }

    fn refresh_emit_due(&mut self, now: UnixMillis) {
        self.queue_urgent_answers();
        self.emit_due = if self.has_immediate_work() {
            Some(now)
        } else {
            None
        };
    }

    fn verifs_exhausted(&mut self, link: LinkId) -> bool {
        let member = member_of(&self.schedulers, link);
        self.verifs
            .as_mut()
            .is_some_and(|bucket| !bucket.ready(member))
    }

    fn spend_verif(&mut self, link: LinkId) {
        let member = member_of(&self.schedulers, link);
        if let Some(bucket) = self.verifs.as_mut() {
            bucket.spend(member);
        }
    }

    /// Liens dont un travail en file attend un jeton, avec répétitions.
    fn waiting_links(&self) -> impl Iterator<Item = LinkId> + '_ {
        self.pending
            .deferred_origins()
            .chain(self.reopen_blocked.iter().copied())
    }

    /// La part des liens non ouverts ne survit pas à leur dernier travail en file.
    fn refill_verifs(&mut self, monotonic: Millis) {
        let closed_waiting = self
            .waiting_links()
            .any(|link| !self.schedulers.contains_key(&link));
        if let Some(bucket) = self.verifs.as_mut() {
            if !closed_waiting {
                bucket.leave(None);
            }
            bucket.refill(monotonic);
        }
    }

    fn arm_verifs(&mut self, now: UnixMillis) {
        let Some(mut bucket) = self.verifs.take() else {
            return;
        };
        let open = &self.schedulers;
        // Toutes les parts d'abord : chacune qui entre change l'attente des autres.
        for link in self.waiting_links() {
            bucket.join(member_of(open, link));
        }
        let wait = self
            .waiting_links()
            .map(|link| bucket.wait(member_of(open, link)))
            .min();
        self.verif_due = wait.map(|wait| UnixMillis(now.0.saturating_add(wait.0)));
        self.verifs = Some(bucket);
    }

    fn answer(&mut self, to: LinkId, request: &ParentsRequest) -> Result<(), EngineError> {
        // Pas de recalcul ici : `relayable` filtre par le registre, jamais par l'état fusionné.
        let answers = self.answers_for(to, request)?;
        let capacity = self.config.parents_answer_capacity;
        let dropped = &mut self.answers_dropped;
        self.answer_queues.update_or_insert_with(
            to,
            || AnswerQueue::new(capacity),
            |queue| {
                for item in answers {
                    if queue.push(item) == PushOutcome::Dropped {
                        *dropped = dropped.saturating_add(1);
                    }
                }
            },
        );
        Ok(())
    }

    fn answers_for(
        &mut self,
        to: LinkId,
        request: &ParentsRequest,
    ) -> Result<Vec<Outgoing>, EngineError> {
        let budget = self.budget_of(to);
        let mut answers = Vec::new();
        let mut seen = BTreeSet::new();
        for &prefix in request.prefixes() {
            for id in self.store.ops_by_prefix(prefix)? {
                if !seen.insert(id) {
                    continue;
                }
                let held = match self.relayable(&id)? {
                    Some(held) => Some(held),
                    None => self.given_back(to, &id)?,
                };
                let Some(held) = held else {
                    continue;
                };
                if let Some(body) = encode_reply_body(&held.to_envelope(), budget) {
                    answers.push(Outgoing::Operation {
                        meta: op_meta(&held, body.len()),
                        bytes: body,
                    });
                }
            }
        }
        for &short in request.names() {
            if let Some(item) = self.name_answer(short, budget)? {
                answers.push(item);
            }
        }
        Ok(answers)
    }

    fn relayable(&mut self, id: &OpId) -> Result<Option<VerifiedOp>, EngineError> {
        let Some(held) = self.store.get(id)? else {
            return Ok(None);
        };
        let op = held.op();
        let registry_op = op.id().cell() == RESERVED_CELL;
        let valid = registry_op
            || (self.registry.is_authorized(&op.author(), op.hlc())
                && self.can_write(&op.author(), op.id(), op.hlc()));
        let relayable = !self.config.leaf || op.author() == self.signer.public_key();
        Ok((valid && relayable && !self.is_blocked(&held)?).then_some(held))
    }

    fn name_answer(
        &mut self,
        short: ShortNameId,
        budget: usize,
    ) -> Result<Option<Outgoing>, EngineError> {
        let candidates = self.names.name_candidates(short);
        let [entity] = candidates.as_slice() else {
            return Ok(None);
        };
        let mut priority = None;
        for id in self.store.entity_ops(entity)? {
            if let Some(held) = self.relayable(&id)? {
                let urgency = held.op().priority();
                priority = Some(priority.map_or(urgency, |best: Priority| best.max(urgency)));
            }
        }
        let Some(priority) = priority else {
            return Ok(None);
        };
        let Ok(hint) = NameHint::new(short, entity.clone()) else {
            return Ok(None);
        };
        let Ok(bytes) = encode_name_hint_body(&hint, budget) else {
            return Ok(None);
        };
        Ok(Some(Outgoing::NameHint { priority, bytes }))
    }

    fn settle(
        &mut self,
        now: UnixMillis,
        names_learned: bool,
        output: &mut Output,
    ) -> Result<(), EngineError> {
        let inserted = output
            .ingestions
            .iter()
            .any(|ingestion| matches!(ingestion, Ingestion::Inserted(_) | Ingestion::KeptAside(_)));
        if !inserted && !names_learned && self.reopen_blocked.is_empty() {
            return Ok(());
        }
        let blocked = core::mem::take(&mut self.reopen_blocked);
        let settled = self.release_waiting(now, output);
        if settled.is_err() {
            for link in blocked {
                self.block_reopening(link);
            }
        }
        settled
    }

    fn block_reopening(&mut self, link: LinkId) {
        if !self.reopen_blocked.contains(&link) {
            self.reopen_blocked.push(link);
        }
    }

    fn release_waiting(&mut self, now: UnixMillis, output: &mut Output) -> Result<(), EngineError> {
        for _ in 0..=self.pending.unverified_len() {
            while let Some(ready) = self
                .pending
                .take_ready_op(|op| parents_present(&self.store, &self.aside, &self.registry, op))?
            {
                let ingestion = self.ingest(ready.op, ready.origin, now, &mut output.actions)?;
                let re_parked = matches!(ingestion, Ingestion::AwaitingParents { .. });
                output.ingestions.push(ingestion);
                if re_parked {
                    break;
                }
            }
            let waiting = self.pending.unverified_len();
            self.reopen_unverified(now, output)?;
            if self.pending.unverified_len() == waiting {
                break;
            }
        }
        Ok(())
    }

    fn reopen_unverified(
        &mut self,
        now: UnixMillis,
        output: &mut Output,
    ) -> Result<(), EngineError> {
        for digest in self.pending.unverified_digests() {
            let Some((frame, origin, sender)) = self.pending.unverified_entry(&digest) else {
                continue;
            };
            let decoded = decode_frame(&frame);
            if let Ok(body) = decoded.as_ref() {
                if self.verifs.is_some()
                    && self.costs_verification(body)
                    && self.verifs_exhausted(sender)
                {
                    // Sans référence, un jeton ne servirait à rien.
                    if !self.lacks_reference(body)? {
                        self.block_reopening(sender);
                    }
                    continue;
                }
            }
            let opened = match decoded {
                Ok(body) => self.open_body(body, sender)?,
                Err(error) => Err(Refusal::Frame(error)),
            };
            match opened {
                Ok(Opened::Unresolved(missing, priority)) => {
                    let request = self.missing_request(&missing, priority, origin)?;
                    self.pending.update_unverified_request(&digest, request);
                }
                Ok(Opened::Ops(ops)) => {
                    self.pending.remove_unverified(&digest);
                    for verified in ops {
                        let ingestion = self.ingest(verified, origin, now, &mut output.actions)?;
                        output.ingestions.push(ingestion);
                    }
                }
                Err(refusal) => {
                    self.pending.remove_unverified(&digest);
                    output.ingestions.push(Ingestion::Refused(refusal));
                }
            }
        }
        Ok(())
    }

    fn missing_request(
        &self,
        missing: &MissingData,
        priority: Priority,
        link: LinkId,
    ) -> Result<Option<ParentRequest>, EngineError> {
        let names: Vec<ShortNameId> = missing
            .names
            .iter()
            .copied()
            .take(MAX_REQUEST_REFS)
            .collect();
        let room = MAX_REQUEST_REFS.saturating_sub(names.len());
        let prefixes: Vec<ParentPrefix> = missing.parents.iter().copied().take(room).collect();
        match ParentsRequest::new(prefixes, names) {
            Ok(request) => Ok(Some(ParentRequest {
                bytes: encode_parents_request_body(&request, self.budget_of(link))?,
                priority,
            })),
            Err(FrameError::EmptyRequest) => Ok(None),
            Err(other) => Err(other.into()),
        }
    }

    /// Demande des parents `missing`, au plus [`MAX_REQUEST_REFS`].
    fn parents_request(
        &self,
        missing: &[OpId],
        priority: Priority,
        link: LinkId,
    ) -> Result<Option<ParentRequest>, EngineError> {
        let missing = MissingData {
            parents: missing.iter().map(OpId::prefix).collect(),
            ..MissingData::default()
        };
        self.missing_request(&missing, priority, link)
    }

    fn wait_for_references(
        &mut self,
        frame: &Frame,
        missing: MissingData,
        origin: LinkId,
        now: UnixMillis,
        priority: Priority,
    ) -> Result<Ingestion, EngineError> {
        let digest = envelope_digest(frame.bytes.get(1..).unwrap_or_default());
        let request = self.missing_request(&missing, priority, origin)?;
        if let Some(emission) = self
            .pending
            .park_frame(digest, frame.clone(), origin, request, now)
        {
            self.enqueue_request(emission);
        }
        Ok(Ingestion::AwaitingReferences { digest, missing })
    }

    fn wait_for_parents(
        &mut self,
        verified: VerifiedOp,
        missing: Vec<OpId>,
        origin: LinkId,
        now: UnixMillis,
    ) -> Result<Ingestion, EngineError> {
        let id = verified.id();
        let priority = verified.op().priority();
        if let Some(request) = self.parents_request(&missing, priority, origin)? {
            if let Some(emission) = self.pending.park_op(verified, origin, request, now) {
                self.enqueue_request(emission);
            }
        }
        Ok(Ingestion::AwaitingParents { id, missing })
    }

    fn open_body(
        &mut self,
        body: FrameBody,
        from: LinkId,
    ) -> Result<Result<Opened, Refusal>, EngineError> {
        let priority = frame_priority(&body);
        if let Some(author) = self.awaited_author(&body) {
            let missing = MissingData {
                authors: vec![author_fingerprint(&author)],
                ..MissingData::default()
            };
            return Ok(Ok(Opened::Unresolved(missing, priority)));
        }
        let wire = match body {
            FrameBody::Envelope(envelope) => WireEnvelope::Canonical(envelope),
            FrameBody::CompressedUnit(unit) => WireEnvelope::CompressedUnit(unit),
            FrameBody::CompressedBatch(batch) => WireEnvelope::CompressedBatch(batch),
            FrameBody::CompressedProof(proof) => WireEnvelope::CompressedProof(proof),
            FrameBody::ParentsRequest(_) => return Ok(Ok(Opened::Ops(Vec::new()))),
            FrameBody::CustodyAck(_) => return Ok(Ok(Opened::Ops(Vec::new()))),
            FrameBody::NameHint(_) => return Ok(Ok(Opened::Ops(Vec::new()))),
            FrameBody::RegistryFingerprint(_) => return Ok(Ok(Opened::Ops(Vec::new()))),
            FrameBody::Sync(_) => return Ok(Ok(Opened::Ops(Vec::new()))),
            FrameBody::Composite(_) => {
                return Ok(Err(Refusal::Frame(FrameError::NestedComposite)));
            }
        };
        let resolver = EngineResolver::new(&self.names, &self.registry, &self.store, &self.aside);
        let opened = open_wire_limited(
            wire,
            &resolver,
            self.config.admission.max_resolution_tries.get(),
        )?;
        self.metrics.record_verifies(verify_calls(&opened));
        if !matches!(opened, WireOpened::Unresolved(_)) {
            self.spend_verif(from);
        }
        match opened {
            WireOpened::Verified(ops) => Ok(Ok(Opened::Ops(ops))),
            WireOpened::Unresolved(missing) => Ok(Ok(Opened::Unresolved(missing, priority))),
            WireOpened::Refused(error) => Ok(Err(error.into())),
        }
    }

    /// Auteur d'une enveloppe canonique qui attend son enrôlement avant toute vérification : un
    /// seul auteur, inconnu du registre, et au moins une opération hors de la cellule réservée.
    /// Un lot à plusieurs auteurs n'en a pas : son ouverture le refuse sans vérifier. Une forme
    /// compressée non plus : sa résolution ne propose que des clés du registre.
    fn awaited_author(&self, body: &FrameBody) -> Option<PublicKey> {
        let FrameBody::Envelope(envelope) = body else {
            return None;
        };
        let ops = match envelope {
            Envelope::Unit { op, .. } | Envelope::BatchProof { op, .. } => {
                core::slice::from_ref(op)
            }
            Envelope::Batch { ops, .. } => ops,
        };
        let author = ops.first()?.author();
        let held = !self.registry.knows_author(&author)
            && ops.iter().all(|op| op.author() == author)
            && ops.iter().any(|op| op.id().cell() != RESERVED_CELL);
        held.then_some(author)
    }

    /// Vrai pour un élément dont le traitement peut vérifier une signature : il attend le `Tick`
    /// suivant quand le budget est épuisé.
    fn costs_verification(&self, item: &FrameBody) -> bool {
        match item {
            FrameBody::Envelope(_) => self.awaited_author(item).is_none(),
            FrameBody::CompressedUnit(_)
            | FrameBody::CompressedBatch(_)
            | FrameBody::CompressedProof(_)
            | FrameBody::CustodyAck(_) => true,
            FrameBody::ParentsRequest(_)
            | FrameBody::NameHint(_)
            | FrameBody::RegistryFingerprint(_)
            | FrameBody::Sync(_)
            | FrameBody::Composite(_) => false,
        }
    }

    /// Vrai si une forme compressée cite un auteur, un nom ou un parent sans candidat : l'ouvrir
    /// ne vérifierait rien. Dans un lot, seuls les parents de la première entrée sont jugés, ceux
    /// des suivantes pouvant désigner une entrée antérieure.
    fn lacks_reference(&self, body: &FrameBody) -> Result<bool, StoreError> {
        let (first, rest) = match body {
            FrameBody::CompressedUnit(unit) => {
                ((unit.author(), unit.name(), unit.parents()), [].as_slice())
            }
            FrameBody::CompressedProof(proof) => {
                let entry = proof.entry();
                (
                    (entry.author(), entry.name(), entry.parents()),
                    [].as_slice(),
                )
            }
            FrameBody::CompressedBatch(batch) => {
                let Some((entry, rest)) = batch.entries().split_first() else {
                    return Ok(false);
                };
                ((entry.author(), entry.name(), entry.parents()), rest)
            }
            _ => return Ok(false),
        };
        let (author, name, parents) = first;
        let unnamed = |name: &NameRef| matches!(name, NameRef::Short(short) if self.names.name_candidates(*short).is_empty());
        if self.registry.author_candidates(author).is_empty()
            || unnamed(name)
            || rest.iter().any(|entry| unnamed(entry.name()))
        {
            return Ok(true);
        }
        for prefix in parents {
            let mut candidates = self.store.ops_by_prefix(*prefix)?;
            self.aside.matching(*prefix, &mut candidates);
            if candidates.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn ingest(
        &mut self,
        verified: VerifiedOp,
        origin: LinkId,
        now: UnixMillis,
        actions: &mut Vec<Action>,
    ) -> Result<Ingestion, EngineError> {
        self.observe_peer_clock(&verified, now, actions);
        let Admitted {
            clock,
            beyond_pull_cap,
            registry,
        } = match self.admit(&verified, now) {
            Ok(admitted) => admitted,
            Err(refusal) => return self.keep_aside(verified, refusal, origin),
        };
        let id = verified.id();
        let entity = verified.op().id().clone();
        let author = verified.op().author();
        let class = verified.op().class();
        let priority = verified.op().priority();
        // `extends_heads` : `verified` a des parents, tous des têtes, et aucune opération tenue n'en
        // partage alors un. `cut_parent` : le contrôle des parents en trouve un retiré.
        let mut to_store = Vec::new();
        let (extends_heads, cut_parent) = if class == DataClass::State
            && entity.cell() != RESERVED_CELL
            && self.store.get(&id)?.is_none()
        {
            match self.check_parents(&verified)? {
                ParentCheck::Missing(missing) => {
                    return self.wait_for_parents(verified, missing, origin, now);
                }
                ParentCheck::Foreign(parent) => {
                    return Ok(Ingestion::Refused(Refusal::ForeignParent {
                        parent,
                        entity,
                    }));
                }
                ParentCheck::TooManyCut => {
                    return Ok(Ingestion::Refused(Refusal::TooManyCutParents { id }));
                }
                ParentCheck::Held { cut_parent, aside } => {
                    let HeadsAfter {
                        authored: heads,
                        extends_heads,
                    } = self.heads_after_insertion(&verified, &aside)?;
                    let max = self.config.max_heads_per_author;
                    if heads > max.get() {
                        if !extends_heads {
                            self.note_equivocation(&verified, &entity, author, actions)?;
                        }
                        return Ok(Ingestion::Refused(Refusal::TooManyHeads {
                            author,
                            entity,
                            heads,
                            max,
                        }));
                    }
                    to_store = aside;
                    (extends_heads, cut_parent)
                }
            }
        } else {
            (false, false)
        };
        let merging = is_merged(&entity);
        if merging {
            actions.extend(self.merged.load(
                &mut self.store,
                &self.registry,
                self.access.as_deref(),
                &entity,
            )?);
        }
        // Fusion et relais prennent cette copie : relire le journal après l'insertion pourrait
        // échouer et jeter la sortie, alors qu'une nouvelle réception ne publierait plus rien.
        let copy = verified.clone();
        let custody_meta = (verified.op().class() == DataClass::State).then(|| {
            let encoded_len = verified.to_envelope().encode().len();
            op_meta(&verified, encoded_len)
        });
        // Plus rien ne refuse `verified` : les retirées qui la portent entrent avant elle.
        self.store_cut(to_store)?;
        let insertion = match mx_dag::insert(&mut self.store, verified) {
            Ok(insertion) => insertion,
            Err(DagError::MissingParents { missing, op }) => {
                return self.wait_for_parents(*op, missing, origin, now)
            }
            Err(DagError::ForeignParent { parent, entity }) => {
                return Ok(Ingestion::Refused(Refusal::ForeignParent {
                    parent,
                    entity,
                }))
            }
            Err(other) => return Err(other.into()),
        };
        self.clock = clock;
        if let Some(meta) = custody_meta {
            self.offer_custody(&meta, origin, now);
        }
        let inserted = insertion.inserted;
        if inserted == Inserted::New {
            // Avant ce qui peut encore échouer : l'opération est déjà au journal.
            self.note_uncommitted(uncommitted_by(class, priority));
            self.note_inserted(&copy);
            self.judge_received(&copy, cut_parent);
        }
        let is_registry = registry.is_some();
        if inserted == Inserted::New && class == DataClass::State && !is_registry && !extends_heads
        {
            if let Some(held) = self.store.get(&id)? {
                self.note_equivocation(&held, &entity, author, actions)?;
            }
        }
        self.names.learn(&entity, now);
        self.apply_registry(registry, actions)?;
        match inserted {
            Inserted::AlreadyPresent => {
                if !merging || !self.outranked_only_by_revoked_obs(&copy)? {
                    return Ok(Ingestion::AlreadyPresent(id));
                }
                let update =
                    self.merged
                        .fold(&self.store, &entity, core::slice::from_ref(&copy))?;
                if update.is_some() {
                    self.merged.keep_unstored(copy);
                }
                actions.extend(update.map(Action::Publish));
                Ok(Ingestion::AppliedNotStored(id))
            }
            Inserted::New => {
                self.syncs.restart(self.config.sync_period);
                if priority == Priority::Flash {
                    self.syncs.outdate_requests();
                }
                if beyond_pull_cap {
                    let count = self.clock_anomalies.entry(author).or_insert(0);
                    *count = count.saturating_add(1);
                }
                if class == DataClass::Obs {
                    self.merged.clear_unstored(&copy);
                }
                if merging {
                    let update = self.merge_inserted(&entity, core::slice::from_ref(&copy))?;
                    actions.extend(update.map(Action::Publish));
                }
                if is_registry {
                    self.end_registry_spacing();
                }
                let urgent = priority == Priority::Flash && !self.flash_relays.is_empty();
                if is_registry || urgent {
                    self.relay(&copy, origin);
                }
                Ok(Ingestion::Inserted(id))
            }
        }
    }

    /// Propose à la garde l'opération reçue sur `origin`, et met en file son accusé s'il en faut
    /// un.
    fn offer_custody(&mut self, meta: &OpMeta, origin: LinkId, now: UnixMillis) {
        if self.offer_owes_ack(meta, origin, now) {
            self.queue_custody_ack(meta, origin, now);
        }
    }

    /// Propose à la garde l'opération reçue sur `origin`. Vrai si son accusé est dû ; rien n'est
    /// encore mis en file.
    fn offer_owes_ack(&mut self, meta: &OpMeta, origin: LinkId, now: UnixMillis) -> bool {
        let Some(from) = self.peers.get(&origin).copied() else {
            return false;
        };
        let foreign = meta.author != self.signer.public_key();
        (!self.config.leaf || !foreign)
            && self.custody.take_custody(meta, &from, Millis(now.0))
            && foreign
    }

    fn queue_custody_ack(&mut self, meta: &OpMeta, origin: LinkId, now: UnixMillis) {
        let due = UnixMillis(now.0.saturating_add(self.config.custody_ack_delay.0));
        if let Some((prefixes, priority)) =
            self.custody
                .queue_ack(origin, meta.id.prefix(), meta.priority, due)
        {
            self.enqueue_ack(origin, prefixes, priority);
            // La trame traitée peut venir d'un autre lien que `origin`.
            self.relayed.insert(origin);
        }
    }

    /// Fusionne des écritures de `entity` qui viennent d'entrer au journal, et rend la mise à jour
    /// à publier.
    fn merge_inserted(
        &mut self,
        entity: &EntityName,
        ops: &[VerifiedOp],
    ) -> Result<Option<EntityUpdate>, EngineError> {
        if ops.iter().any(|op| self.needs_rereading(op)) {
            let access = self.access.as_deref();
            self.merged
                .reread(&self.store, &self.registry, access, entity)
        } else {
            self.merged.fold(&self.store, entity, ops)
        }
    }

    fn observe_peer_clock(
        &mut self,
        verified: &VerifiedOp,
        now: UnixMillis,
        actions: &mut Vec<Action>,
    ) {
        let op = verified.op();
        if op.author() == self.signer.public_key()
            || !self.registry.is_authorized(&op.author(), op.hlc())
        {
            return;
        }
        if let Some(fault) = self.guard.observe_op(op.author(), op.hlc(), now) {
            actions.push(Action::ClockFault(fault));
        }
    }

    fn note_equivocation(
        &mut self,
        held: &VerifiedOp,
        entity: &EntityName,
        author: PublicKey,
        actions: &mut Vec<Action>,
    ) -> Result<(), EngineError> {
        if self
            .reported_equivocations
            .contains(&(author, entity.clone()))
        {
            return Ok(());
        }
        let id = held.id();
        for other_id in self.store.entity_ops(entity)? {
            if other_id == id {
                continue;
            }
            let Some(other) = self.store.get(&other_id)? else {
                continue;
            };
            if other.op().author() != author || !share_parent_or_double_root(held.op(), other.op())
            {
                continue;
            }
            if self.blocked_as_half(held)? {
                return Ok(());
            }
            if self.blocked_as_half(&other)? {
                continue;
            }
            let (first, second) = match id.cmp(&other_id) {
                Ordering::Greater => (&other, held),
                _ => (held, &other),
            };
            let proof = EquivocationProof::new(
                first.op().clone(),
                first.attestation().clone(),
                second.op().clone(),
                second.attestation().clone(),
            );
            self.reported_equivocations.insert((author, entity.clone()));
            let count = self.equivocations.entry(author).or_insert(0);
            *count = count.saturating_add(1);
            actions.push(Action::Equivocation(proof));
            return Ok(());
        }
        Ok(())
    }

    fn check_parents(&self, verified: &VerifiedOp) -> Result<ParentCheck, EngineError> {
        let op = verified.op();
        let mut missing = Vec::new();
        let mut cut_parent = false;
        for parent in op.parents() {
            match self.store.get(parent)? {
                None => missing.push(*parent),
                Some(found) if found.op().id() != op.id() => {
                    return Ok(ParentCheck::Foreign(*parent));
                }
                Some(found) => cut_parent |= self.is_cut_write(found.op()),
            }
        }
        if missing.is_empty() {
            return Ok(ParentCheck::Held {
                cut_parent,
                aside: Vec::new(),
            });
        }
        self.check_aside(op, missing)
    }

    fn heads_after_insertion(
        &self,
        verified: &VerifiedOp,
        aside: &[OpId],
    ) -> Result<HeadsAfter, EngineError> {
        let op = verified.op();
        let mut authored = 1usize;
        let held = self.store.heads(op.id())?;
        // Une tête n'a pas d'enfant : si tous les parents en sont, aucune opération tenue n'en
        // partage un. Une seconde racine, sans parent, reste à chercher dans tout le journal.
        let extends_heads = !op.parents().is_empty()
            && op
                .parents()
                .iter()
                .all(|parent| held.contains(parent) || aside.contains(parent));
        // Comptée comme si les retirées étaient rangées : ce qu'elles citent n'est plus une tête.
        let covered = |head: &OpId| {
            op.parents().contains(head)
                || aside.iter().any(|id| {
                    self.aside
                        .get(id)
                        .is_some_and(|kept| kept.op().parents().contains(head))
                })
        };
        for head in held {
            if covered(&head) {
                continue;
            }
            if self
                .store
                .get(&head)?
                .is_some_and(|stored| stored.op().author() == op.author())
            {
                authored = authored.saturating_add(1);
            }
        }
        Ok(HeadsAfter {
            authored,
            extends_heads,
        })
    }

    fn admit(&self, verified: &VerifiedOp, now: UnixMillis) -> Result<Admitted, Refusal> {
        let op = verified.op();
        if op.class() == DataClass::Order {
            return Err(Refusal::UnsupportedClass(op.class()));
        }
        let registry = self.stage_registry(verified)?;
        if registry.is_none() && !self.registry.is_authorized(&op.author(), op.hlc()) {
            return Err(Refusal::Unauthorized {
                author: op.author(),
                hlc: op.hlc(),
            });
        }
        if registry.is_none() && !self.can_write(&op.author(), op.id(), op.hlc()) {
            return Err(Refusal::AccessDenied {
                author: op.author(),
                entity: op.id().clone(),
                hlc: op.hlc(),
            });
        }
        if registry.is_none() {
            validate_payload(op.id(), op.payload())?;
        }
        if op.class() == DataClass::Obs {
            op.hlc()
                .ensure_within_drift(now, self.config.max_clock_drift.0)
                .map_err(Refusal::Clock)?;
        }
        let reception = self
            .clock
            .receive_capped(op.hlc(), now, self.config.max_clock_pull.0)
            .map_err(Refusal::Clock)?;
        Ok(Admitted {
            clock: reception.hlc,
            beyond_pull_cap: reception.beyond_pull_cap,
            registry,
        })
    }

    /// Applique une mise à jour du registre : met à jour la garde pour chaque coupure de
    /// révocation, puis recalcule les entités des clés dont l'autorisation, l'horizon de
    /// révocation ou la couverture d'enrôlement a changé, et sous politique d'accès par défaut
    /// celles dont les règles ACL ont changé ; immédiat ou étalé par `max_recalc_per_tick`.
    fn apply_registry(
        &mut self,
        update: Option<RegistryUpdate>,
        actions: &mut Vec<Action>,
    ) -> Result<(), EngineError> {
        let Some(change) = update.map(|update| self.registry.apply(update)) else {
            return Ok(());
        };
        self.retained.forget();
        self.blocks.recheck_listed();
        // Un recalcul qui échoue laisse des entités que rien ne relira : la liste reste alors
        // incomplète.
        let incomplete = core::mem::replace(&mut self.blocks.incomplete, true);
        for (key, horizon) in &change.revocation_cutoffs {
            let unsecured = self.custody.on_guardian_revoked(&NodeId(key.0), *horizon);
            actions.extend(unsecured.into_iter().map(Action::Unsecured));
        }
        for key in &change.keys {
            self.custody
                .set_guardian_expiry(*key, self.registry.authorization_cutoff(key));
        }
        let mut targets = change.keys;
        if self.access.is_none() {
            targets.extend(change.acl_targets);
        }
        if self.config.max_recalc_per_tick.is_some() {
            let budget = self.config.max_recalc_per_tick.map_or(1, NonZeroUsize::get);
            for target in &targets {
                self.merged.defer_recompute(&self.store, target, budget)?;
            }
        } else {
            for target in &targets {
                actions.extend(self.merged.recompute(
                    &self.store,
                    &self.registry,
                    self.access.as_deref(),
                    target,
                )?);
            }
        }
        self.blocks.incomplete = incomplete;
        Ok(())
    }

    /// Vrai si le journal a écarté `op` à cause d'une `obs` plus récente qui ne compte plus, gardée
    /// parce que seule une règle d'accès, ou une expiration, l'exclut : celle qu'une révocation
    /// écarte est enlevée avant l'insertion. Sans `obs` dans le journal, ou pour une `obs` plus
    /// récente encore autorisée, rend faux.
    fn outranked_only_by_revoked_obs(&self, op: &VerifiedOp) -> Result<bool, EngineError> {
        Ok(self.store.latest_obs(op.op().id())?.is_some_and(|held| {
            let author = held.op().author();
            let hlc = held.op().hlc();
            !self.registry.is_authorized(&author, hlc)
                || !self.can_write(&author, held.op().id(), hlc)
        }))
    }

    fn stage_registry(
        &self,
        verified: &VerifiedOp,
    ) -> Result<Option<RegistryUpdate>, RegistryError> {
        if verified.op().id().cell() != RESERVED_CELL {
            return Ok(None);
        }
        self.registry.validate(verified).map(Some)
    }
}

/// Ce que l'admission d'une opération reçue décide : l'horloge après réception et, pour une
/// opération de registre, la mise à jour pré-validée à appliquer une fois l'insertion faite.
struct Admitted {
    clock: Hlc,
    beyond_pull_cap: bool,
    registry: Option<RegistryUpdate>,
}

struct HeadsAfter {
    /// Têtes de l'auteur sur l'entité, l'opération entrante comprise.
    authored: usize,
    /// Vrai si l'opération a des parents, tous têtes de l'entité.
    extends_heads: bool,
}

enum ParentCheck {
    Missing(Vec<OpId>),
    Foreign(OpId),
    TooManyCut,
    /// Tous au journal, ou dans l'antichambre avec leurs ancêtres ; `cut_parent` : l'un au moins
    /// est retiré. `aside` : les retirées à ranger d'abord, chacune après ses parents.
    Held {
        cut_parent: bool,
        aside: Vec<OpId>,
    },
}

fn parents_present<S: Store>(
    store: &S,
    aside: &Aside,
    registry: &Registry,
    op: &VerifiedOp,
) -> Result<bool, EngineError> {
    let mut kept = false;
    for parent in op.op().parents() {
        if store.get(parent)?.is_none() {
            if aside.get(parent).is_none() {
                return Ok(false);
            }
            kept = true;
        }
    }
    if !kept {
        return Ok(true);
    }
    // Trop de retirées : elle est à rouvrir, pour son refus.
    let under = aside.under(store, registry, op.op().id(), op.op().parents())?;
    Ok(under.cut > MAX_CUT_PARENTS || under.missing.is_empty())
}

fn share_parent_or_double_root(op_a: &Operation, op_b: &Operation) -> bool {
    (op_a.parents().is_empty() && op_b.parents().is_empty())
        || op_a
            .parents()
            .iter()
            .any(|parent| op_b.parents().contains(parent))
}

struct Built {
    verified: VerifiedOp,
    envelope: Envelope,
}

struct Emission {
    meta: OpMeta,
    envelope: Envelope,
    parents: Vec<OpId>,
}

struct RetransmitData {
    priority: Priority,
    meta: OpMeta,
    envelope: Envelope,
    short: ShortNameUse,
    pending: Vec<NodeId>,
}

fn uncommitted_by(class: DataClass, priority: Priority) -> Uncommitted {
    // `_mx` est toujours un `state` : le registre refuse toute autre classe.
    if class == DataClass::State {
        Uncommitted::State
    } else if priority == Priority::Flash {
        Uncommitted::FlashObs
    } else {
        Uncommitted::Obs
    }
}

fn operation_item(meta: &OpMeta, bytes: Vec<u8>) -> Outgoing {
    let mut meta = meta.clone();
    meta.encoded_len = bytes.len();
    Outgoing::Operation { meta, bytes }
}

fn member_of<V>(open: &LinkTable<V>, link: LinkId) -> Member {
    open.contains_key(&link).then_some(link)
}

/// Issue de l'essai des clés candidates d'un accusé de garde.
enum AckCheck {
    Guardian(NodeId),
    Unknown,
    Suspended(PublicKey),
}

fn op_meta(verified: &VerifiedOp, encoded_len: usize) -> OpMeta {
    let op = verified.op();
    OpMeta {
        id: verified.id(),
        entity: op.id().clone(),
        class: op.class(),
        priority: op.priority(),
        hlc: op.hlc(),
        author: op.author(),
        encoded_len,
    }
}

/// Motif fermé d'un refus : jamais le contenu d'une trame.
fn reject_reason(refusal: &Refusal) -> RejectReason {
    match refusal {
        Refusal::Frame(_) | Refusal::Wire(_) => RejectReason::Frame,
        Refusal::Unverified(_) => RejectReason::Signature,
        Refusal::Resolve(_) | Refusal::ResolveBatch(_) => RejectReason::Resolution,
        Refusal::UnsupportedClass(_) => RejectReason::Class,
        Refusal::Unauthorized { .. } | Refusal::AccessDenied { .. } => RejectReason::Authorization,
        Refusal::Clock(_) => RejectReason::Clock,
        Refusal::Registry(_) => RejectReason::Registry,
        Refusal::ForeignParent { .. } | Refusal::TooManyCutParents { .. } => RejectReason::Parents,
        Refusal::TooManyHeads { .. } => RejectReason::Heads,
        Refusal::Mutation(_) => RejectReason::Mutation,
    }
}

fn refused(refusal: Refusal) -> Output {
    Output {
        actions: Vec::new(),
        ingestions: vec![Ingestion::Refused(refusal)],
    }
}
