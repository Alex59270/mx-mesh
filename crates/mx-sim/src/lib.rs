//! Simulation déterministe : exécuteur à temps virtuel et graine unique, N moteurs reliés par
//! des liaisons simulées. Même scénario et même graine donnent la même trace.
//!
//! Hors cœur ; non réexporté par la façade `matrix`.
#![forbid(unsafe_code)]

use mx_ports::AllowAll;
use std::collections::BTreeMap;

use mx_core::{
    CodecError, EntityName, EquivocationProof, Hlc, Millis, NameError, NodeId, OpId, Operation,
    OperationError, Priority, PublicKey, UnixMillis, VerifiedOp,
};
use mx_crypto::{open, seal, Ed25519Signer, OpenError, SealError};
use mx_custody::{CustodyError, GuardFactor, RetransmitConfig, StaticPolicy};
use mx_engine::{Action, Engine, EngineConfig, EngineError, Event, Ingestion, LinkId, Output};
use mx_ports::{EntityUpdate, Frame, LocalWrite, Signer};
use mx_registry::{Registry, RegistryError};
use mx_store_mem::MemStore;
use mx_transport_sim::{LinkParams, Random, Sent, SimLink, SplitMix64};

/// Instant virtuel de départ : 2026-01-01T00:00:00Z.
pub const START: UnixMillis = UnixMillis(1_767_225_600_000);

const THEATRE: &str = "t1";

type SimEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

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
    Delivered {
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
}

#[derive(Debug)]
struct Wire {
    to_node: usize,
    to_link: LinkId,
    from_node: usize,
    link: Option<SimLink>,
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
    published: Vec<EntityUpdate>,
    outbound: BTreeMap<LinkId, usize>,
}

