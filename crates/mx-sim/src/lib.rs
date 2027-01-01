//! Simulation déterministe : exécuteur à temps virtuel et graine unique, N moteurs reliés par
//! des liaisons simulées. Même scénario et même graine donnent la même trace.
//!
//! Hors cœur ; non réexporté par la façade `matrix`.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use crate::clock::NodeClock;
use mx_core::{
    CodecError, EntityName, EntityPrefix, EquivocationProof, Hlc, Millis, NameError, NodeId, OpId,
    Operation, OperationError, Priority, PublicKey, UnixMillis, VerifiedOp,
};
use mx_crdt::MutationError;
use mx_crypto::{open, seal, Ed25519Signer, OpenError, SealError};
use mx_custody::{CustodyError, GuardFactor, RetransmitConfig, StaticPolicy};
use mx_engine::{
    decode_frame, Action, ClockFault, Engine, EngineConfig, EngineError, Event, FrameBody,
    FrameBudget, HostTime, Ingestion, LinkId, Output, ReleasedBytes,
};
use mx_ports::{AllowAll, EntityUpdate, Frame, LocalWrite, Signer, Store};
use mx_registry::{Registry, RegistryConfig, RegistryError, RegistryFingerprint};
use mx_sched::{LinkScheduler, TYPE_REGISTRY_FINGERPRINT};
use mx_store_mem::MemStore;
use mx_sync::{NaiveHeads, NaiveIds};
use mx_transport_sim::{
    Channel, ChannelError, Emission, HopLimit, LinkParams, LinkProfile, Lora, LoraChannel, Path,
    PathId, RadioUsage, Random, Sent, SimLink, SplitMix64, Station, Transmission, TransmissionKind,
};

macro_rules! on_engine {
    ($inner:expr, $engine:ident => $body:expr) => {
        match $inner {
            $crate::EngineKind::AllowAll($engine) => $body,
            $crate::EngineKind::Registry($engine) => $body,
            $crate::EngineKind::AllowAllHeads($engine) => $body,
            $crate::EngineKind::RegistryHeads($engine) => $body,
            $crate::EngineKind::AllowAllIds($engine) => $body,
            $crate::EngineKind::RegistryIds($engine) => $body,
        }
    };
}

pub mod clock;
mod convergence;
pub mod governance;
mod metrics;
mod observe;
pub mod preload;
pub mod scenario;

pub use metrics::{Direction, Flow, WireCounts};

/// Instant virtuel de départ : 2026-01-01T00:00:00Z.
pub const START: UnixMillis = UnixMillis(1_767_225_600_000);

const THEATRE: &str = "t1";

/// Moteur d'un nœud simulé : politique d'accès ouverte (`AllowAll`) ou décidée par le
/// registre en mode *fail-closed*.
#[derive(Debug)]
#[non_exhaustive]
pub struct SimEngine {
    inner: EngineKind,
}

#[derive(Debug)]
enum EngineKind {
    AllowAll(Engine<MemStore, Ed25519Signer, AllowAll>),
    Registry(Engine<MemStore, Ed25519Signer, Registry>),
    AllowAllHeads(
        Engine<MemStore, Ed25519Signer, AllowAll, LinkScheduler, StaticPolicy, NaiveHeads>,
    ),
    RegistryHeads(
        Engine<MemStore, Ed25519Signer, Registry, LinkScheduler, StaticPolicy, NaiveHeads>,
    ),
    AllowAllIds(Engine<MemStore, Ed25519Signer, AllowAll, LinkScheduler, StaticPolicy, NaiveIds>),
    RegistryIds(Engine<MemStore, Ed25519Signer, Registry, LinkScheduler, StaticPolicy, NaiveIds>),
}

/// Réconciliation d'un moteur simulé : `Range` est celle du moteur ; les deux autres sont les
/// lignes de base des mesures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ReconcilerKind {
    /// `RangeReconciler`, réconciliation par plages.
    #[default]
    Range,
    /// `NaiveHeads`, échange des têtes par entité.
    NaiveHeads,
    /// `NaiveIds`, envoi de tous les identifiants.
    NaiveIds,
}

impl SimEngine {
    fn allow_all(
        kind: ReconcilerKind,
        store: MemStore,
        signer: Ed25519Signer,
        registry: Registry,
        config: EngineConfig,
        policy: StaticPolicy,
    ) -> Self {
        let engine = Engine::with_access(store, signer, registry, config, policy, AllowAll);
        let inner = match kind {
            ReconcilerKind::NaiveHeads => {
                EngineKind::AllowAllHeads(engine.with_reconciler(NaiveHeads::default()))
            }
            ReconcilerKind::NaiveIds => {
                EngineKind::AllowAllIds(engine.with_reconciler(NaiveIds::default()))
            }
            ReconcilerKind::Range => EngineKind::AllowAll(engine),
        };
        Self { inner }
    }

    fn registry(
        kind: ReconcilerKind,
        store: MemStore,
        signer: Ed25519Signer,
        registry: Registry,
        config: EngineConfig,
        policy: StaticPolicy,
    ) -> Self {
        let engine = Engine::new(store, signer, registry, config, policy);
        let inner = match kind {
            ReconcilerKind::NaiveHeads => {
                EngineKind::RegistryHeads(engine.with_reconciler(NaiveHeads::default()))
            }
            ReconcilerKind::NaiveIds => {
                EngineKind::RegistryIds(engine.with_reconciler(NaiveIds::default()))
            }
            ReconcilerKind::Range => EngineKind::Registry(engine),
        };
        Self { inner }
    }

    fn handle(&mut self, event: Event) -> Result<Output, EngineError> {
        on_engine!(&mut self.inner, engine => engine.handle(event))
    }

    fn set_link_frame_budget(&mut self, link: LinkId, budget: FrameBudget) {
        on_engine!(&mut self.inner, engine => engine.set_link_frame_budget(link, budget));
    }

    fn next_deadline(&self) -> Option<UnixMillis> {
        on_engine!(&self.inner, engine => engine.next_deadline())
    }

    #[must_use]
    pub fn store(&self) -> &MemStore {
        on_engine!(&self.inner, engine => engine.store())
    }

    #[must_use]
    pub fn is_secured(&self, op: &OpId) -> bool {
        on_engine!(&self.inner, engine => engine.is_secured(op))
    }

    #[must_use]
    pub fn equivocations(&self, author: &PublicKey) -> u64 {
        on_engine!(&self.inner, engine => engine.equivocations(author))
    }

    #[must_use]
    pub fn clock_anomalies(&self, author: &PublicKey) -> u64 {
        on_engine!(&self.inner, engine => engine.clock_anomalies(author))
    }

    #[must_use]
    pub fn deactivated(&self) -> u64 {
        on_engine!(&self.inner, engine => engine.deactivated())
    }

    /// Voir [`Engine::evicted`].
    #[must_use]
    pub fn evicted(&self) -> u64 {
        on_engine!(&self.inner, engine => engine.evicted())
    }

    #[must_use]
    pub fn awaiting_recalc(&self) -> usize {
        on_engine!(&self.inner, engine => engine.awaiting_recalc())
    }

    #[must_use]
    pub fn cached_states(&self) -> usize {
        on_engine!(&self.inner, engine => engine.cached_states())
    }

