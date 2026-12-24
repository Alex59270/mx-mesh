//! Simulation déterministe : exécuteur à temps virtuel et graine unique, N moteurs reliés par
//! des liaisons simulées. Même scénario et même graine donnent la même trace.
//!
//! Hors cœur ; non réexporté par la façade `matrix`.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use crate::clock::NodeClock;

use mx_core::{
    CodecError, EntityName, EntityPrefix, EquivocationProof, Hlc, Millis, NameError, NodeId, OpId,
    Operation, OperationError, Priority, PublicKey, UnixMillis, VerifiedOp,
};
use mx_crypto::{open, seal, Ed25519Signer, OpenError, SealError};
use mx_custody::{CustodyError, GuardFactor, RetransmitConfig, StaticPolicy};
use mx_engine::{
    decode_frame, Action, ClockFault, Engine, EngineConfig, EngineError, Event, FrameBody,
    HostTime, Ingestion, LinkId, Output,
};
use mx_ports::{AllowAll, EntityUpdate, Frame, LocalWrite, Signer};
use mx_registry::{Registry, RegistryConfig, RegistryError, RegistryFingerprint};
use mx_sched::TYPE_REGISTRY_FINGERPRINT;
use mx_store_mem::MemStore;
use mx_transport_sim::{LinkParams, LinkProfile, Random, Sent, SimLink, SplitMix64};

pub mod clock;
pub mod governance;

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
}

impl SimEngine {
    fn allow_all(engine: Engine<MemStore, Ed25519Signer, AllowAll>) -> Self {
        Self {
            inner: EngineKind::AllowAll(engine),
        }
    }

    fn registry(engine: Engine<MemStore, Ed25519Signer, Registry>) -> Self {
        Self {
            inner: EngineKind::Registry(engine),
        }
    }

    fn handle(&mut self, event: Event) -> Result<Output, EngineError> {
        match &mut self.inner {
            EngineKind::AllowAll(engine) => engine.handle(event),
            EngineKind::Registry(engine) => engine.handle(event),
        }
    }

    fn next_deadline(&self) -> Option<UnixMillis> {
        match &self.inner {
            EngineKind::AllowAll(engine) => engine.next_deadline(),
            EngineKind::Registry(engine) => engine.next_deadline(),
        }
    }

    #[must_use]
    pub fn store(&self) -> &MemStore {
        match &self.inner {
            EngineKind::AllowAll(engine) => engine.store(),
            EngineKind::Registry(engine) => engine.store(),
        }
    }

    #[must_use]
    pub fn is_secured(&self, op: &OpId) -> bool {
        match &self.inner {
            EngineKind::AllowAll(engine) => engine.is_secured(op),
            EngineKind::Registry(engine) => engine.is_secured(op),
        }
    }

    #[must_use]
    pub fn equivocations(&self, author: &PublicKey) -> u64 {
        match &self.inner {
            EngineKind::AllowAll(engine) => engine.equivocations(author),
            EngineKind::Registry(engine) => engine.equivocations(author),
        }
    }

    #[must_use]
    pub fn clock_anomalies(&self, author: &PublicKey) -> u64 {
        match &self.inner {
            EngineKind::AllowAll(engine) => engine.clock_anomalies(author),
            EngineKind::Registry(engine) => engine.clock_anomalies(author),
        }
    }

    #[must_use]
    pub fn deactivated(&self) -> u64 {
        match &self.inner {
            EngineKind::AllowAll(engine) => engine.deactivated(),
            EngineKind::Registry(engine) => engine.deactivated(),
        }
    }

    #[must_use]
    pub fn awaiting_recalc(&self) -> usize {
        match &self.inner {
            EngineKind::AllowAll(engine) => engine.awaiting_recalc(),
            EngineKind::Registry(engine) => engine.awaiting_recalc(),
        }
    }

    #[must_use]
    pub fn cached_states(&self) -> usize {
        match &self.inner {
            EngineKind::AllowAll(engine) => engine.cached_states(),
            EngineKind::Registry(engine) => engine.cached_states(),
        }
    }