/// N moteurs, leurs liaisons et l'horloge virtuelle.
#[derive(Debug)]
pub struct Simulation {
    now: UnixMillis,
    rng: SplitMix64,
    nodes: Vec<Node>,
    wires: Vec<Wire>,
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
                engine: Engine::with_access(
                    MemStore::new(),
                    signer,
                    registry,
                    config,
                    policy,
                    AllowAll,
                ),
                key,
                published: Vec::new(),
                outbound: BTreeMap::new(),
            });
        }
        Ok(Self {
            now: START,
            rng,
            nodes: built,
            wires: Vec::new(),
            trace: Vec::new(),
        })
    }

    #[must_use]
    pub fn now(&self) -> UnixMillis {
        self.now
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
    /// deux côtés.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] si `a` ou `b` n'existe pas ; [`SimError::Engine`].
    pub fn connect(&mut self, a: usize, b: usize, params: LinkParams) -> Result<(), SimError> {
        for node in [a, b] {
            if node >= self.nodes.len() {
                return Err(SimError::NoSuchNode(node));
            }
        }
        let link_a = self.new_link(a)?;
        let link_b = self.new_link(b)?;
        self.attach(a, link_a, b, link_b, params);
        self.attach(b, link_b, a, link_a, params);
        let now = self.now;
        self.apply(a, Event::LinkUp { link: link_a, now })?;
        self.apply(b, Event::LinkUp { link: link_b, now })?;
        Ok(())
    }

    /// Coupe la liaison active entre `a` et `b`, écarte les trames en vol et remet `LinkDown`
    /// aux deux moteurs.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] si `a` ou `b` n'existe pas ; [`SimError::NoSuchLink`] si aucun
    /// lien actif ne relie `a` et `b` ; [`SimError::Engine`].
    pub fn disconnect(&mut self, a: usize, b: usize) -> Result<(), SimError> {
        for node in [a, b] {
            if node >= self.nodes.len() {
                return Err(SimError::NoSuchNode(node));
            }
        }
        let (wire_a, link_a, wire_b, link_b) = self.find_pair(a, b, true)?;
        if let Some(wire) = self.wires.get_mut(wire_a) {
            wire.link = None;
        }
        if let Some(wire) = self.wires.get_mut(wire_b) {
            wire.link = None;
        }
        self.apply(a, Event::LinkDown { link: link_a })?;
        self.apply(b, Event::LinkDown { link: link_b })?;
        Ok(())
    }

    /// Rétablit une liaison coupée entre `a` et `b` avec les mêmes identifiants de lien et de
    /// nouveaux paramètres, puis remet `LinkUp` aux deux moteurs.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] si `a` ou `b` n'existe pas ; [`SimError::NoSuchLink`] si aucun
    /// lien coupé ne relie `a` et `b` ; [`SimError::Engine`].
    pub fn reconnect(&mut self, a: usize, b: usize, params: LinkParams) -> Result<(), SimError> {
        for node in [a, b] {
            if node >= self.nodes.len() {
                return Err(SimError::NoSuchNode(node));
            }
        }
        let (wire_a, link_a, wire_b, link_b) = self.find_pair(a, b, false)?;
        if let Some(wire) = self.wires.get_mut(wire_a) {
            wire.link = Some(SimLink::new(params));
        }
        if let Some(wire) = self.wires.get_mut(wire_b) {
            wire.link = Some(SimLink::new(params));
        }
        let now = self.now;
        self.apply(a, Event::LinkUp { link: link_a, now })?;
        self.apply(b, Event::LinkUp { link: link_b, now })?;
        Ok(())
    }

    fn find_pair(
        &self,
        a: usize,
        b: usize,
        want_up: bool,
    ) -> Result<(usize, LinkId, usize, LinkId), SimError> {
        let Some(node_a) = self.nodes.get(a) else {
            return Err(SimError::NoSuchNode(a));
        };
        let Some((&link_a, &wire_a)) = node_a.outbound.iter().find(|(_, &index)| {
            self.wires
                .get(index)
                .is_some_and(|wire| wire.to_node == b && wire.link.is_some() == want_up)
        }) else {
            return Err(SimError::NoSuchLink { from: a, to: b });
        };
        let link_b = self
            .wires
            .get(wire_a)
            .map(|wire| wire.to_link)
            .ok_or(SimError::NoSuchLink { from: a, to: b })?;
        let wire_b = self
            .nodes
            .get(b)
            .and_then(|node| node.outbound.get(&link_b).copied())
            .filter(|&index| {
                self.wires
                    .get(index)
                    .is_some_and(|wire| wire.to_node == a && wire.link.is_some() == want_up)
            })
            .ok_or(SimError::NoSuchLink { from: b, to: a })?;
        Ok((wire_a, link_a, wire_b, link_b))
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
        params: LinkParams,
    ) {
        let wire = self.wires.len();
        self.wires.push(Wire {
            to_node: to,
            to_link,
            from_node: from,
            link: Some(SimLink::new(params)),
        });
        if let Some(node) = self.nodes.get_mut(from) {
            node.outbound.insert(from_link, wire);
        }
    }

    /// Remet une écriture de l'hôte au moteur du nœud, à l'instant virtuel courant.
    ///
    /// # Errors
    ///
    /// [`SimError::NoSuchNode`] ; [`SimError::Engine`] si le moteur refuse l'écriture.
    pub fn write(&mut self, node: usize, write: LocalWrite) -> Result<(), SimError> {
        let now = self.now;
        self.apply(node, Event::LocalWrite { write, now })?;
        self.apply(node, Event::Tick { now })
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
                now,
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
        self.apply(node, Event::Tick { now })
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
        let deadline = self
            .nodes
            .iter()
            .filter_map(|node| node.engine.next_deadline())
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
            let due = self
                .nodes
                .get(node)
                .and_then(|held| held.engine.next_deadline())
                .is_some_and(|deadline| deadline.0 <= now.0);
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
                    now: self.now,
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
                        host.published.push(update);
                    }
                }
                Action::Retract(entity) => {
                    self.trace.push(TraceEntry::Retracted { at, node, entity });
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
                Action::Send { to, frame } => self.send(node, to, frame)?,
                other => return Err(SimError::UnknownAction(other)),
            }
        }
        Ok(())
    }

    fn send(&mut self, node: usize, link: LinkId, frame: Frame) -> Result<(), SimError> {
        let at = self.now;
        let len = frame.bytes.len();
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
            other => return Err(SimError::UnknownSendOutcome(other)),
        };
        self.trace.push(entry);
        Ok(())
    }
}