    #[must_use]
    pub fn is_k_unreachable(&self) -> bool {
        on_engine!(&self.inner, engine => engine.is_k_unreachable())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SimError {
    #[error("le nœud {0} n'existe pas")]
    NoSuchNode(usize),
    #[error("le plan de journal préchargé cite deux fois le nœud {0}")]
    PreloadSameNode(usize),
    #[error("nom d'entité refusé pour l'opération préchargée {index} : {source}")]
    PreloadEntity {
        /// Position de l'opération dans le journal préchargé.
        index: usize,
        #[source]
        source: NameError,
    },
    #[error("contenu refusé pour l'opération préchargée {index} : {source}")]
    PreloadPayload {
        /// Position de l'opération dans le journal préchargé.
        index: usize,
        #[source]
        source: MutationError,
    },
    #[error("moteur : {0}")]
    Engine(#[from] EngineError),
    #[error("registre : {0}")]
    Registry(#[from] RegistryError),
    #[error("garde : {0}")]
    Custody(#[from] CustodyError),
    #[error("canal inconnu : {0:?}")]
    UnknownChannel(SimChannelId),
    #[error("lien refusé sur un canal partagé : {0}")]
    Channel(#[from] ChannelError),
    #[error("aucun lien entre les nœuds {from} et {to}")]
    NoSuchLink { from: usize, to: usize },
    #[error("la réconciliation n'est pas revenue au calme en {rounds} tours")]
    NotQuiescent { rounds: u32 },
    #[error("le nœud {0} est en veille")]
    Asleep(usize),
    #[error("lien inconnu : {0:?}")]
    UnknownLink(SimLinkId),
    #[error("nom d'enrôlement refusé : {0}")]
    Name(#[from] NameError),
    #[error("contenu d'enrôlement non encodable : {0}")]
    Codec(#[from] CodecError),
    #[error("opération d'enrôlement invalide : {0}")]
    Operation(#[from] OperationError),
    #[error("scellement de l'enrôlement : {0}")]
    Seal(#[from] SealError),
    #[error("ouverture de l'enrôlement : {0}")]
    Open(#[from] OpenError),
    #[error("action du moteur que le simulateur ne connaît pas : {0:?}")]
    UnknownAction(Action),
    #[error("issue d'envoi que le simulateur ne connaît pas : {0:?}")]
    UnknownSendOutcome(Sent),
    #[error("{0} liens sur un nœud, plus que n'en compte un identifiant de lien")]
    TooManyLinks(usize),
    #[error("nombre d'administrateurs {requested} hors de 1..={nodes}")]
    InvalidAdministrators { requested: usize, nodes: usize },
}

/// Ce qui s'est passé, dans l'ordre et à l'instant virtuel où cela s'est passé.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TraceEntry {
    Published {
        at: UnixMillis,
        node: usize,
        entity: EntityName,
        hlc: Hlc,
    },
    Retracted {
        at: UnixMillis,
        node: usize,
        entity: EntityName,
    },
    Secured {
        at: UnixMillis,
        node: usize,
        op: OpId,
    },
    Unsecured {
        at: UnixMillis,
        node: usize,
        op: OpId,
    },
    WriteBlocked {
        at: UnixMillis,
        node: usize,
        entity: EntityName,
        op: OpId,
        author: PublicKey,
    },
    Equivocation {
        at: UnixMillis,
        node: usize,
        proof: EquivocationProof,
    },
    Sent {
        at: UnixMillis,
        node: usize,
        link: LinkId,
        len: usize,
    },
    Lost {
        at: UnixMillis,
        node: usize,
        link: LinkId,
        len: usize,
    },
    /// Trame refusée par la file de service du lien, distincte d'une perte du canal.
    Dropped {
        at: UnixMillis,
        node: usize,
        link: LinkId,
        len: usize,
    },
    Delivered {
        at: UnixMillis,
        node: usize,
        link: LinkId,
        len: usize,
    },
    ClockFault {
        at: UnixMillis,
        node: usize,
        fault: ClockFault,
    },
    /// Trame arrivée sur un nœud en veille : perdue, jamais remise au moteur.
    LostAsleep {
        at: UnixMillis,
        node: usize,
        link: LinkId,
        len: usize,
    },
    Ingested {
        at: UnixMillis,
        node: usize,
        ingestion: Ingestion,
    },
    Ticked {
        at: UnixMillis,
        node: usize,
    },
    /// Trame d'un voisin répétée par `node` sur un canal radio : elle occupe le canal et compte à
    /// son quota. Sa livraison éventuelle est un [`TraceEntry::Delivered`] sur le lien auquel la
    /// trame était adressée.
    Repeated {
        at: UnixMillis,
        node: usize,
        len: usize,
    },
}

#[derive(Debug)]
enum Medium {
    Plain(Channel),
    Radio(LoraChannel),
}

#[derive(Debug)]
struct Wire {
    to_node: usize,
    to_link: LinkId,
    from_node: usize,
    from_link: LinkId,
    pair: usize,
    link: Option<SimLink>,
    counts: WireCounts,
    muted: bool,
}

const DEFAULT_MAX_ROUNDS: u32 = 256;

/// Identifiant d'un canal radio partagé, rendu par [`Simulation::add_channel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SimChannelId(usize);

/// Identifiant d'un lien entre deux nœuds, rendu par [`Simulation::connect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SimLinkId(usize);

#[derive(Debug, Clone, Copy)]
struct Pair {
    channel: Option<SimChannelId>,
    a: usize,
    b: usize,
    link_a: LinkId,
    link_b: LinkId,
    wire_a: usize,
    wire_b: usize,
}

struct CustodySetup<'a> {
    guardians: &'a [usize],
    factor: GuardFactor,
    retransmit: RetransmitConfig,
}

#[derive(Debug)]
struct Node {
    engine: SimEngine,
    key: PublicKey,
    clock: NodeClock,
    sync_period: Option<Millis>,
    sync_due: Option<UnixMillis>,
    up_links: usize,
    published: Vec<EntityUpdate>,
    states: BTreeMap<EntityName, Vec<u8>>,
    outbound: BTreeMap<LinkId, usize>,
    fingerprint: Option<RegistryFingerprint>,
    /// Nombre d'événements remis au moteur, seul chemin qui modifie son journal après la
    /// construction : inchangé, le journal l'est aussi.
    revision: u64,
}

/// Plan de simulation multi-nœuds : `administrators` premiers nœuds portent chacun une clé
/// d'administration distincte formant l'ancre, les suivants une clé de nœud. La politique
/// d'accès est *fail-closed* (registre) par défaut.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SimulationSetup {
    seed: u64,
    nodes: usize,
    administrators: usize,
    registry_config: RegistryConfig,
    engine_config: EngineConfig,
    node_configs: BTreeMap<usize, EngineConfig>,
    node_clocks: BTreeMap<usize, NodeClock>,
    custody: Option<SetupCustody>,
    fail_closed: bool,
    initial_enrolments: bool,
    stale: Vec<usize>,
    reconciler: ReconcilerKind,
    preloaded: BTreeMap<usize, Vec<VerifiedOp>>,
}

#[derive(Debug, Clone)]
struct SetupCustody {
    guardians: Vec<usize>,
    factor: GuardFactor,
    retransmit: RetransmitConfig,
}

impl SimulationSetup {
    /// Plan de `nodes` nœuds dont les `administrators` premiers sont les clés de l'ancre.
    #[must_use]
    pub fn new(seed: u64, nodes: usize, administrators: usize) -> Self {
        Self {
            seed,
            nodes,
            administrators,
            registry_config: RegistryConfig::for_anchor(administrators),
            engine_config: EngineConfig::default(),
            node_configs: BTreeMap::new(),
            node_clocks: BTreeMap::new(),
            custody: None,
            fail_closed: true,
            initial_enrolments: true,
            stale: Vec::new(),
            reconciler: ReconcilerKind::Range,
            preloaded: BTreeMap::new(),
        }
    }

    /// Configuration du registre (seuil `k_admin` et verrous anti-abus), partagée par les
    /// registres de tous les nœuds.
    #[must_use]
    pub fn with_registry_config(mut self, config: RegistryConfig) -> Self {
        self.registry_config = config;
        self
    }

    /// Réglages moteur par défaut de tous les nœuds.
    #[must_use]
    pub fn with_engine_config(mut self, config: EngineConfig) -> Self {
        self.engine_config = config;
        self
    }

    /// Réglages moteur propres au nœud `node`, qui priment sur ceux par défaut.
    #[must_use]
    pub fn with_node_engine_config(mut self, node: usize, config: EngineConfig) -> Self {
        self.node_configs.insert(node, config);
        self
    }

    /// Politique de garde statique de chaque nœud : gardiens désignés par leur indice, facteur
    /// de garde et réglages de réémission. Sans appel, aucun nœud n'a de garde.
    #[must_use]
    pub fn with_custody(
        mut self,
        guardians: &[usize],
        factor: GuardFactor,
        retransmit: RetransmitConfig,
    ) -> Self {
        self.custody = Some(SetupCustody {
            guardians: guardians.to_vec(),
            factor,
            retransmit,
        });
        self
    }

    /// Politique d'accès des moteurs : `true` pour celle du registre (*fail-closed*), `false`
    /// pour [`AllowAll`].
    #[must_use]
    pub fn with_fail_closed(mut self, fail_closed: bool) -> Self {
        self.fail_closed = fail_closed;
        self
    }

    /// Enrôlement initial des clés de nœud par la première clé d'administration, hors nœuds de
    /// `stale` ; `false` laisse tous les registres à la seule ancre.
    #[must_use]
    pub fn with_initial_enrolments(mut self, initial: bool) -> Self {
        self.initial_enrolments = initial;
        self
    }

    /// Nœuds qui ne reçoivent pas les enrôlements initiaux : ils les apprennent au `LinkUp`.
    #[must_use]
    pub fn with_stale(mut self, stale: &[usize]) -> Self {
        self.stale = stale.to_vec();
        self
    }

    /// Réconciliation de tous les moteurs ; sans appel, `Range`.
    #[must_use]
    pub fn with_reconciler(mut self, reconciler: ReconcilerKind) -> Self {
        self.reconciler = reconciler;
        self
    }

    /// Opérations déjà présentes dans le journal de `node` à la construction, sans transfert ni
    /// trame. Elles ne passent ni par la vérification ni par le moteur : à fournir vérifiées
    /// (voir [`preload::forge`]).
    #[must_use]
    pub fn with_preloaded(mut self, node: usize, ops: Vec<VerifiedOp>) -> Self {
        self.preloaded.insert(node, ops);
        self
    }

    /// Horloge propre au nœud `node` ; sans appel, c'est l'identité.
    #[must_use]
    pub fn with_node_clock(mut self, node: usize, clock: NodeClock) -> Self {
        self.node_clocks.insert(node, clock);
        self
    }
}

/// N moteurs, leurs liaisons et l'horloge virtuelle.
#[derive(Debug)]
pub struct Simulation {
    now: UnixMillis,
    rng: SplitMix64,
    nodes: Vec<Node>,
    wires: Vec<Wire>,
    pairs: Vec<Pair>,
    channels: Vec<Medium>,
    by_nodes: BTreeMap<(usize, usize), Vec<usize>>,
    periodic: bool,
    max_rounds: u32,
    trace: Vec<TraceEntry>,
    observer: Option<observe::Observer>,
}

/// Temps des liaisons : les millisecondes écoulées depuis [`START`], que `mx-transport-sim` lit
/// pour ses fenêtres, ses rafales et sa charge concurrente.
fn link_time(at: UnixMillis) -> Millis {
    Millis(at.0.saturating_sub(START.0))
}

fn seed_from(rng: &mut SplitMix64) -> [u8; 32] {
    let mut seed = [0; 32];
    for chunk in seed.chunks_mut(8) {
        let word = rng.next_u64().to_le_bytes();
        chunk.copy_from_slice(&word[..chunk.len()]);
    }
    seed
}

fn enrolment(admin: &Ed25519Signer, target: &PublicKey) -> Result<VerifiedOp, SimError> {
    let (name, payload) = mx_registry::enrolment(THEATRE, target)?;
    let op = Operation::new(
        name,
        Vec::<OpId>::new(),
        Hlc::from_raw(1_000),
        admin.public_key(),
        Priority::Flash,
        payload,
    )?;
    Ok(open(seal(&op, admin)?)?)
}

impl Simulation {
    /// `nodes` moteurs d'un même théâtre : clés, administrateur et graine de la perte, tout
    /// dérive de `seed`. Chaque registre enrôle les clés de tous les nœuds.
    ///
    /// # Errors
    ///
    /// [`SimError`] si le registre refuse un enrôlement.
    pub fn new(seed: u64, nodes: usize) -> Result<Self, SimError> {
        Self::build(seed, nodes, None, EngineConfig::default(), &[], None)
    }

    /// Comme [`Simulation::new`], avec les réglages `config` pour chaque moteur.
    ///
    /// # Errors
    ///
    /// [`SimError::Registry`] si le registre refuse un enrôlement.
    pub fn with_config(seed: u64, nodes: usize, config: EngineConfig) -> Result<Self, SimError> {
        Self::build(seed, nodes, None, config, &[], None)
    }

    /// Comme [`Simulation::new`], mais le nœud `administrator` signe avec la clé de
    /// l'administrateur : sa clé n'est enrôlée dans aucun registre, et il peut écrire les
    /// opérations de registre ([`Simulation::enrol`]). Les clés et la graine des autres nœuds
    /// sont celles de [`Simulation::new`].
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] si `administrator` n'est pas un nœud ; [`SimError::Registry`].
    pub fn with_administrator(
        seed: u64,
        nodes: usize,
        administrator: usize,
    ) -> Result<Self, SimError> {
        Self::with_administrator_and_config(seed, nodes, administrator, EngineConfig::default())
    }

    /// Comme [`Simulation::with_administrator`], avec les réglages `config` pour chaque moteur.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] si `administrator` n'est pas un nœud ; [`SimError::Registry`] si
    /// un registre refuse un enrôlement.
    pub fn with_administrator_and_config(
        seed: u64,
        nodes: usize,
        administrator: usize,
        config: EngineConfig,
    ) -> Result<Self, SimError> {
        if administrator >= nodes {
            return Err(SimError::NoSuchNode(administrator));
        }
        Self::build(seed, nodes, Some(administrator), config, &[], None)
    }

    /// Comme [`Simulation::with_administrator`], mais les nœuds de `stale` n'ont que l'ancre
    /// dans leur registre : ils apprennent les enrôlements à la connexion.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] si `administrator` ou un nœud de `stale` n'existe pas ;
    /// [`SimError::Registry`] si un registre refuse un enrôlement.
    pub fn with_administrator_and_stale(
        seed: u64,
        nodes: usize,
        administrator: usize,
        stale: &[usize],
    ) -> Result<Self, SimError> {
        if administrator >= nodes {
            return Err(SimError::NoSuchNode(administrator));
        }
        if let Some(&missing) = stale.iter().find(|&&node| node >= nodes) {
            return Err(SimError::NoSuchNode(missing));
        }
        Self::build(
            seed,
            nodes,
            Some(administrator),
            EngineConfig::default(),
            stale,
            None,
        )
    }

    /// Comme [`Simulation::with_administrator`], avec une politique de garde statique sur chaque
    /// moteur : gardiens déclarés dans `guardians`, facteur `factor`, réglages de réémission
    /// `retransmit` et réglages moteur `config`.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] si `administrator` ou un gardien n'existe pas ;
    /// [`SimError::Custody`] si un nœud n'a pas assez de gardiens pour `factor` ;
    /// [`SimError::Registry`] si un registre refuse un enrôlement.
    pub fn with_custody(
        seed: u64,
        nodes: usize,
        administrator: usize,
        guardians: &[usize],
        factor: GuardFactor,
        retransmit: RetransmitConfig,
        config: EngineConfig,
    ) -> Result<Self, SimError> {
        if administrator >= nodes {
            return Err(SimError::NoSuchNode(administrator));
        }
        if let Some(&missing) = guardians.iter().find(|&&node| node >= nodes) {
            return Err(SimError::NoSuchNode(missing));
        }
        Self::build(
            seed,
            nodes,
            Some(administrator),
            config,
            &[],
            Some(CustodySetup {
                guardians,
                factor,
                retransmit,
            }),
        )
    }

    fn build(
        seed: u64,
        nodes: usize,
        administrator: Option<usize>,
        config: EngineConfig,
        stale: &[usize],
        custody: Option<CustodySetup<'_>>,
    ) -> Result<Self, SimError> {
        let mut rng = SplitMix64::new(seed);
        let admin_seed = seed_from(&mut rng);
        let admin = Ed25519Signer::from_seed(admin_seed);
        let signers: Vec<Ed25519Signer> = (0..nodes)
            .map(|index| {
                let node_seed = seed_from(&mut rng);
                Ed25519Signer::from_seed(if administrator == Some(index) {
                    admin_seed
                } else {
                    node_seed
                })
            })
            .collect();
        let keys: Vec<PublicKey> = signers.iter().map(Signer::public_key).collect();
        let guardian_keys: Vec<PublicKey> = custody.as_ref().map_or_else(Vec::new, |setup| {
            setup
                .guardians
                .iter()
                .filter_map(|&index| keys.get(index).copied())
                .collect()
        });
        let enrolments = keys
            .iter()
            .enumerate()
            .filter(|(index, _)| administrator != Some(*index))
            .map(|(_, key)| enrolment(&admin, key))
            .collect::<Result<Vec<_>, _>>()?;
        let mut built = Vec::with_capacity(nodes);
        for (index, (signer, key)) in signers.into_iter().zip(keys).enumerate() {
            let mut registry = Registry::new(THEATRE, [admin.public_key()])?;
            if !stale.contains(&index) {
                for op in &enrolments {
                    registry.admit(op)?;
                }
            }
            let policy = match &custody {
                Some(setup) => StaticPolicy::with_retransmit(
                    key,
                    guardian_keys.iter().copied(),
                    setup.factor,
                    setup.retransmit,
                )?,
                None => StaticPolicy::unsecured(),
            };
            built.push(Node {
                engine: SimEngine::allow_all(
                    ReconcilerKind::Range,
                    MemStore::new(),
                    signer,
                    registry,
                    config,
                    policy,
                ),
                key,
                clock: NodeClock::identity(),
                sync_period: config.reconcile.then_some(config.sync_period),
                sync_due: None,
                up_links: 0,
                published: Vec::new(),
                states: BTreeMap::new(),
                outbound: BTreeMap::new(),
                fingerprint: None,
                revision: 0,
            });
        }
        Ok(Self {
            now: START,
            rng,
            nodes: built,
            wires: Vec::new(),
            pairs: Vec::new(),
            channels: Vec::new(),
            by_nodes: BTreeMap::new(),
            periodic: false,
            max_rounds: DEFAULT_MAX_ROUNDS,
            trace: Vec::new(),
            observer: None,
        })
    }

    /// Construit la simulation décrite par `setup`.
    ///
    /// # Errors
    ///
    /// [`SimError::InvalidAdministrators`] si le nombre d'administrateurs est nul ou dépasse le
    /// nombre de nœuds ; [`SimError::NoSuchNode`] si un nœud configuré, enrôlé d'avance ou
    /// gardien n'existe pas ; [`SimError::Registry`] ou [`SimError::Custody`] si un registre ou
    /// une politique de garde refuse la configuration.
    pub fn from_setup(setup: SimulationSetup) -> Result<Self, SimError> {
        let SimulationSetup {
            seed,
            nodes,
            administrators,
            registry_config,
            engine_config,
            node_configs,
            mut node_clocks,
            custody,
            fail_closed,
            initial_enrolments,
            stale,
            reconciler,
            mut preloaded,
        } = setup;
        if administrators == 0 || administrators > nodes {
            return Err(SimError::InvalidAdministrators {
                requested: administrators,
                nodes,
            });
        }
        if let Some(&missing) = stale.iter().find(|&&node| node >= nodes) {
            return Err(SimError::NoSuchNode(missing));
        }
        if let Some(&missing) = node_configs.keys().find(|&&node| node >= nodes) {
            return Err(SimError::NoSuchNode(missing));
        }
        if let Some(&missing) = node_clocks.keys().find(|&&node| node >= nodes) {
            return Err(SimError::NoSuchNode(missing));
        }
        if let Some(setup) = &custody {
            if let Some(&missing) = setup.guardians.iter().find(|&&node| node >= nodes) {
                return Err(SimError::NoSuchNode(missing));
            }
        }
        let mut rng = SplitMix64::new(seed);
        let admin_seeds: Vec<[u8; 32]> = (0..administrators).map(|_| seed_from(&mut rng)).collect();
        let admin_signers: Vec<Ed25519Signer> = admin_seeds
            .iter()
            .map(|seed| Ed25519Signer::from_seed(*seed))
            .collect();
        let anchor: Vec<PublicKey> = admin_signers.iter().map(Signer::public_key).collect();
        let mut signers = Vec::with_capacity(nodes);
        for index in 0..nodes {
            let seed = if let Some(seed) = admin_seeds.get(index) {
                *seed
            } else {
                seed_from(&mut rng)
            };
            signers.push(Ed25519Signer::from_seed(seed));
        }
        let keys: Vec<PublicKey> = signers.iter().map(Signer::public_key).collect();
        let enrolments = if initial_enrolments {
            let admin = admin_signers
                .first()
                .ok_or(SimError::InvalidAdministrators {
                    requested: administrators,
                    nodes,
                })?;
            let mut ops = Vec::new();
            for (index, key) in keys.iter().enumerate() {
                if index >= administrators {
                    ops.push(enrolment(admin, key)?);
                }
            }
            ops
        } else {
            Vec::new()
        };
        let guardian_keys: Vec<PublicKey> = custody.as_ref().map_or_else(Vec::new, |setup| {
            setup
                .guardians
                .iter()
                .filter_map(|&index| keys.get(index).copied())
                .collect()
        });
        let mut built = Vec::with_capacity(nodes);
        for (index, (signer, key)) in signers.into_iter().zip(keys).enumerate() {
            let mut registry =
                Registry::with_config(THEATRE, anchor.iter().copied(), registry_config)?;
            if !stale.contains(&index) {
                for op in &enrolments {
                    registry.admit(op)?;
                }
            }
            let policy = match &custody {
                Some(setup) => StaticPolicy::with_retransmit(
                    key,
                    guardian_keys.iter().copied(),
                    setup.factor,
                    setup.retransmit,
                )?,
                None => StaticPolicy::unsecured(),
            };
            let config = node_configs.get(&index).copied().unwrap_or(engine_config);
            let mut store = MemStore::new();
            for op in preloaded.remove(&index).unwrap_or_default() {
                store
                    .insert(op)
                    .map_err(|error| SimError::Engine(EngineError::Store(error)))?;
            }
            let engine = if fail_closed {
                SimEngine::registry(reconciler, store, signer, registry, config, policy)
            } else {
                SimEngine::allow_all(reconciler, store, signer, registry, config, policy)
            };
            built.push(Node {
                engine,
                key,
                clock: node_clocks.remove(&index).unwrap_or_default(),
                sync_period: config.reconcile.then_some(config.sync_period),
                sync_due: None,
                up_links: 0,
                published: Vec::new(),
                states: BTreeMap::new(),
                outbound: BTreeMap::new(),
                fingerprint: None,
                revision: 0,
            });
        }
        Ok(Self {
            now: START,
            rng,
            nodes: built,
            wires: Vec::new(),
            pairs: Vec::new(),
            channels: Vec::new(),
            by_nodes: BTreeMap::new(),
            periodic: false,
            max_rounds: DEFAULT_MAX_ROUNDS,
            trace: Vec::new(),
            observer: None,
        })
    }

    #[must_use]
    pub fn now(&self) -> UnixMillis {
        self.now
    }

    fn host_time(&self, node: usize, now: UnixMillis) -> Result<HostTime, SimError> {
        self.nodes
            .get(node)
            .map(|held| held.clock.host_time(now))
            .ok_or(SimError::NoSuchNode(node))
    }

    /// Clé publique du nœud, `None` s'il n'existe pas.
    #[must_use]
    pub fn key(&self, node: usize) -> Option<PublicKey> {
        self.nodes.get(node).map(|node| node.key)
    }

    #[must_use]
    pub fn engine(&self, node: usize) -> Option<&SimEngine> {
        self.nodes.get(node).map(|node| &node.engine)
    }

    /// Dernier état publié par le nœud pour `entity`, `None` s'il n'a rien publié ou si une
    /// rétractation l'a effacé.
    #[must_use]
    pub fn published_state(&self, node: usize, entity: &EntityName) -> Option<&[u8]> {
        self.nodes
            .get(node)
            .and_then(|node| node.states.get(entity))
            .map(Vec::as_slice)
    }

    /// Empreinte du registre portée par la dernière trame `05` émise par le nœud, `None` s'il
    /// n'en a pas encore émis.
    #[must_use]
    pub fn registry_fingerprint(&self, node: usize) -> Option<RegistryFingerprint> {
        self.nodes.get(node).and_then(|node| node.fingerprint)
    }

    /// Mises à jour publiées à l'hôte du nœud, dans l'ordre ; vide si le nœud n'existe pas.
    #[must_use]
    pub fn published(&self, node: usize) -> &[EntityUpdate] {
        self.nodes
            .get(node)
            .map_or(&[], |node| node.published.as_slice())
    }

    #[must_use]
    pub fn trace(&self) -> &[TraceEntry] {
        &self.trace
    }

    /// Relie `a` et `b` par une liaison par sens, de mêmes paramètres, et lève le lien des
    /// deux côtés. Plusieurs liens peuvent relier la même paire ; l'identifiant rendu désigne
    /// celui-ci.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] si `a` ou `b` n'existe pas ; [`SimError::Engine`].
    pub fn connect(
        &mut self,
        a: usize,
        b: usize,
        params: LinkParams,
    ) -> Result<SimLinkId, SimError> {
        self.connect_with_profiles(a, b, params, LinkProfile::default(), LinkProfile::default())
    }

    /// Comme [`Simulation::connect`], avec un profil par sens : `forward` pour les trames de `a`
    /// vers `b`, `backward` pour l'autre sens.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] si `a` ou `b` n'existe pas ; [`SimError::Asleep`] si l'un des
    /// deux est en veille ; [`SimError::Engine`].
    pub fn connect_with_profiles(
        &mut self,
        a: usize,
        b: usize,
        params: LinkParams,
        forward: LinkProfile,
        backward: LinkProfile,
    ) -> Result<SimLinkId, SimError> {
        self.connect_pair(None, a, b, params, forward, backward)
    }

    /// Ouvre un canal radio : les liens placés dessus par [`Simulation::connect_on_channel`]
    /// n'émettent qu'une trame à la fois à eux tous, selon le tourniquet de
    /// [`mx_transport_sim::Channel`], où chaque nœud a un tour.
    pub fn add_channel(&mut self) -> SimChannelId {
        self.add_medium(Medium::Plain(Channel::default()))
    }

    /// Ouvre un canal radio LoRa : [`mx_transport_sim::LoraChannel`], avec son temps d'antenne,
    /// son quota par nœud et au plus `hops` rediffusions. Deux nœuds s'y entendent s'ils ont un
    /// lien actif sur ce canal ; un nœud en veille n'y rediffuse rien.
    ///
    /// La réception se décide à l'émission : une copie directe qui arrive sur un destinataire en
    /// veille est perdue ([`TraceEntry::LostAsleep`]), et aucune répétition ne la lui redonne.
    pub fn add_radio_channel(&mut self, radio: Lora, hops: HopLimit) -> SimChannelId {
        self.add_medium(Medium::Radio(LoraChannel::new(radio, hops)))
    }

    fn add_medium(&mut self, medium: Medium) -> SimChannelId {
        self.channels.push(medium);
        SimChannelId(self.channels.len().saturating_sub(1))
    }

    fn radio_of(&self, channel: SimChannelId) -> Option<Lora> {
        match self.channels.get(channel.0)? {
            Medium::Radio(held) => Some(held.radio()),
            Medium::Plain(_) => None,
        }
    }

    /// Les profils d'un lien tels que `channel` les admet ; sur un canal radio, avec son réglage.
    fn admit(
        &self,
        channel: SimChannelId,
        profiles: [LinkProfile; 2],
    ) -> Result<[LinkProfile; 2], SimError> {
        let radio = self.radio_of(channel);
        for profile in &profiles {
            match radio {
                Some(_) => profile.check_radio()?,
                None => profile.check_shared()?,
            }
        }
        Ok(profiles.map(|profile| match radio {
            Some(radio) => profile.lora(radio),
            None => profile,
        }))
    }

    /// Temps d'antenne de `node` sur chacun des canaux radio, à l'instant courant ; vide sans
    /// canal radio ou si le nœud n'existe pas.
    #[must_use]
    pub fn radio_usage(&self, node: usize) -> Vec<(SimChannelId, RadioUsage)> {
        if node >= self.nodes.len() {
            return Vec::new();
        }
        let now = link_time(self.now);
        self.channels
            .iter()
            .enumerate()
            .filter_map(|(index, medium)| match medium {
                Medium::Radio(held) => Some((SimChannelId(index), held.usage(Station(node), now))),
                Medium::Plain(_) => None,
            })
            .collect()
    }

    /// Comme [`Simulation::connect_with_profiles`], les deux sens étant sur `channel`. Le lien
    /// y reste après une coupure et un rétablissement. Une trame n'est tracée [`TraceEntry::Sent`]
    /// ou [`TraceEntry::Lost`] qu'au début de son émission. Il n'y a pas de diffusion : une même
    /// information envoyée sur trois liens occupe trois fois le canal.
    ///
    /// Sur un canal radio, une trame que des voisins ont encore à répéter est tracée
    /// [`TraceEntry::Sent`] à son émission même si le destinataire ne l'a pas entendue ; s'il ne
    /// l'entend d'aucune répétition, elle est tracée [`TraceEntry::Lost`] à la dernière.
    ///
    /// # Errors
    ///
    /// Comme [`Simulation::connect_with_profiles`], plus [`SimError::UnknownChannel`] et
    /// [`SimError::Channel`] si un sens porte une charge concurrente, n'a pas de débit sur un
    /// canal à débit, ou en a un sur un canal radio.
    ///
    /// Sur un canal radio, le budget de trame du lien est, aux deux bouts, celui de
    /// [`mx_transport_sim::Lora::frame_budget`], quel que soit le réglage des moteurs.
    pub fn connect_on_channel(
        &mut self,
        channel: SimChannelId,
        a: usize,
        b: usize,
        params: LinkParams,
        forward: LinkProfile,
        backward: LinkProfile,
    ) -> Result<SimLinkId, SimError> {
        if channel.0 >= self.channels.len() {
            return Err(SimError::UnknownChannel(channel));
        }
        let [forward, backward] = self.admit(channel, [forward, backward])?;
        self.connect_pair(Some(channel), a, b, params, forward, backward)
    }

    fn connect_pair(
        &mut self,
        channel: Option<SimChannelId>,
        a: usize,
        b: usize,
        params: LinkParams,
        forward: LinkProfile,
        backward: LinkProfile,
    ) -> Result<SimLinkId, SimError> {
        for node in [a, b] {
            self.ensure_awake(node)?;
        }
        let link_a = self.new_link(a)?;
        let link_b = self.new_link(b)?;
        let wire_a = self.attach(a, link_a, b, link_b, SimLink::with_profile(params, forward));
        let wire_b = self.attach(
            b,
            link_b,
            a,
            link_a,
            SimLink::with_profile(params, backward),
        );
        let id = SimLinkId(self.pairs.len());
        self.pairs.push(Pair {
            channel,
            a,
            b,
            link_a,
            link_b,
            wire_a,
            wire_b,
        });
        self.by_nodes
            .entry((a.min(b), a.max(b)))
            .or_default()
            .push(id.0);
        if let Some(radio) = channel.and_then(|channel| self.radio_of(channel)) {
            for (node, link) in [(a, link_a), (b, link_b)] {
                if let Some(held) = self.nodes.get_mut(node) {
                    let budget = FrameBudget(radio.frame_budget());
                    held.engine.set_link_frame_budget(link, budget);
                }
            }
        }
        self.link_up(a, link_a)?;
        self.link_up(b, link_b)?;
        Ok(id)
    }

    fn link_up(&mut self, node: usize, link: LinkId) -> Result<(), SimError> {
        self.ensure_awake(node)?;
        let now = self.now;
        let at = self.host_time(node, now)?;
        self.apply(node, Event::LinkUp { link, now: at })?;
        self.note_link(node, true);
        Ok(())
    }

    fn note_link(&mut self, node: usize, up: bool) {
        let now = self.now;
        let Some(held) = self.nodes.get_mut(node) else {
            return;
        };
        if up {
            held.up_links = held.up_links.saturating_add(1);
            if held.sync_due.is_none() {
                let wall = held.clock.wall(now).0;
                held.sync_due = held
                    .sync_period
                    .map(|period| UnixMillis(wall.saturating_add(period.0)));
            }
        } else {
            held.up_links = held.up_links.saturating_sub(1);
            if held.up_links == 0 {
                held.sync_due = None;
            }
        }
    }

    fn pair(&self, id: SimLinkId) -> Result<Pair, SimError> {
        self.pairs
            .get(id.0)
            .copied()
            .ok_or(SimError::UnknownLink(id))
    }

    fn is_up(&self, pair: &Pair) -> bool {
        self.wires
            .get(pair.wire_a)
            .is_some_and(|wire| wire.link.is_some())
    }

    /// Identifiant de lien du moteur de `node` pour ce lien, `None` si `node` n'en est pas une
    /// extrémité.
    #[must_use]
    pub fn link_of(&self, id: SimLinkId, node: usize) -> Option<LinkId> {
        let pair = self.pairs.get(id.0)?;
        if pair.a == node {
            Some(pair.link_a)
        } else if pair.b == node {
            Some(pair.link_b)
        } else {
            None
        }
    }

    /// Règle le relais `Flash` des deux extrémités de ce lien
    /// ([`mx_engine::Engine::set_link_flash_relay`]).
    ///
    /// # Errors
    ///
    /// [`SimError::UnknownLink`].
    pub fn set_flash_relay(&mut self, id: SimLinkId, relay: bool) -> Result<(), SimError> {
        let pair = self.pair(id)?;
        for (node, link) in [(pair.a, pair.link_a), (pair.b, pair.link_b)] {
            if let Some(held) = self.nodes.get_mut(node) {
                on_engine!(&mut held.engine.inner, engine => {
                    engine.set_link_flash_relay(link, relay);
                });
            }
        }
        Ok(())
    }

    /// Allume ou éteint aux deux extrémités de `id` la relance sur réception. Éteinte par défaut.
    ///
    /// # Errors
    ///
    /// [`SimError::UnknownLink`].
    pub fn set_link_auto_restore(&mut self, id: SimLinkId, restore: bool) -> Result<(), SimError> {
        let pair = self.pair(id)?;
        for (node, link) in [(pair.a, pair.link_a), (pair.b, pair.link_b)] {
            if let Some(held) = self.nodes.get_mut(node) {
                on_engine!(&mut held.engine.inner, engine => {
                    engine.set_link_auto_restore(link, restore);
                });
            }
        }
        Ok(())
    }

    /// Allume ou éteint aux deux extrémités de `id` le renvoi des alertes `Flash`
    /// ([`mx_engine::Engine::set_link_flash_repeat`]). Éteint par défaut.
    ///
    /// # Errors
    ///
    /// [`SimError::UnknownLink`].
    pub fn set_link_flash_repeat(&mut self, id: SimLinkId, repeat: bool) -> Result<(), SimError> {
        let pair = self.pair(id)?;
        for (node, link) in [(pair.a, pair.link_a), (pair.b, pair.link_b)] {
            if let Some(held) = self.nodes.get_mut(node) {
                on_engine!(&mut held.engine.inner, engine => {
                    engine.set_link_flash_repeat(link, repeat);
                });
            }
        }
        Ok(())
    }

    /// Coupe ou rétablit `id` sans que les moteurs le sachent : tant qu'il est coupé, toute trame
    /// qui arrive à l'un des deux bouts est perdue, et aucun `LinkDown` n'est remis.
    ///
    /// # Errors
    ///
    /// [`SimError::UnknownLink`].
    pub fn set_link_muted(&mut self, id: SimLinkId, muted: bool) -> Result<(), SimError> {
        let pair = self.pair(id)?;
        for index in [pair.wire_a, pair.wire_b] {
            if let Some(wire) = self.wires.get_mut(index) {
                wire.muted = muted;
            }
        }
        Ok(())
    }

    /// Coupe la liaison active entre `a` et `b`, écarte les trames en vol ou en attente et
    /// remet `LinkDown` aux deux moteurs. Quand plusieurs liens relient la paire, c'est le
    /// premier actif.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] si `a` ou `b` n'existe pas ; [`SimError::NoSuchLink`] si aucun
    /// lien actif ne relie `a` et `b` ; [`SimError::Engine`].
    pub fn disconnect(&mut self, a: usize, b: usize) -> Result<(), SimError> {
        let id = self.find_pair(a, b, true)?;
        self.disconnect_link(id)
    }

    /// Coupe ce lien seul, les autres liens de la paire restent actifs.
    ///
    /// # Errors
    ///
    /// [`SimError::UnknownLink`] ; [`SimError::NoSuchLink`] si le lien est déjà coupé ;
    /// [`SimError::Engine`].
    pub fn disconnect_link(&mut self, id: SimLinkId) -> Result<(), SimError> {
        let pair = self.pair(id)?;
        if !self.is_up(&pair) {
            return Err(SimError::NoSuchLink {
                from: pair.a,
                to: pair.b,
            });
        }
        for index in [pair.wire_a, pair.wire_b] {
            let discarded = self
                .wires
                .get_mut(index)
                .and_then(|wire| wire.link.take())
                .map(SimLink::into_undelivered)
                .unwrap_or_default();
            let channel = self.wires.get(index).and_then(|wire| self.channel_of(wire));
            let owed = match channel.and_then(|channel| self.channels.get_mut(channel.0)) {
                Some(Medium::Radio(held)) => held.cut(PathId(index)),
                _ => Vec::new(),
            };
            for frame in discarded.into_iter().chain(owed) {
                self.count(index, |counts| &mut counts.discarded, frame.bytes.len());
            }
        }
        self.apply(pair.a, Event::LinkDown { link: pair.link_a })?;
        self.apply(pair.b, Event::LinkDown { link: pair.link_b })?;
        self.note_link(pair.a, false);
        self.note_link(pair.b, false);
        Ok(())
    }

    /// Rétablit une liaison coupée entre `a` et `b` avec les mêmes identifiants de lien et de
    /// nouveaux paramètres, puis remet `LinkUp` aux deux moteurs. Quand plusieurs liens sont
    /// coupés, c'est le premier.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] si `a` ou `b` n'existe pas ; [`SimError::NoSuchLink`] si aucun
    /// lien coupé ne relie `a` et `b` ; [`SimError::Engine`].
    pub fn reconnect(&mut self, a: usize, b: usize, params: LinkParams) -> Result<(), SimError> {
        let id = self.find_pair(a, b, false)?;
        self.reconnect_link(id, params)
    }

    /// Rétablit ce lien seul.
    ///
    /// # Errors
    ///
    /// [`SimError::UnknownLink`] ; [`SimError::NoSuchLink`] si le lien est actif ;
    /// [`SimError::Engine`] ; [`SimError::Channel`] si le lien est sur un canal à débit, qui
    /// demande un débit : le rétablir par [`Simulation::reconnect_link_with_profiles`].
    pub fn reconnect_link(&mut self, id: SimLinkId, params: LinkParams) -> Result<(), SimError> {
        self.reconnect_link_with_profiles(
            id,
            params,
            LinkProfile::default(),
            LinkProfile::default(),
        )
    }

    /// Rétablit ce lien avec un profil par sens, dans l'ordre de [`Simulation::connect_with_profiles`].
    ///
    /// # Errors
    ///
    /// Comme [`Simulation::reconnect_link`], plus [`SimError::Asleep`] si une extrémité est en
    /// veille, et [`SimError::Channel`] si le lien est sur un canal et qu'un profil n'y est pas
    /// admis.
    pub fn reconnect_link_with_profiles(
        &mut self,
        id: SimLinkId,
        params: LinkParams,
        forward: LinkProfile,
        backward: LinkProfile,
    ) -> Result<(), SimError> {
        let pair = self.pair(id)?;
        if self.is_up(&pair) {
            return Err(SimError::NoSuchLink {
                from: pair.a,
                to: pair.b,
            });
        }
        self.ensure_awake(pair.a)?;
        self.ensure_awake(pair.b)?;
        let [forward, backward] = match pair.channel {
            Some(channel) => self.admit(channel, [forward, backward])?,
            None => [forward, backward],
        };
        for (wire, profile) in [(pair.wire_a, forward), (pair.wire_b, backward)] {
            if let Some(wire) = self.wires.get_mut(wire) {
                wire.link = Some(SimLink::with_profile(params, profile));
            }
        }
        self.link_up(pair.a, pair.link_a)?;
        self.link_up(pair.b, pair.link_b)
    }

    fn find_pair(&self, a: usize, b: usize, want_up: bool) -> Result<SimLinkId, SimError> {
        for node in [a, b] {
            if node >= self.nodes.len() {
                return Err(SimError::NoSuchNode(node));
            }
        }
        self.by_nodes
            .get(&(a.min(b), a.max(b)))
            .and_then(|ids| {
                ids.iter().copied().find(|&index| {
                    self.pairs
                        .get(index)
                        .is_some_and(|pair| self.is_up(pair) == want_up)
                })
            })
            .map(SimLinkId)
            .ok_or(SimError::NoSuchLink { from: a, to: b })
    }

    fn new_link(&self, node: usize) -> Result<LinkId, SimError> {
        let count = self
            .nodes
            .get(node)
            .ok_or(SimError::NoSuchNode(node))?
            .outbound
            .len();
        u32::try_from(count)
            .map(LinkId)
            .map_err(|_| SimError::TooManyLinks(count))
    }

    fn attach(
        &mut self,
        from: usize,
        from_link: LinkId,
        to: usize,
        to_link: LinkId,
        link: SimLink,
    ) -> usize {
        let wire = self.wires.len();
        self.wires.push(Wire {
            to_node: to,
            to_link,
            from_node: from,
            from_link,
            pair: self.pairs.len(),
            link: Some(link),
            counts: WireCounts::default(),
            muted: false,
        });
        if let Some(node) = self.nodes.get_mut(from) {
            node.outbound.insert(from_link, wire);
        }
        wire
    }

    /// Remet une écriture de l'hôte au moteur du nœud, à l'instant virtuel courant.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] ; [`SimError::Asleep`] si le nœud est en veille ;
    /// [`SimError::Engine`] si le moteur refuse l'écriture.
    pub fn write(&mut self, node: usize, write: LocalWrite) -> Result<(), SimError> {
        self.ensure_awake(node)?;
        let at = self.host_time(node, self.now)?;
        self.apply(node, Event::LocalWrite { write, now: at })
    }

    /// Fait écrire par `node` l'enrôlement de `target`, qui part sur ses liens.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] ; [`SimError::Engine`] si `node` ne détient pas la clé de
    /// l'administrateur (le moteur refuse alors l'écriture sous `_mx`).
    pub fn enrol(&mut self, node: usize, target: &PublicKey) -> Result<(), SimError> {
        let (entity, payload) = mx_registry::enrolment(THEATRE, target)?;
        self.write(
            node,
            LocalWrite {
                entity,
                priority: Priority::Flash,
                payload,
            },
        )
    }

    /// Fait écrire par `node` l'enrôlement de `target` expirant à `expires_at`, qui part sur
    /// ses liens.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] ; [`SimError::Engine`] si `node` ne détient pas la clé de
    /// l'administrateur.
    pub fn enrol_with_expiry(
        &mut self,
        node: usize,
        target: &PublicKey,
        expires_at: Hlc,
    ) -> Result<(), SimError> {
        let (entity, payload) = mx_registry::enrolment_with_expiry(THEATRE, target, expires_at)?;
        self.write(
            node,
            LocalWrite {
                entity,
                priority: Priority::Flash,
                payload,
            },
        )
    }

    /// Fait écrire par `node` la révocation de `target` à l'horizon `horizon`, qui part sur ses
    /// liens.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] ; [`SimError::Engine`] si `node` ne détient pas la clé de
    /// l'administrateur (le moteur refuse alors l'écriture sous `_mx`).
    pub fn revoke(
        &mut self,
        node: usize,
        target: &PublicKey,
        horizon: Hlc,
    ) -> Result<(), SimError> {
        let (entity, payload) = mx_registry::revocation(THEATRE, target, horizon)?;
        self.write(
            node,
            LocalWrite {
                entity,
                priority: Priority::Flash,
                payload,
            },
        )
    }

    /// Fait écrire par `node` l'octroi à `target` du préfixe relatif `prefix`, qui part sur
    /// ses liens.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] ; [`SimError::Engine`] si `node` ne détient pas la clé de
    /// l'administrateur.
    pub fn grant_acl(
        &mut self,
        node: usize,
        target: &PublicKey,
        prefix: &EntityPrefix,
    ) -> Result<(), SimError> {
        let (entity, payload) = mx_registry::acl_grant(THEATRE, target, prefix)?;
        self.write(
            node,
            LocalWrite {
                entity,
                priority: Priority::Flash,
                payload,
            },
        )
    }

    /// Fait écrire par `node` le retrait du préfixe `prefix` pour `target` à l'horizon
    /// `horizon`, qui part sur ses liens.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] ; [`SimError::Engine`] si `node` ne détient pas la clé de
    /// l'administrateur.
    pub fn revoke_acl(
        &mut self,
        node: usize,
        target: &PublicKey,
        prefix: &EntityPrefix,
        horizon: Hlc,
    ) -> Result<(), SimError> {
        let (entity, payload) = mx_registry::acl_retraction(THEATRE, target, prefix, horizon)?;
        self.write(
            node,
            LocalWrite {
                entity,
                priority: Priority::Flash,
                payload,
            },
        )
    }

    /// Remet à `node` une trame venue de hors de la simulation, par son lien `link`, émise par
    /// le voisin `peer`, à l'instant virtuel courant.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] ; [`SimError::Engine`].
    pub fn inject(
        &mut self,
        node: usize,
        link: LinkId,
        peer: NodeId,
        frame: Frame,
    ) -> Result<(), SimError> {
        if node >= self.nodes.len() {
            return Err(SimError::NoSuchNode(node));
        }
        let now = self.now;
        let at = self.host_time(node, now)?;
        if self.ensure_awake(node).is_err() {
            self.trace.push(TraceEntry::LostAsleep {
                at: now,
                node,
                link,
                len: frame.bytes.len(),
            });
            return Ok(());
        }
        self.trace.push(TraceEntry::Delivered {
            at: now,
            node,
            link,
            len: frame.bytes.len(),
        });
        self.apply(
            node,
            Event::FrameReceived {
                from: link,
                peer,
                frame,
                now: at,
            },
        )
    }

    /// Remet un `Tick` au moteur du nœud à l'instant virtuel courant.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] ; [`SimError::Asleep`] si le nœud est en veille ;
    /// [`SimError::Engine`] si le moteur échoue.
    pub fn tick(&mut self, node: usize) -> Result<(), SimError> {
        self.ensure_awake(node)?;
        let now = self.now;
        let at = self.host_time(node, now)?;
        self.trace.push(TraceEntry::Ticked { at: now, node });
        self.apply(node, Event::Tick { now: at })
    }

    fn ensure_awake(&self, node: usize) -> Result<(), SimError> {
        let held = self.nodes.get(node).ok_or(SimError::NoSuchNode(node))?;
        if held.clock.is_asleep(self.now) {
            return Err(SimError::Asleep(node));
        }
        Ok(())
    }

    /// Remet un `Tick` à tous les moteurs éveillés à l'instant virtuel courant.
    ///
    /// # Errors
    ///
    /// [`SimError::Engine`] si un moteur échoue.
    pub fn tick_all(&mut self) -> Result<(), SimError> {
        for node in 0..self.nodes.len() {
            if self.ensure_awake(node).is_ok() {
                self.tick(node)?;
            }
        }
        Ok(())
    }

    /// Fait avancer le temps virtuel jusqu'à `until` en livrant, dans l'ordre, les trames
    /// qui arrivent au plus tard à cet instant, et en remettant un `Tick` à chaque moteur dont
    /// l'échéance est atteinte (après les livraisons du même instant), y compris, si
    /// [`Simulation::with_periodic_reconciliation`] est actif, à l'échéance périodique de
    /// chaque nœud qui a un lien actif.
    ///
    /// # Errors
    ///
    /// [`SimError::Engine`] si un moteur échoue.
    pub fn run_until(&mut self, until: UnixMillis) -> Result<(), SimError> {
        while let Some(at) = self.next_wake().filter(|at| at.0 <= until.0) {
            self.step_to(at, self.periodic)?;
        }
        self.now = UnixMillis(self.now.0.max(until.0));
        Ok(())
    }

    /// Active l'échéance périodique de réconciliation : chaque nœud qui a un lien actif reçoit
    /// un `Tick` toutes les `sync_period` de sa propre horloge murale.
    #[must_use]
    pub fn with_periodic_reconciliation(mut self) -> Self {
        self.periodic = true;
        self
    }

    /// Nombre de tours de réconciliation après lequel [`Simulation::run_until_idle`] renonce
    /// (256 par défaut).
    #[must_use]
    pub fn with_max_reconcile_rounds(mut self, rounds: u32) -> Self {
        self.max_rounds = rounds;
        self
    }

    /// Fait avancer le temps virtuel jusqu'à ce qu'aucune trame ne soit plus en vol et
    /// qu'aucun moteur n'ait d'échéance.
    ///
    /// Avec la réconciliation périodique, `Ok` signifie « plus rien de nouveau n'arrive », jamais
    /// « les nœuds ont convergé » : l'appelant compare les journaux. Un tour donne chaque nœud son
    /// `Tick` périodique, puis laisse finir les échanges. Un lien est confirmé par un tour où des
    /// trames lui ont été livrées sans qu'aucune soit perdue, refusée par une file ni arrivée sur un
    /// nœud en veille, et sans insertion d'opération. Les liens confirmés s'accumulent d'un tour à
    /// l'autre ; seule une insertion les efface tous. Le tour s'arrête quand tous les liens actifs
    /// sont confirmés. Une réconciliation que le moteur interrompt de lui-même (budget de messages
    /// par `Tick`) peut ainsi donner `Ok` avant la fin ; un écart qui ne peut pas se résorber donne
    /// `Ok`.
    ///
    /// # Errors
    ///
    /// [`SimError::Engine`] si un moteur échoue ; [`SimError::NotQuiescent`] si aucun tour n'est
    /// calme après le nombre de tours permis.
    pub fn run_until_idle(&mut self) -> Result<(), SimError> {
        let mut rounds = 0;
        let mut confirmed = BTreeSet::new();
        loop {
            while let Some(at) = self.next_event_wake() {
                self.step_to(at, false)?;
            }
            if !self.periodic || self.next_periodic().is_none() {
                return Ok(());
            }
            if rounds >= self.max_rounds {
                return Err(SimError::NotQuiescent { rounds });
            }
            rounds += 1;
            let mark = self.trace.len();
            let mut pending: BTreeSet<usize> = (0..self.nodes.len())
                .filter(|&node| {
                    self.nodes
                        .get(node)
                        .is_some_and(|held| held.sync_due.is_some())
                })
                .collect();
            while !pending.is_empty() {
                let Some(at) = self.next_wake() else { break };
                for node in self.step_to(at, true)? {
                    pending.remove(&node);
                }
            }
            while let Some(at) = self.next_event_wake() {
                self.step_to(at, false)?;
            }
            self.confirm(mark, &mut confirmed);
            if self.all_confirmed(&confirmed) {
                return Ok(());
            }
        }
    }

    fn pair_of(&self, node: usize, link: LinkId) -> Option<usize> {
        let wire = *self.nodes.get(node)?.outbound.get(&link)?;
        self.wires.get(wire).map(|wire| wire.pair)
    }

    fn confirm(&self, mark: usize, confirmed: &mut BTreeSet<usize>) {
        let mut seen: BTreeMap<usize, (bool, bool)> = BTreeMap::new();
        for entry in self.trace.iter().skip(mark) {
            match entry {
                TraceEntry::Ingested {
                    ingestion: Ingestion::Inserted(_),
                    ..
                } => {
                    confirmed.clear();
                    return;
                }
                TraceEntry::Delivered { node, link, .. } => {
                    if let Some(pair) = self.pair_of(*node, *link) {
                        seen.entry(pair).or_default().0 = true;
                    }
                }
                TraceEntry::Lost { node, link, .. }
                | TraceEntry::Dropped { node, link, .. }
                | TraceEntry::LostAsleep { node, link, .. } => {
                    if let Some(pair) = self.pair_of(*node, *link) {
                        seen.entry(pair).or_default().1 = true;
                    }
                }
                _ => {}
            }
        }
        confirmed.extend(
            seen.into_iter()
                .filter(|(_, (delivered, bad))| *delivered && !*bad)
                .map(|(pair, _)| pair),
        );
    }

    fn all_confirmed(&self, confirmed: &BTreeSet<usize>) -> bool {
        self.pairs.iter().enumerate().all(|(index, pair)| {
            let periodic = [pair.a, pair.b].iter().any(|&node| {
                self.nodes
                    .get(node)
                    .is_some_and(|held| held.sync_due.is_some())
            });
            !self.is_up(pair) || !periodic || confirmed.contains(&index)
        })
    }

    fn next_delivery(&self) -> Option<Millis> {
        self.wires
            .iter()
            .filter_map(|wire| wire.link.as_ref().and_then(SimLink::next_delivery))
            .min()
    }

    fn next_ready(&self) -> Option<UnixMillis> {
        self.wires
            .iter()
            .filter_map(|wire| {
                let ready = wire.link.as_ref()?.next_ready()?;
                let at = UnixMillis(START.0.saturating_add(ready.0));
                let node = self.nodes.get(wire.from_node)?;
                Some(node.clock.awake_at(at))
            })
            .min()
    }

    /// Prochain début d'émission sur un canal partagé.
    fn next_emission(&self) -> Option<UnixMillis> {
        (0..self.channels.len())
            .filter_map(|index| {
                let held = self.channels.get(index)?;
                let links = self
                    .wires
                    .iter()
                    .filter(|wire| self.channel_of(wire) == Some(SimChannelId(index)))
                    .filter_map(|wire| Some((Station(wire.from_node), wire.link.as_ref()?)));
                match held {
                    Medium::Plain(held) => held.next_start(links.map(|(_, link)| link)),
                    Medium::Radio(held) => held.next_start(links),
                }
            })
            .map(|at| UnixMillis(START.0.saturating_add(at.0).max(self.now.0)))
            .min()
    }

    fn channel_of(&self, wire: &Wire) -> Option<SimChannelId> {
        self.pairs.get(wire.pair).and_then(|pair| pair.channel)
    }

    fn next_event_wake(&self) -> Option<UnixMillis> {
        let delivery = self
            .next_delivery()
            .map(|at| UnixMillis(START.0.saturating_add(at.0)));
        let ready = self.next_ready();
        let now = self.now;
        let deadline = self
            .nodes
            .iter()
            .filter_map(|node| {
                let wall = node.engine.next_deadline()?;
                let at = node.clock.global_for_wall(wall, now)?;
                Some(node.clock.awake_at(at))
            })
            .min();
        delivery
            .into_iter()
            .chain(ready)
            .chain(deadline)
            .chain(self.next_emission())
            .min()
    }

    fn next_periodic(&self) -> Option<UnixMillis> {
        if !self.periodic {
            return None;
        }
        let now = self.now;
        self.nodes
            .iter()
            .filter_map(|node| {
                let at = node.clock.global_for_wall(node.sync_due?, now)?;
                Some(node.clock.awake_at(at))
            })
            .min()
    }

    fn next_wake(&self) -> Option<UnixMillis> {
        self.next_event_wake()
            .into_iter()
            .chain(self.next_periodic())
            .min()
    }

    fn step_to(&mut self, at: UnixMillis, with_periodic: bool) -> Result<Vec<usize>, SimError> {
        self.now = UnixMillis(self.now.0.max(at.0));
        self.deliver_due()?;
        self.deliver_ready()?;
        let periodic = self.tick_due(with_periodic)?;
        // Après les `Tick` : deux trames soumises dans le même pas sont départagées par le
        // tourniquet, pas par l'ordre dans lequel les nœuds sont traités.
        self.start_emissions()?;
        Ok(periodic)
    }

    fn start_emissions(&mut self) -> Result<(), SimError> {
        for index in 0..self.channels.len() {
            let channel = SimChannelId(index);
            if self.radio_of(channel).is_some() {
                while let Some(sent) = self.start_on_radio(channel) {
                    self.record_transmission(sent);
                }
            } else {
                while let Some((wire, emission)) = self.start_on(channel) {
                    self.record_emission(wire, emission)?;
                }
            }
        }
        Ok(())
    }

    /// Fait commencer l'émission due sur ce canal, et rend son fil.
    fn start_on(&mut self, channel: SimChannelId) -> Option<(usize, Emission)> {
        let now = link_time(self.now);
        let pairs = &self.pairs;
        let (indices, mut links): (Vec<usize>, Vec<(Station, &mut SimLink)>) = self
            .wires
            .iter_mut()
            .enumerate()
            .filter(|(_, wire)| pairs.get(wire.pair).and_then(|pair| pair.channel) == Some(channel))
            .filter_map(|(index, wire)| {
                let station = Station(wire.from_node);
                wire.link.as_mut().map(|link| (index, (station, link)))
            })
            .unzip();
        let Medium::Plain(held) = self.channels.get_mut(channel.0)? else {
            return None;
        };
        let emission = held.start(now, &mut links)?;
        indices.get(emission.position).map(|&wire| (wire, emission))
    }

    fn start_on_radio(&mut self, channel: SimChannelId) -> Option<Transmission> {
        let now = link_time(self.now);
        let (pairs, nodes, at) = (&self.pairs, &self.nodes, self.now);
        let mut paths: Vec<Path<'_>> = self
            .wires
            .iter_mut()
            .enumerate()
            .filter(|(_, wire)| pairs.get(wire.pair).and_then(|pair| pair.channel) == Some(channel))
            .filter_map(|(index, wire)| {
                let listening = nodes
                    .get(wire.to_node)
                    .is_some_and(|held| !held.clock.is_asleep(at));
                Some(Path {
                    id: PathId(index),
                    from: Station(wire.from_node),
                    to: Station(wire.to_node),
                    listening,
                    link: wire.link.as_mut()?,
                })
            })
            .collect();
        let Medium::Radio(held) = self.channels.get_mut(channel.0)? else {
            return None;
        };
        held.start(now, &mut paths, &mut self.rng)
    }

    fn record_transmission(&mut self, sent: Transmission) {
        let (at, len) = (self.now, sent.len);
        let repeated = sent.kind == TransmissionKind::Repetition;
        if repeated {
            self.trace.push(TraceEntry::Repeated {
                at,
                node: sent.by.0,
                len,
            });
        }
        let Some(wire) = self.wires.get_mut(sent.path.0) else {
            return;
        };
        let (node, link) = (wire.from_node, wire.from_link);
        if sent.lost {
            wire.counts.queued.remove(len);
            wire.counts.lost.add(len);
            self.trace.push(TraceEntry::Lost {
                at,
                node,
                link,
                len,
            });
        } else if !repeated {
            self.trace.push(TraceEntry::Sent {
                at,
                node,
                link,
                len,
            });
        }
    }

    fn record_emission(&mut self, index: usize, emission: Emission) -> Result<(), SimError> {
        let Some(wire) = self.wires.get_mut(index) else {
            return Ok(());
        };
        let (at, node, link, len) = (self.now, wire.from_node, wire.from_link, emission.len);
        let entry = match emission.sent {
            Sent::Queued(_) => TraceEntry::Sent {
                at,
                node,
                link,
                len,
            },
            Sent::Lost => {
                wire.counts.queued.remove(len);
                wire.counts.lost.add(len);
                TraceEntry::Lost {
                    at,
                    node,
                    link,
                    len,
                }
            }
            other => return Err(SimError::UnknownSendOutcome(other)),
        };
        self.trace.push(entry);
        Ok(())
    }

    fn deliver_ready(&mut self) -> Result<(), SimError> {
        let now = link_time(self.now);
        for index in 0..self.wires.len() {
            let Some((from_node, from_link)) = self
                .wires
                .get(index)
                .map(|wire| (wire.from_node, wire.from_link))
            else {
                continue;
            };
            if self
                .nodes
                .get(from_node)
                .is_some_and(|held| held.clock.is_asleep(self.now))
            {
                continue;
            }
            let bytes = self
                .wires
                .get_mut(index)
                .and_then(|wire| wire.link.as_mut())
                .map_or(0, |link| link.drain_ready(now));
            if bytes == 0 {
                continue;
            }
            let at = self.host_time(from_node, self.now)?;
            self.apply(
                from_node,
                Event::LinkReady {
                    link: from_link,
                    bytes: ReleasedBytes(bytes),
                    now: at,
                },
            )?;
        }
        Ok(())
    }

    fn tick_due(&mut self, with_periodic: bool) -> Result<Vec<usize>, SimError> {
        let now = self.now;
        let mut periodic = Vec::new();
        for node in 0..self.nodes.len() {
            let Some(held) = self.nodes.get_mut(node) else {
                continue;
            };
            if held.clock.is_asleep(now) {
                continue;
            }
            let wall = held.clock.wall(now).0;
            let engine_due = held
                .engine
                .next_deadline()
                .is_some_and(|deadline| deadline.0 <= wall);
            let periodic_due = with_periodic && held.sync_due.is_some_and(|due| due.0 <= wall);
            if periodic_due {
                held.sync_due = held
                    .sync_period
                    .map(|period| UnixMillis(wall.saturating_add(period.0.max(1))));
                periodic.push(node);
            }
            if engine_due || periodic_due {
                self.tick(node)?;
            }
        }
        Ok(periodic)
    }

    fn deliver_due(&mut self) -> Result<(), SimError> {
        let now = link_time(self.now);
        for index in 0..self.wires.len() {
            let from_node = self.wires.get(index).map(|wire| wire.from_node);
            let Some(wire) = self.wires.get_mut(index) else {
                continue;
            };
            let (node, link) = (wire.to_node, wire.to_link);
            let peer = from_node
                .and_then(|from_node| self.nodes.get(from_node))
                .map_or(NodeId([0; 32]), |node| NodeId(node.key.0));
            let (muted, from_link) = (wire.muted, wire.from_link);
            let Some(link_sim) = wire.link.as_mut() else {
                continue;
            };
            let delivered = link_sim.deliver_due(now);
            let asleep = self
                .nodes
                .get(node)
                .is_some_and(|held| held.clock.is_asleep(self.now));
            let at = self.host_time(node, self.now)?;
            for frame in delivered {
                let len = frame.bytes.len();
                if muted {
                    // Comme toute perte : hors de `queued`, et tracée chez l'émetteur.
                    if let Some(wire) = self.wires.get_mut(index) {
                        wire.counts.queued.remove(len);
                        wire.counts.lost.add(len);
                        self.trace.push(TraceEntry::Lost {
                            at: self.now,
                            node: wire.from_node,
                            link: from_link,
                            len,
                        });
                    }
                    continue;
                }
                if asleep {
                    self.count(index, |counts| &mut counts.lost_asleep, len);
                    self.trace.push(TraceEntry::LostAsleep {
                        at: self.now,
                        node,
                        link,
                        len: frame.bytes.len(),
                    });
                    continue;
                }
                self.count(index, |counts| &mut counts.delivered, len);
                self.trace.push(TraceEntry::Delivered {
                    at: self.now,
                    node,
                    link,
                    len: frame.bytes.len(),
                });
                let event = Event::FrameReceived {
                    from: link,
                    peer,
                    frame,
                    now: at,
                };
                self.apply(node, event)?;
            }
        }
        Ok(())
    }

    fn apply(&mut self, node: usize, event: Event) -> Result<(), SimError> {
        let held = self.nodes.get_mut(node).ok_or(SimError::NoSuchNode(node))?;
        held.revision = held.revision.saturating_add(1);
        let output = held.engine.handle(event)?;
        self.record(node, output)?;
        self.observe_journal(node)
    }

    /// Commence à observer : marque l'état initial de chaque journal.
    pub(crate) fn observe(&mut self) -> Result<(), SimError> {
        let mut observer = observe::Observer::new(self.nodes.len());
        for (index, node) in self.nodes.iter().enumerate() {
            observer
                .refresh(index, node.engine.store())
                .map_err(|error| SimError::Engine(EngineError::Store(error)))?;
        }
        observer.report(self.trace.len(), self.now);
        self.observer = Some(observer);
        Ok(())
    }

    fn observe_journal(&mut self, node: usize) -> Result<(), SimError> {
        let (Some(observer), Some(held)) = (self.observer.as_mut(), self.nodes.get(node)) else {
            return Ok(());
        };
        observer
            .refresh(node, held.engine.store())
            .map_err(|error| SimError::Engine(EngineError::Store(error)))?;
        observer.report(self.trace.len(), self.now);
        Ok(())
    }

    pub(crate) fn mark(&mut self, mark: observe::Mark) {
        if let Some(observer) = self.observer.as_mut() {
            observer.mark(self.trace.len(), self.now, mark);
        }
    }

    pub(crate) fn take_marks(&mut self) -> Vec<observe::Placed> {
        self.observer
            .take()
            .map(|observer| observer.marks)
            .unwrap_or_default()
    }

    fn record(&mut self, node: usize, output: Output) -> Result<(), SimError> {
        let at = self.now;
        for ingestion in output.ingestions {
            self.trace.push(TraceEntry::Ingested {
                at,
                node,
                ingestion,
            });
        }
        for action in output.actions {
            match action {
                Action::Publish(update) => {
                    self.trace.push(TraceEntry::Published {
                        at,
                        node,
                        entity: update.entity.clone(),
                        hlc: update.hlc,
                    });
                    if let Some(host) = self.nodes.get_mut(node) {
                        host.states
                            .insert(update.entity.clone(), update.value.clone());
                        host.published.push(update);
                    }
                }
                Action::Retract(entity) => {
                    self.trace.push(TraceEntry::Retracted {
                        at,
                        node,
                        entity: entity.clone(),
                    });
                    if let Some(host) = self.nodes.get_mut(node) {
                        host.states.remove(&entity);
                    }
                }
                Action::Secured(op) => {
                    self.trace.push(TraceEntry::Secured { at, node, op });
                }
                Action::Unsecured(op) => {
                    self.trace.push(TraceEntry::Unsecured { at, node, op });
                }
                Action::WriteBlocked { entity, op, author } => {
                    self.trace.push(TraceEntry::WriteBlocked {
                        at,
                        node,
                        entity,
                        op,
                        author,
                    });
                }
                Action::Equivocation(proof) => {
                    self.trace
                        .push(TraceEntry::Equivocation { at, node, proof });
                }
                Action::ClockFault(fault) => {
                    self.trace.push(TraceEntry::ClockFault { at, node, fault });
                }
                Action::Send { to, frame } => self.send(node, to, frame)?,
                other => return Err(SimError::UnknownAction(other)),
            }
        }
        Ok(())
    }

    fn send(&mut self, node: usize, link: LinkId, frame: Frame) -> Result<(), SimError> {
        let at = self.now;
        let len = frame.bytes.len();
        if frame.bytes.first() == Some(&TYPE_REGISTRY_FINGERPRINT) {
            if let Ok(FrameBody::RegistryFingerprint(fingerprint)) = decode_frame(&frame) {
                if let Some(host) = self.nodes.get_mut(node) {
                    host.fingerprint = Some(fingerprint);
                }
            }
        }
        let index = self
            .nodes
            .get(node)
            .and_then(|node| node.outbound.get(&link))
            .copied();
        let Some(index) = index else {
            return Ok(());
        };
        self.count(index, |counts| &mut counts.emitted, len);
        let channel = self.wires.get(index).and_then(|wire| self.channel_of(wire));
        let Some(link_sim) = self
            .wires
            .get_mut(index)
            .and_then(|wire| wire.link.as_mut())
        else {
            self.count(index, |counts| &mut counts.refused_cut, len);
            return Ok(());
        };
        let sent = match channel.and_then(|channel| self.channels.get_mut(channel.0)) {
            Some(Medium::Plain(held)) => {
                held.submit(link_sim, link_time(at), frame, &mut self.rng)?
            }
            Some(Medium::Radio(held)) => {
                held.submit(link_sim, link_time(at), frame, &mut self.rng)?
            }
            None => link_sim.send(link_time(at), frame, &mut self.rng),
        };
        if sent == Sent::Waiting {
            self.count(index, |counts| &mut counts.queued, len);
            return Ok(());
        }
        let (entry, pick): (TraceEntry, fn(&mut WireCounts) -> &mut Flow) = match sent {
            Sent::Queued(_) => (
                TraceEntry::Sent {
                    at,
                    node,
                    link,
                    len,
                },
                |counts| &mut counts.queued,
            ),
            Sent::Lost => (
                TraceEntry::Lost {
                    at,
                    node,
                    link,
                    len,
                },
                |counts| &mut counts.lost,
            ),
            Sent::Dropped => (
                TraceEntry::Dropped {
                    at,
                    node,
                    link,
                    len,
                },
                |counts| &mut counts.dropped,
            ),
            other => return Err(SimError::UnknownSendOutcome(other)),
        };
        self.count(index, pick, len);
        self.trace.push(entry);
        Ok(())
    }
}