    #[must_use]
    pub fn is_k_unreachable(&self) -> bool {
        match &self.inner {
            EngineKind::AllowAll(engine) => engine.is_k_unreachable(),
            EngineKind::Registry(engine) => engine.is_k_unreachable(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SimError {
    #[error("le nœud {0} n'existe pas")]
    NoSuchNode(usize),
    #[error("moteur : {0}")]
    Engine(#[from] EngineError),
    #[error("registre : {0}")]
    Registry(#[from] RegistryError),
    #[error("garde : {0}")]
    Custody(#[from] CustodyError),
    #[error("aucun lien entre les nœuds {from} et {to}")]
    NoSuchLink { from: usize, to: usize },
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
    Ingested {
        at: UnixMillis,
        node: usize,
        ingestion: Ingestion,
    },
    Ticked {
        at: UnixMillis,
        node: usize,
    },
}

#[derive(Debug)]
struct Wire {
    to_node: usize,
    to_link: LinkId,
    from_node: usize,
    link: Option<SimLink>,
}

/// Identifiant d'un lien entre deux nœuds, rendu par [`Simulation::connect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SimLinkId(usize);

#[derive(Debug, Clone, Copy)]
struct Pair {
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
    published: Vec<EntityUpdate>,
    states: BTreeMap<EntityName, Vec<u8>>,
    outbound: BTreeMap<LinkId, usize>,
    fingerprint: Option<RegistryFingerprint>,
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
    by_nodes: BTreeMap<(usize, usize), Vec<usize>>,
    trace: Vec<TraceEntry>,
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
                engine: SimEngine::allow_all(Engine::with_access(
                    MemStore::new(),
                    signer,
                    registry,
                    config,
                    policy,
                    AllowAll,
                )),
                key,
                clock: NodeClock::identity(),
                published: Vec::new(),
                states: BTreeMap::new(),
                outbound: BTreeMap::new(),
                fingerprint: None,
            });
        }
        Ok(Self {
            now: START,
            rng,
            nodes: built,
            wires: Vec::new(),
            pairs: Vec::new(),
            by_nodes: BTreeMap::new(),
            trace: Vec::new(),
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
            let engine = if fail_closed {
                SimEngine::registry(Engine::new(
                    MemStore::new(),
                    signer,
                    registry,
                    config,
                    policy,
                ))
            } else {
                SimEngine::allow_all(Engine::with_access(
                    MemStore::new(),
                    signer,
                    registry,
                    config,
                    policy,
                    AllowAll,
                ))
            };
            built.push(Node {
                engine,
                key,
                clock: node_clocks.remove(&index).unwrap_or_default(),
                published: Vec::new(),
                states: BTreeMap::new(),
                outbound: BTreeMap::new(),
                fingerprint: None,
            });
        }
        Ok(Self {
            now: START,
            rng,
            nodes: built,
            wires: Vec::new(),
            pairs: Vec::new(),
            by_nodes: BTreeMap::new(),
            trace: Vec::new(),
        })
    }

    #[must_use]
    pub fn now(&self) -> UnixMillis {
        self.now
    }

    fn host_time(&self, node: usize, now: UnixMillis) -> HostTime {
        self.nodes.get(node).map_or_else(
            || NodeClock::identity().host_time(now),
            |held| held.clock.host_time(now),
        )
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
    /// [`SimError::NoSuchNode`] si `a` ou `b` n'existe pas ; [`SimError::Engine`].
    pub fn connect_with_profiles(
        &mut self,
        a: usize,
        b: usize,
        params: LinkParams,
        forward: LinkProfile,
        backward: LinkProfile,
    ) -> Result<SimLinkId, SimError> {
        for node in [a, b] {
            if node >= self.nodes.len() {
                return Err(SimError::NoSuchNode(node));
            }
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
        self.link_up(a, link_a)?;
        self.link_up(b, link_b)?;
        Ok(id)
    }

    fn link_up(&mut self, node: usize, link: LinkId) -> Result<(), SimError> {
        let now = self.now;
        let at = self.host_time(node, now);
        self.apply(node, Event::LinkUp { link, now: at })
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

    /// Coupe la liaison active entre `a` et `b`, écarte les trames en vol et remet `LinkDown`
    /// aux deux moteurs. Quand plusieurs liens relient la paire, c'est le premier actif.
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
        for wire in [pair.wire_a, pair.wire_b] {
            if let Some(wire) = self.wires.get_mut(wire) {
                wire.link = None;
            }
        }
        self.apply(pair.a, Event::LinkDown { link: pair.link_a })?;
        self.apply(pair.b, Event::LinkDown { link: pair.link_b })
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
    /// [`SimError::Engine`].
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
    /// Comme [`Simulation::reconnect_link`].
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
            link: Some(link),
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
    /// [`SimError::NoSuchNode`] ; [`SimError::Engine`] si le moteur refuse l'écriture.
    pub fn write(&mut self, node: usize, write: LocalWrite) -> Result<(), SimError> {
        let now = self.now;
        self.apply(
            node,
            Event::LocalWrite {
                write,
                now: self.host_time(node, now),
            },
        )?;
        self.apply(
            node,
            Event::Tick {
                now: self.host_time(node, now),
            },
        )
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
                now: self.host_time(node, now),
            },
        )
    }

    /// Remet un `Tick` au moteur du nœud à l'instant virtuel courant.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] ; [`SimError::Engine`] si le moteur échoue.
    pub fn tick(&mut self, node: usize) -> Result<(), SimError> {
        if node >= self.nodes.len() {
            return Err(SimError::NoSuchNode(node));
        }
        let now = self.now;
        self.trace.push(TraceEntry::Ticked { at: now, node });
        self.apply(
            node,
            Event::Tick {
                now: self.host_time(node, now),
            },
        )
    }

    /// Remet un `Tick` à tous les moteurs à l'instant virtuel courant.
    ///
    /// # Errors
    ///
    /// [`SimError::Engine`] si un moteur échoue.
    pub fn tick_all(&mut self) -> Result<(), SimError> {
        for node in 0..self.nodes.len() {
            self.tick(node)?;
        }
        Ok(())
    }

    /// Fait avancer le temps virtuel jusqu'à `until` en livrant, dans l'ordre, les trames
    /// qui arrivent au plus tard à cet instant, et en remettant un `Tick` à chaque moteur dont
    /// l'échéance est atteinte (après les livraisons du même instant).
    ///
    /// # Errors
    ///
    /// [`SimError::Engine`] si un moteur échoue.
    pub fn run_until(&mut self, until: UnixMillis) -> Result<(), SimError> {
        while let Some(at) = self.next_wake().filter(|at| at.0 <= until.0) {
            self.step_to(at)?;
        }
        self.now = UnixMillis(self.now.0.max(until.0));
        Ok(())
    }

    /// Fait avancer le temps virtuel jusqu'à ce qu'aucune trame ne soit plus en vol et
    /// qu'aucun moteur n'ait d'échéance.
    ///
    /// # Errors
    ///
    /// [`SimError::Engine`] si un moteur échoue.
    pub fn run_until_idle(&mut self) -> Result<(), SimError> {
        while let Some(at) = self.next_wake() {
            self.step_to(at)?;
        }
        Ok(())
    }

    fn next_delivery(&self) -> Option<Millis> {
        self.wires
            .iter()
            .filter_map(|wire| wire.link.as_ref().and_then(SimLink::next_delivery))
            .min()
    }

    fn next_wake(&self) -> Option<UnixMillis> {
        let delivery = self.next_delivery().map(|at| UnixMillis(at.0));
        let now = self.now;
        let deadline = self
            .nodes
            .iter()
            .filter_map(|node| {
                let wall = node.engine.next_deadline()?;
                node.clock.global_for_wall(wall, now)
            })
            .min();
        delivery.into_iter().chain(deadline).min()
    }

    fn step_to(&mut self, at: UnixMillis) -> Result<(), SimError> {
        self.now = UnixMillis(self.now.0.max(at.0));
        self.deliver_due()?;
        self.tick_due()
    }

    fn tick_due(&mut self) -> Result<(), SimError> {
        let now = self.now;
        for node in 0..self.nodes.len() {
            let due = self.nodes.get(node).is_some_and(|held| {
                held.engine
                    .next_deadline()
                    .is_some_and(|deadline| deadline.0 <= held.clock.wall(now).0)
            });
            if due {
                self.tick(node)?;
            }
        }
        Ok(())
    }

    fn deliver_due(&mut self) -> Result<(), SimError> {
        let now = Millis(self.now.0);
        for index in 0..self.wires.len() {
            let from_node = self.wires.get(index).map(|wire| wire.from_node);
            let Some(wire) = self.wires.get_mut(index) else {
                continue;
            };
            let (node, link) = (wire.to_node, wire.to_link);
            let peer = from_node
                .and_then(|from_node| self.nodes.get(from_node))
                .map_or(NodeId([0; 32]), |node| NodeId(node.key.0));
            let Some(link_sim) = wire.link.as_mut() else {
                continue;
            };
            let delivered = link_sim.deliver_due(now);
            for frame in delivered {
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
                    now: self.host_time(node, self.now),
                };
                self.apply(node, event)?;
            }
        }
        Ok(())
    }

    fn apply(&mut self, node: usize, event: Event) -> Result<(), SimError> {
        let output = self
            .nodes
            .get_mut(node)
            .ok_or(SimError::NoSuchNode(node))?
            .engine
            .handle(event)?;
        self.record(node, output)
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
        let wire = self
            .nodes
            .get(node)
            .and_then(|node| node.outbound.get(&link))
            .and_then(|&index| self.wires.get_mut(index));
        let Some(link_sim) = wire.and_then(|wire| wire.link.as_mut()) else {
            return Ok(());
        };
        let entry = match link_sim.send(Millis(at.0), frame, &mut self.rng) {
            Sent::Queued(_) => TraceEntry::Sent {
                at,
                node,
                link,
                len,
            },
            Sent::Lost => TraceEntry::Lost {
                at,
                node,
                link,
                len,
            },
            Sent::Dropped => TraceEntry::Dropped {
                at,
                node,
                link,
                len,
            },
            other => return Err(SimError::UnknownSendOutcome(other)),
        };
        self.trace.push(entry);
        Ok(())
    }
}
