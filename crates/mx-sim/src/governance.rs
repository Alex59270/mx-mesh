//! Scénario de gouvernance multi-nœuds : ancre de trois administrateurs, seuil
//! d'administration, enrôlements expirants et renouvelés, ACL par préfixe, gardiens sans
//! droit d'écriture, compromission d'un administrateur et récupération, retrait ACL à horizon
//! avec recalcul CRDT étalé en classe 0, équivoque et bombe de branches.
//!
//! Une graine se rejoue avec [`run_seed`] ; [`run_seed_trace`] rend aussi la trace complète
//! pour contrôler la reproductibilité et pour les mesures.

use std::collections::{BTreeMap, BTreeSet};

use mx_core::{
    DataClass, EntityName, EntityPrefix, Hlc, Millis, NodeId, OpId, Operation, Priority, PublicKey,
    UnixMillis, VerifiedOp,
};
use mx_crdt::Mutation;
use mx_crypto::{seal, verify_equivocation, Ed25519Signer};
use mx_custody::{GuardFactor, RetransmitConfig, RetransmitSeed};
use mx_engine::{encode_envelope_frame, EngineConfig, EngineError, Ingestion, LinkId, Refusal};
use mx_ports::{Frame, LocalWrite, Signer, Store};
use mx_registry::{RegistryConfig, RegistryFingerprint, RESERVED_CELL};
use mx_transport_sim::{LinkParams, Permille, PermilleError, SplitMix64};

use super::{seed_from, SimError, Simulation, SimulationSetup, TraceEntry};

/// Nombre de graines balayées par défaut.
pub const SEEDS: u64 = 30;

const LATENCY: Millis = Millis(5);
const TICK_STEP_MS: u64 = 100;
const FRAME_BUDGET: usize = 200;
// Une enveloppe canonique d'opération de registre _mx peut dépasser 200 o ; ces injections
// sont un rattrapage hors transport.
const INJECTED_FRAME_BUDGET: usize = 4_096;
const NETWORK_WINDOW_MS: u64 = 1_000;
const SETTLE_ROUNDS: u8 = 16;
const ENROLMENT_TTL_MS: u64 = 60_000;

const ADMIN0: usize = 0;
const ADMIN1: usize = 1;
const ADMIN2: usize = 2;
const W1: usize = 3;
const W2: usize = 4;
const W3: usize = 5;
const W4: usize = 6;
const G1: usize = 7;
const G2: usize = 8;
const G3: usize = 9;
const LEAF: usize = 10;
const NODES: usize = 11;
const ADMIN_COUNT: usize = 3;
const GUARDIANS: [usize; 3] = [G1, G2, G3];

const ALL_NODES: [usize; NODES] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
const ONLINE_BEFORE_LEAF: [usize; 10] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
const HONEST_NODES: [usize; 10] = [ADMIN0, ADMIN1, W1, W2, W3, W4, G1, G2, G3, LEAF];
const SIDE_A: [usize; 6] = [ADMIN0, ADMIN1, W1, W2, G1, LEAF];
const SIDE_B: [usize; 5] = [ADMIN2, W3, W4, G2, G3];
const PROBE_PAIRS: [(usize, usize); 6] = [
    (LEAF, ADMIN0),
    (ADMIN1, ADMIN2),
    (W1, G1),
    (W2, G2),
    (W3, G3),
    (W4, G1),
];

const INJECTION_LINK: LinkId = LinkId(u32::MAX);
const CAPTURED_TAG: u64 = 0xC0FF_EE00_0000_0001;
const GHOST_TAG: u64 = 0x6057_0000_0000_0002;

fn topology_edges() -> Vec<(usize, usize)> {
    let mut edges = Vec::new();
    for a in 0..NODES {
        for b in (a + 1)..NODES {
            edges.push((a, b));
        }
    }
    edges
}

/// Résumé chiffré d'une graine du scénario.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GovernanceSummary {
    pub seed: u64,
    /// Perte appliquée à chaque lien, en pour mille.
    pub loss_permille: u16,
    /// Trames confiées aux liens simulés, perdues comprises ; hors injections directes.
    pub frames_sent: u64,
    /// Trames perdues par les liens simulés.
    pub frames_lost: u64,
    /// Trames livrées par les liens simulés ; hors injections directes.
    pub frames_delivered: u64,
    /// Trames injectées directement, toutes causes confondues : anti-entropie de
    /// stabilisation, écritures de l'adversaire, sondes et rétractation dirigée.
    pub injected_frames: u64,
    /// Sous-ensemble de [`GovernanceSummary::injected_frames`] injecté par l'anti-entropie
    /// de stabilisation.
    pub anti_entropy_frames: u64,
    /// Rounds de `tick_all` entre la reconnexion des liens et la convergence complète du
    /// registre et des états publiés, rattrapage anti-entropie compris.
    pub reconnection_ticks: u64,
    /// Rounds de `tick_all` sur toute la graine ; les `tick` ciblés d'un seul nœud sont
    /// exclus.
    pub total_ticks: u64,
    /// Preuves d'équivoque émises, tous nœuds confondus.
    pub equivocation_proofs: u64,
    /// Refus `TooManyHeads` observés, tous nœuds confondus.
    pub too_many_heads_refusals: u64,
}

/// Refus de scénario : entrée invalide ou invariant non tenu.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum GovernanceInvariant {
    #[error("écriture non insérée sur le nœud {node} pour {entity:?}")]
    WriteNotInserted { node: usize, entity: EntityName },
    #[error("écriture refusée sur le nœud {node} pour {entity:?}")]
    WriteDenied { node: usize, entity: EntityName },
    #[error("refus attendu mais écriture acceptée sur le nœud {node} pour {entity:?}")]
    ExpectedRefusal { node: usize, entity: EntityName },
    #[error("opération {op:?} du nœud {node} non sécurisée")]
    NotSecured { node: usize, op: OpId },
    #[error("anti-entropie injectée ({injected} trames) sans perte hors partition")]
    LosslessAntiEntropy { injected: u64 },
    #[error(
        "opérations de registre _mx divergentes après synchronisation sans perte sur {nodes} nœuds"
    )]
    RegistryOpsDiverged { nodes: usize },
    #[error("empreinte du registre absente sur le nœud {node}")]
    MissingFingerprint { node: usize },
    #[error("empreinte du registre divergente sur le nœud {node}")]
    FingerprintDiverged { node: usize },
    #[error("entité fantôme {entity:?} encore publiée sur le nœud {node}")]
    GhostPublished { node: usize, entity: EntityName },
    #[error("écriture post-horizon {entity:?} encore publiée sur le nœud {node}")]
    PostHorizonPublished { node: usize, entity: EntityName },
    #[error("état divergent sur le nœud {node} pour {entity:?}")]
    StateDiverged { node: usize, entity: EntityName },
    #[error("état attendu absent sur le nœud {node} pour {entity:?}")]
    MissingState { node: usize, entity: EntityName },
    #[error("recalcul étalé inattendu : {awaiting} entités en attente")]
    RecalcNotStaggered { awaiting: usize },
    #[error("bombe de branches mal bornée sur {entity:?} : {heads} têtes, {refused} refus")]
    BranchBombCapped {
        entity: EntityName,
        heads: usize,
        refused: usize,
    },
    #[error("aucune preuve d'équivoque émise")]
    MissingEquivocationProof,
    #[error("preuve d'équivoque invalide")]
    InvalidEquivocationProof,
    #[error("écriture fantôme acceptée sur le nœud {node}")]
    GhostWriteAccepted { node: usize },
    #[error("seuil k_admin non respecté : un seul vote a révoqué l'administrateur")]
    AdminThresholdNotEnforced,
    #[error("écriture restaurée refusée sur le nœud {node}")]
    HonestNotRestored { node: usize },
    #[error("simulation non stabilisée")]
    NotSettled,
}

/// Échec d'exécution d'une graine du scénario.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum GovernanceError {
    #[error("simulation : {0}")]
    Sim(#[from] SimError),
    #[error("nom d'entité : {0}")]
    Name(#[from] mx_core::NameError),
    #[error("préfixe d'entité : {0}")]
    Prefix(#[from] mx_core::EntityPrefixError),
    #[error("mutation : {0}")]
    Mutation(#[from] mx_crdt::MutationError),
    #[error("opération : {0}")]
    Operation(#[from] mx_core::OperationError),
    #[error("scellement : {0}")]
    Seal(#[from] mx_crypto::SealError),
    #[error("trame : {0}")]
    Frame(#[from] mx_engine::FrameError),
    #[error("stockage : {0}")]
    Store(#[from] mx_ports::StoreError),
    #[error("perte invalide : {0}")]
    Loss(#[from] PermilleError),
    #[error("invariant : {0}")]
    Invariant(#[from] GovernanceInvariant),
}

/// Perte en pour mille de la variante avec pertes pour `seed`, entre 100 et 300.
#[must_use]
pub fn loss_for_seed(seed: u64) -> u16 {
    u16::try_from(seed % 21).map_or(100, |offset| 100 + 10 * offset)
}

/// Exécute une graine du scénario avec `loss` en pour mille (0 pour la variante sans perte).
///
/// # Errors
///
/// [`GovernanceError`] si une opération, une trame ou un invariant du scénario échoue.
pub fn run_seed(seed: u64, loss: u16) -> Result<GovernanceSummary, GovernanceError> {
    run(seed, loss).map(|(summary, _)| summary)
}

/// Comme [`run_seed`], et rend aussi la trace complète pour la reproductibilité.
///
/// # Errors
///
/// Mêmes erreurs que [`run_seed`].
pub fn run_seed_trace(
    seed: u64,
    loss: u16,
) -> Result<(GovernanceSummary, Vec<TraceEntry>), GovernanceError> {
    run(seed, loss)
}

struct Plan {
    admin2_key: PublicKey,
    w1_key: PublicKey,
    w2_key: PublicKey,
    w3_key: PublicKey,
    w4_key: PublicKey,
    leaf_key: PublicKey,
    captured_key: PublicKey,
    ghost: Ed25519Signer,
    ghost_key: PublicKey,
    g1: EntityName,
    g2: EntityName,
    g3: EntityName,
    out: EntityName,
    part: EntityName,
    e0: EntityName,
    e1: EntityName,
    lock1: EntityName,
    q0: EntityName,
    q1: EntityName,
    c51_probe: EntityName,
    ghost_a: EntityName,
    ghost_b: EntityName,
    ghost_mid: EntityName,
    ghost_late: EntityName,
    bomb: EntityName,
    c50: Vec<EntityName>,
    p_guarded: EntityPrefix,
    p_c90: EntityPrefix,
    p_c50: EntityPrefix,
    p_c51: EntityPrefix,
    p_c60: EntityPrefix,
    p_c70: EntityPrefix,
    expiry: Hlc,
    c50_horizon: Hlc,
    tracked: Vec<(usize, OpId)>,
}

impl Plan {
    fn new(sim: &Simulation, seed: u64) -> Result<Self, GovernanceError> {
        let key = |node: usize| -> Result<PublicKey, GovernanceError> {
            sim.key(node)
                .ok_or_else(|| SimError::NoSuchNode(node).into())
        };
        let ghost = external_signer(seed, GHOST_TAG);
        let captured_key = external_signer(seed, CAPTURED_TAG).public_key();
        let ghost_key = ghost.public_key();
        let mut c50 = Vec::with_capacity(10);
        for index in 0..10 {
            c50.push(entity(&format!("/t1/c50/state/track/p{index}"))?);
        }
        Ok(Self {
            admin2_key: key(ADMIN2)?,
            w1_key: key(W1)?,
            w2_key: key(W2)?,
            w3_key: key(W3)?,
            w4_key: key(W4)?,
            leaf_key: key(LEAF)?,
            captured_key,
            ghost,
            ghost_key,
            g1: entity("/t1/c42/state/track/g1")?,
            g2: entity("/t1/c42/state/track/g2")?,
            g3: entity("/t1/c42/state/track/g3")?,
            out: entity("/t1/c23/state/track/out")?,
            part: entity("/t1/c42/state/track/part")?,
            e0: entity("/t1/c90/state/track/e0")?,
            e1: entity("/t1/c90/state/track/e1")?,
            lock1: entity("/t1/c90/state/track/lock1")?,
            q0: entity("/t1/c51/state/track/q0")?,
            q1: entity("/t1/c51/state/track/q1")?,
            c51_probe: entity("/t1/c51/state/track/probe")?,
            ghost_a: entity("/t1/c70/state/track/ghost-a")?,
            ghost_b: entity("/t1/c70/state/track/ghost-b")?,
            ghost_mid: entity("/t1/c70/state/track/ghost-mid")?,
            ghost_late: entity("/t1/c70/state/track/ghost-late")?,
            bomb: entity("/t1/c60/state/track/bomb")?,
            c50,
            p_guarded: prefix("c42/state/track")?,
            p_c90: prefix("c90/state")?,
            p_c50: prefix("c50/state")?,
            p_c51: prefix("c51/state")?,
            p_c60: prefix("c60/state")?,
            p_c70: prefix("c70/state")?,
            expiry: Hlc::from_raw(0),
            c50_horizon: Hlc::from_raw(0),
            tracked: Vec::new(),
        })
    }

    fn all_entities(&self) -> Vec<EntityName> {
        let mut entities = vec![
            self.g1.clone(),
            self.g2.clone(),
            self.g3.clone(),
            self.out.clone(),
            self.part.clone(),
            self.e0.clone(),
            self.e1.clone(),
            self.lock1.clone(),
            self.q0.clone(),
            self.q1.clone(),
            self.c51_probe.clone(),
            self.ghost_a.clone(),
            self.ghost_b.clone(),
            self.ghost_mid.clone(),
            self.ghost_late.clone(),
            self.bomb.clone(),
        ];
        entities.extend(self.c50.iter().cloned());
        entities
    }
}

struct Scenario {
    seed: u64,
    loss: u16,
    params: LinkParams,
    sim: Simulation,
    plan: Plan,
    total_ticks: u64,
    reconnection_ticks: u64,
    anti_entropy_frames: u64,
    partition_anti_entropy: u64,
}

fn run(seed: u64, loss: u16) -> Result<(GovernanceSummary, Vec<TraceEntry>), GovernanceError> {
    let params = link_params(loss)?;
    let registry_config = RegistryConfig::for_anchor(ADMIN_COUNT).with_k_admin(2);
    let retransmit = RetransmitConfig::new(Millis(100), Millis(400), RetransmitSeed(seed));
    // Sans seau de vérifications : avec 10 voisins et des rafales au même instant, la feuille
    // évincerait des trames. `tests/class0_budget.rs` simule la classe 0 avec son seau.
    let mut leaf = EngineConfig::class_0();
    leaf.admission.verif_budget = None;
    let setup = SimulationSetup::new(seed, NODES, ADMIN_COUNT)
        .with_registry_config(registry_config)
        .with_engine_config(EngineConfig::default())
        .with_node_engine_config(LEAF, leaf)
        .with_custody(&GUARDIANS, GuardFactor::new(2), retransmit)
        .with_fail_closed(true)
        .with_initial_enrolments(false);
    let sim = Simulation::from_setup(setup)?;
    let plan = Plan::new(&sim, seed)?;
    let mut scenario = Scenario {
        seed,
        loss,
        params,
        sim,
        plan,
        total_ticks: 0,
        reconnection_ticks: 0,
        anti_entropy_frames: 0,
        partition_anti_entropy: 0,
    };
    scenario.execute()?;
    let summary = scenario.summary();
    let trace = scenario.sim.trace().to_vec();
    Ok((summary, trace))
}

impl Scenario {
    fn execute(&mut self) -> Result<(), GovernanceError> {
        self.seq1_bootstrap()?;
        self.seq2_access_and_custody()?;
        self.seq3_compromise_and_recovery()?;
        self.seq4_acl_retraction()?;
        self.seq5_branch_bomb_and_verify()
    }

    fn seq1_bootstrap(&mut self) -> Result<(), GovernanceError> {
        for (a, b) in topology_edges() {
            if a < LEAF && b < LEAF {
                self.sim.connect(a, b, self.params)?;
            }
        }
        self.settle_subset(&ONLINE_BEFORE_LEAF)?;

        let expiry = Hlc::from_raw((self.sim.now().0.saturating_add(ENROLMENT_TTL_MS)) << 16);
        self.plan.expiry = expiry;
        let w4_key = self.plan.w4_key;
        let w1_key = self.plan.w1_key;
        let w2_key = self.plan.w2_key;
        let w3_key = self.plan.w3_key;
        let leaf_key = self.plan.leaf_key;
        let captured_key = self.plan.captured_key;
        let g1_key = self.key(G1)?;
        let g2_key = self.key(G2)?;
        let g3_key = self.key(G3)?;
        let p_guarded = self.plan.p_guarded.clone();
        let p_c90 = self.plan.p_c90.clone();
        let p_c50 = self.plan.p_c50.clone();
        let p_c51 = self.plan.p_c51.clone();
        let p_c60 = self.plan.p_c60.clone();

        self.sim.enrol_with_expiry(ADMIN0, &w4_key, expiry)?;
        for key in [&w1_key, &w2_key, &w3_key, &leaf_key] {
            self.sim.enrol(ADMIN0, key)?;
        }
        for key in [g1_key, g2_key, g3_key, captured_key] {
            self.sim.enrol(ADMIN0, &key)?;
        }
        for key in [&w1_key, &w2_key, &w3_key, &captured_key] {
            self.sim.grant_acl(ADMIN0, key, &p_guarded)?;
        }
        self.sim.grant_acl(ADMIN0, &captured_key, &p_c60)?;
        self.sim.grant_acl(ADMIN1, &w4_key, &p_c90)?;
        self.sim.grant_acl(ADMIN1, &leaf_key, &p_c50)?;
        self.sim.grant_acl(ADMIN1, &leaf_key, &p_c51)?;
        self.settle_subset(&ONLINE_BEFORE_LEAF)?;
        self.reject_lossless_injections()?;

        self.sim.connect(LEAF, ADMIN0, self.params)?;
        self.settle_subset(&[ADMIN0, LEAF])?;
        if self.sim.registry_fingerprint(LEAF).is_none() {
            return Err(GovernanceInvariant::MissingFingerprint { node: LEAF }.into());
        }
        if self.loss == 0 && self.registry_ops(LEAF)? != self.registry_ops(ADMIN0)? {
            let nodes = self.registry_divergence(&[ADMIN0, LEAF])?;
            return Err(GovernanceInvariant::RegistryOpsDiverged { nodes }.into());
        }
        for peer in 1..LEAF {
            self.sim.connect(LEAF, peer, self.params)?;
        }
        self.settle()?;
        self.reject_lossless_injections()
    }

    fn seq2_access_and_custody(&mut self) -> Result<(), GovernanceError> {
        let g1 = self.plan.g1.clone();
        let g2 = self.plan.g2.clone();
        let g3 = self.plan.g3.clone();
        let out = self.plan.out.clone();
        let e0 = self.plan.e0.clone();
        let e1 = self.plan.e1.clone();
        let c50: Vec<EntityName> = self.plan.c50[..6].to_vec();
        let w4_key = self.plan.w4_key;
        let expiry = self.plan.expiry;
        self.plan.c50_horizon = Hlc::from_raw((self.sim.now().0.saturating_add(1)) << 16);

        let first_op = self.expect_write(W1, &g1, "v1")?;
        self.plan.tracked.push((W1, first_op));
        let op = self.expect_write(W2, &g2, "w2-v1")?;
        self.plan.tracked.push((W2, op));
        let op = self.expect_write(W3, &g3, "w3-v1")?;
        self.plan.tracked.push((W3, op));
        let op = self.expect_write(W4, &e0, "before-expiry")?;
        self.plan.tracked.push((W4, op));
        let pre_values = ["pre-0", "pre-1", "pre-2", "pre-3", "pre-4", "pre-5"];
        for (index, value) in pre_values.iter().enumerate() {
            let op = self.expect_write(LEAF, &c50[index], value)?;
            self.plan.tracked.push((LEAF, op));
        }
        self.expect_refused(W1, &out, "out-of-prefix")?;
        self.expect_refused(G1, &g1, "guardian")?;

        self.settle()?;
        self.expect_secured()?;
        if !self.has_secured(W1, first_op) {
            return Err(GovernanceInvariant::NotSecured {
                node: W1,
                op: first_op,
            }
            .into());
        }

        let expiry_ms = expiry.to_raw() >> 16;
        self.advance_to(expiry_ms.saturating_add(1_000))?;
        self.expect_refused(W4, &e1, "expired")?;

        self.sim.enrol(ADMIN1, &w4_key)?;
        self.settle()?;
        let e1_op = self.expect_write(W4, &e1, "after-renewal")?;
        self.plan.tracked.push((W4, e1_op));
        self.settle()?;
        self.expect_secured()?;
        self.reject_lossless_injections()
    }

    fn seq3_compromise_and_recovery(&mut self) -> Result<(), GovernanceError> {
        let part = self.plan.part.clone();
        let w1_key = self.plan.w1_key;
        let w2_key = self.plan.w2_key;
        let w3_key = self.plan.w3_key;
        let w4_key = self.plan.w4_key;
        let leaf_key = self.plan.leaf_key;
        let admin2_key = self.plan.admin2_key;
        let ghost_key = self.plan.ghost_key;
        let ghost = external_signer(self.seed, GHOST_TAG);
        let ghost_a = self.plan.ghost_a.clone();
        let ghost_b = self.plan.ghost_b.clone();
        let ghost_mid = self.plan.ghost_mid.clone();
        let lock1 = self.plan.lock1.clone();
        let c51_probe = self.plan.c51_probe.clone();
        let g1 = self.plan.g1.clone();
        let g2 = self.plan.g2.clone();
        let g3 = self.plan.g3.clone();
        let p_c70 = self.plan.p_c70.clone();

        for (a, b) in topology_edges() {
            if SIDE_A.contains(&a) != SIDE_A.contains(&b) {
                self.sim.disconnect(a, b)?;
            }
        }
        self.expect_write(W2, &part, "part-a")?;
        self.expect_write(W3, &part, "part-b")?;

        self.advance_to(self.sim.now().0.saturating_add(1_000))?;
        let recent_horizon = Hlc::from_raw(self.sim.now().0 << 16);
        let burst_targets = [
            (W1, &w1_key),
            (W2, &w2_key),
            (W3, &w3_key),
            (LEAF, &leaf_key),
        ];
        for (_, key) in &burst_targets {
            self.sim.revoke(ADMIN2, key, recent_horizon)?;
        }
        self.sim.revoke(ADMIN2, &w4_key, Hlc::from_raw(0))?;
        self.sim.enrol(ADMIN2, &ghost_key)?;
        self.sim.grant_acl(ADMIN2, &ghost_key, &p_c70)?;
        self.settle_subset(&SIDE_B)?;

        let ghost_hlc = Hlc::from_raw((self.sim.now().0 << 16).saturating_add(0x100));
        let ghost_frame_a = signed_state_frame(&ghost, &ghost_a, ghost_hlc, "ghost-a")?;
        let ghost_frame_b = signed_state_frame(
            &ghost,
            &ghost_b,
            Hlc::from_raw(ghost_hlc.to_raw().saturating_add(1)),
            "ghost-b",
        )?;
        for &node in &SIDE_B {
            self.sim
                .inject(node, INJECTION_LINK, NodeId([0; 32]), ghost_frame_a.clone())?;
            self.sim
                .inject(node, INJECTION_LINK, NodeId([0; 32]), ghost_frame_b.clone())?;
            if self.sim.published_state(node, &ghost_a) != Some(b"ghost-a".as_slice()) {
                return Err(GovernanceInvariant::MissingState {
                    node,
                    entity: ghost_a.clone(),
                }
                .into());
            }
        }
        for &node in &SIDE_A {
            if self.sim.published_state(node, &ghost_a).is_some() {
                return Err(GovernanceInvariant::GhostPublished {
                    node,
                    entity: ghost_a.clone(),
                }
                .into());
            }
        }

        for (a, b) in topology_edges() {
            if SIDE_A.contains(&a) != SIDE_A.contains(&b) {
                self.sim.reconnect(a, b, self.params)?;
            }
        }
        let reconnect_start = self.total_ticks;
        self.settle()?;
        self.reconnection_ticks = self.total_ticks.saturating_sub(reconnect_start);
        self.assert_converged_known()?;
        self.partition_anti_entropy = self.anti_entropy_frames;

        for node in ALL_NODES {
            if self.sim.published_state(node, &ghost_a) != Some(b"ghost-a".as_slice()) {
                return Err(GovernanceInvariant::MissingState {
                    node,
                    entity: ghost_a.clone(),
                }
                .into());
            }
        }
        let lock1_op = self.expect_write(W4, &lock1, "lock1-ok")?;
        self.plan.tracked.push((W4, lock1_op));
        for (node, target_entity) in [(W1, &g1), (W2, &g2), (W3, &g3)] {
            self.expect_refused(node, target_entity, "burst-solo")?;
        }
        let lock2_op = self.expect_write(LEAF, &c51_probe, "lock2-ok")?;
        self.plan.tracked.push((LEAF, lock2_op));
        self.settle()?;
        for node in HONEST_NODES {
            for (entity, value) in [(&lock1, b"lock1-ok"), (&c51_probe, b"lock2-ok")] {
                if self.sim.published_state(node, entity) != Some(value.as_slice()) {
                    return Err(GovernanceInvariant::MissingState {
                        node,
                        entity: entity.clone(),
                    }
                    .into());
                }
            }
        }

        self.sim.revoke(ADMIN0, &admin2_key, Hlc::from_raw(0))?;
        self.settle()?;
        let mid_frame = signed_state_frame(
            &ghost,
            &ghost_mid,
            Hlc::from_raw((self.sim.now().0 << 16).saturating_add(0x200)),
            "ghost-mid",
        )?;
        let mid_mark = self.sim.trace().len();
        for node in ALL_NODES {
            self.sim
                .inject(node, INJECTION_LINK, NodeId([0; 32]), mid_frame.clone())?;
        }
        let mid_accepted = self.sim.trace().get(mid_mark..).is_some_and(|entries| {
            entries.iter().any(|entry| {
                matches!(
                    entry,
                    TraceEntry::Ingested {
                        node,
                        ingestion: Ingestion::Inserted(_),
                        ..
                    } if *node == W1
                )
            })
        }) && self.sim.published_state(W1, &ghost_mid)
            == Some(b"ghost-mid".as_slice());
        if !mid_accepted {
            return Err(GovernanceInvariant::AdminThresholdNotEnforced.into());
        }
        self.sim.revoke(ADMIN1, &admin2_key, Hlc::from_raw(0))?;
        self.settle()?;
        let op = self.expect_restored_write(W1, &g1, "v2")?;
        self.plan.tracked.push((W1, op));
        let op = self.expect_restored_write(W2, &g2, "w2-v2")?;
        self.plan.tracked.push((W2, op));
        let op = self.expect_restored_write(W3, &g3, "w3-v2")?;
        self.plan.tracked.push((W3, op));
        let op = self.expect_restored_write(W2, &part, "part-merge")?;
        self.plan.tracked.push((W2, op));
        self.settle()?;
        self.expect_secured()?;
        self.reject_lossless_outside_partition()
    }

    fn seq4_acl_retraction(&mut self) -> Result<(), GovernanceError> {
        let c50 = self.plan.c50.clone();
        let q0 = self.plan.q0.clone();
        let q1 = self.plan.q1.clone();
        let leaf_key = self.plan.leaf_key;
        let p_c50 = self.plan.p_c50.clone();
        let horizon = self.plan.c50_horizon;

        for (index, entity_name) in c50.iter().enumerate().skip(6) {
            let text = format!("post-{index}");
            let op = self.expect_write(LEAF, entity_name, &text)?;
            self.plan.tracked.push((LEAF, op));
        }
        let op = self.expect_write(LEAF, &c50[5], "post-5")?;
        self.plan.tracked.push((LEAF, op));
        let op = self.expect_write(LEAF, &q0, "keep-0")?;
        self.plan.tracked.push((LEAF, op));
        let op = self.expect_write(LEAF, &q1, "keep-1")?;
        self.plan.tracked.push((LEAF, op));
        self.settle()?;
        for node in HONEST_NODES {
            for (entity, value) in [
                (&c50[5], b"post-5".as_slice()),
                (&c50[6], b"post-6".as_slice()),
                (&q0, b"keep-0".as_slice()),
                (&q1, b"keep-1".as_slice()),
            ] {
                if self.sim.published_state(node, entity) != Some(value) {
                    return Err(GovernanceInvariant::MissingState {
                        node,
                        entity: entity.clone(),
                    }
                    .into());
                }
            }
        }

        let expected_recalc = self.merged_entities_by_author(LEAF, &leaf_key)?;
        let recalc_budget = EngineConfig::class_0()
            .max_recalc_per_tick
            .map_or(0, |budget| budget.get());
        if expected_recalc <= recalc_budget {
            return Err(GovernanceInvariant::RecalcNotStaggered {
                awaiting: expected_recalc,
            }
            .into());
        }
        let before_revoke = self.sim.trace().len();
        self.sim.revoke_acl(ADMIN1, &leaf_key, &p_c50, horizon)?;
        let retraction =
            inserted_after(&self.sim, ADMIN1, before_revoke).ok_or(SimError::NoSuchNode(ADMIN1))?;
        let op = self
            .sim
            .engine(ADMIN1)
            .ok_or(SimError::NoSuchNode(ADMIN1))?
            .store()
            .get(&retraction)?
            .ok_or(SimError::NoSuchNode(ADMIN1))?;
        let frame = encode_envelope_frame(&op.to_envelope(), INJECTED_FRAME_BUDGET)?;
        self.sim
            .inject(LEAF, INJECTION_LINK, NodeId([0; 32]), frame)?;
        let awaiting = self
            .sim
            .engine(LEAF)
            .ok_or(SimError::NoSuchNode(LEAF))?
            .awaiting_recalc();
        if awaiting != expected_recalc {
            return Err(GovernanceInvariant::RecalcNotStaggered { awaiting }.into());
        }
        self.sim.tick(LEAF)?;
        let after_one = self
            .sim
            .engine(LEAF)
            .ok_or(SimError::NoSuchNode(LEAF))?
            .awaiting_recalc();
        if after_one == 0 || after_one != expected_recalc.saturating_sub(recalc_budget) {
            return Err(GovernanceInvariant::RecalcNotStaggered {
                awaiting: after_one,
            }
            .into());
        }
        if self.sim.published_state(LEAF, &c50[8]) != Some(b"post-8".as_slice()) {
            return Err(GovernanceInvariant::RecalcNotStaggered {
                awaiting: after_one,
            }
            .into());
        }
        self.sim.tick(LEAF)?;
        let after_two = self
            .sim
            .engine(LEAF)
            .ok_or(SimError::NoSuchNode(LEAF))?
            .awaiting_recalc();
        if after_two != 0 {
            return Err(GovernanceInvariant::RecalcNotStaggered {
                awaiting: after_two,
            }
            .into());
        }
        self.expect_refused(LEAF, &c50[0], "acl-retracted")?;
        let op = self.expect_write(LEAF, &q0, "keep-0b")?;
        self.plan.tracked.push((LEAF, op));
        self.settle()?;
        self.expect_secured()?;
        self.reject_lossless_outside_partition()
    }

    fn seq5_branch_bomb_and_verify(&mut self) -> Result<(), GovernanceError> {
        let bomb = self.plan.bomb.clone();
        let captured = external_signer(self.seed, CAPTURED_TAG);
        let captured_key = self.plan.captured_key;
        let branches = 20 + (self.seed % 21);
        let bomb_mark = self.sim.trace().len();
        for offset in 1..=branches {
            let payload = state_payload(&format!("branch-{offset}"))?;
            let hlc = Hlc::from_raw((self.sim.now().0 << 16).saturating_add(offset));
            let op = Operation::new(
                bomb.clone(),
                Vec::new(),
                hlc,
                captured_key,
                Priority::Routine,
                payload,
            )?;
            let frame = encode_envelope_frame(&seal(&op, &captured)?, FRAME_BUDGET)?;
            self.sim
                .inject(LEAF, INJECTION_LINK, NodeId([0; 32]), frame)?;
            self.sim.tick(LEAF)?;
        }
        let ceiling = EngineConfig::class_0().max_heads_per_author.get();
        let refused = self.sim.trace().get(bomb_mark..).map_or(0, |entries| {
            entries
                .iter()
                .filter(|entry| {
                    matches!(
                        entry,
                        TraceEntry::Ingested {
                            node,
                            ingestion: Ingestion::Refused(Refusal::TooManyHeads { .. }),
                            ..
                        } if *node == LEAF
                    )
                })
                .count()
        });
        let heads = self
            .sim
            .engine(LEAF)
            .ok_or(SimError::NoSuchNode(LEAF))?
            .store()
            .heads(&bomb)?
            .into_iter()
            .filter(|id| {
                self.sim
                    .engine(LEAF)
                    .and_then(|engine| engine.store().get(id).ok().flatten())
                    .is_some_and(|held| held.op().author() == captured_key)
            })
            .count();
        let expected_refused = usize::try_from(branches)
            .unwrap_or(0)
            .saturating_sub(ceiling);
        if heads != ceiling || refused != expected_refused {
            return Err(GovernanceInvariant::BranchBombCapped {
                entity: bomb.clone(),
                heads,
                refused,
            }
            .into());
        }
        let mut proofs = 0_u64;
        for entry in self.sim.trace().get(bomb_mark..).unwrap_or(&[]) {
            if let TraceEntry::Equivocation { node, proof, .. } = entry {
                if *node == LEAF {
                    if verify_equivocation(proof).is_err() {
                        return Err(GovernanceInvariant::InvalidEquivocationProof.into());
                    }
                    proofs = proofs.saturating_add(1);
                }
            }
        }
        if proofs == 0 {
            return Err(GovernanceInvariant::MissingEquivocationProof.into());
        }

        for node in ALL_NODES {
            for entity in [
                &self.plan.ghost_a,
                &self.plan.ghost_b,
                &self.plan.ghost_mid,
                &self.plan.ghost_late,
            ] {
                if self.sim.published_state(node, entity).is_some() {
                    return Err(GovernanceInvariant::GhostPublished {
                        node,
                        entity: entity.clone(),
                    }
                    .into());
                }
            }
        }
        let mut expected: Vec<(EntityName, &'static [u8])> = vec![
            (self.plan.g1.clone(), b"v2"),
            (self.plan.g2.clone(), b"w2-v2"),
            (self.plan.g3.clone(), b"w3-v2"),
            (self.plan.part.clone(), b"part-merge"),
            (self.plan.e0.clone(), b"before-expiry"),
            (self.plan.e1.clone(), b"after-renewal"),
            (self.plan.lock1.clone(), b"lock1-ok"),
            (self.plan.c51_probe.clone(), b"lock2-ok"),
            (self.plan.q0.clone(), b"keep-0b"),
            (self.plan.q1.clone(), b"keep-1"),
        ];
        for (index, value) in [
            b"pre-0".as_slice(),
            b"pre-1".as_slice(),
            b"pre-2".as_slice(),
            b"pre-3".as_slice(),
            b"pre-4".as_slice(),
            b"pre-5".as_slice(),
        ]
        .iter()
        .enumerate()
        {
            expected.push((self.plan.c50[index].clone(), value));
        }
        for node in HONEST_NODES {
            for (entity, value) in &expected {
                if self.sim.published_state(node, entity) != Some(*value) {
                    return Err(GovernanceInvariant::StateDiverged {
                        node,
                        entity: entity.clone(),
                    }
                    .into());
                }
            }
            for entity in &self.plan.c50[6..] {
                if self.sim.published_state(node, entity).is_some() {
                    return Err(GovernanceInvariant::PostHorizonPublished {
                        node,
                        entity: entity.clone(),
                    }
                    .into());
                }
            }
        }

        let late_frame = signed_state_frame(
            &self.plan.ghost,
            &self.plan.ghost_late,
            Hlc::from_raw(self.sim.now().0 << 16),
            "ghost-late",
        )?;
        let mark = self.sim.trace().len();
        self.sim
            .inject(W1, INJECTION_LINK, NodeId([0; 32]), late_frame)?;
        let refused_late = self.sim.trace().get(mark..).is_some_and(|entries| {
            entries.iter().any(|entry| {
                matches!(
                    entry,
                    TraceEntry::Ingested {
                        node,
                        ingestion: Ingestion::Refused(Refusal::Unauthorized { .. }),
                        ..
                    } if *node == W1
                )
            })
        });
        if !refused_late {
            return Err(GovernanceInvariant::GhostWriteAccepted { node: W1 }.into());
        }

        let fingerprints = self.probe_fingerprints()?;
        if let Some(&first) = fingerprints.first() {
            for (node, fingerprint) in fingerprints.iter().enumerate() {
                if *fingerprint != first {
                    return Err(GovernanceInvariant::FingerprintDiverged { node }.into());
                }
            }
        } else {
            return Err(GovernanceInvariant::MissingFingerprint { node: 0 }.into());
        }
        Ok(())
    }

    fn assert_converged_known(&self) -> Result<(), GovernanceError> {
        let reference = self.registry_ops(ADMIN0)?;
        let mut diverged = 0_usize;
        for node in ALL_NODES {
            if self.registry_ops(node)? != reference {
                diverged = diverged.saturating_add(1);
            }
        }
        if diverged > 0 {
            return Err(GovernanceInvariant::RegistryOpsDiverged { nodes: diverged }.into());
        }
        let entities = self.plan.all_entities();
        for node in ALL_NODES {
            for entity in &entities {
                if self.sim.published_state(node, entity)
                    != self.sim.published_state(ADMIN0, entity)
                {
                    return Err(GovernanceInvariant::StateDiverged {
                        node,
                        entity: entity.clone(),
                    }
                    .into());
                }
            }
        }
        Ok(())
    }

    fn summary(&self) -> GovernanceSummary {
        let mut frames_sent = 0_u64;
        let mut frames_lost = 0_u64;
        let mut frames_delivered = 0_u64;
        let mut injected_frames = 0_u64;
        let mut equivocation_proofs = 0_u64;
        let mut too_many_heads_refusals = 0_u64;
        for entry in self.sim.trace() {
            match entry {
                TraceEntry::Sent { .. } => frames_sent = frames_sent.saturating_add(1),
                TraceEntry::Lost { .. } => {
                    frames_sent = frames_sent.saturating_add(1);
                    frames_lost = frames_lost.saturating_add(1);
                }
                TraceEntry::Delivered { link, .. } if *link == INJECTION_LINK => {
                    injected_frames = injected_frames.saturating_add(1);
                }
                TraceEntry::Delivered { .. } => {
                    frames_delivered = frames_delivered.saturating_add(1);
                }
                TraceEntry::Equivocation { .. } => {
                    equivocation_proofs = equivocation_proofs.saturating_add(1);
                }
                TraceEntry::Ingested {
                    ingestion: Ingestion::Refused(Refusal::TooManyHeads { .. }),
                    ..
                } => too_many_heads_refusals = too_many_heads_refusals.saturating_add(1),
                _ => {}
            }
        }
        GovernanceSummary {
            seed: self.seed,
            loss_permille: self.loss,
            frames_sent,
            frames_lost,
            frames_delivered,
            injected_frames,
            anti_entropy_frames: self.anti_entropy_frames,
            reconnection_ticks: self.reconnection_ticks,
            total_ticks: self.total_ticks,
            equivocation_proofs,
            too_many_heads_refusals,
        }
    }

    fn key(&self, node: usize) -> Result<PublicKey, GovernanceError> {
        self.sim.key(node).ok_or(SimError::NoSuchNode(node).into())
    }

    fn advance_to(&mut self, until_ms: u64) -> Result<(), GovernanceError> {
        if self.sim.now().0 < until_ms {
            self.sim.run_until(UnixMillis(until_ms))?;
        }
        Ok(())
    }

    fn pump_until(
        &mut self,
        max_ms: u64,
        predicate: impl Fn(&Simulation) -> bool,
    ) -> Result<bool, GovernanceError> {
        let deadline = self.sim.now().0.saturating_add(max_ms);
        while self.sim.now().0 < deadline {
            if predicate(&self.sim) {
                return Ok(true);
            }
            let next = self.sim.now().0.saturating_add(TICK_STEP_MS).min(deadline);
            self.sim.run_until(UnixMillis(next))?;
            self.sim.tick_all()?;
            self.total_ticks = self.total_ticks.saturating_add(1);
        }
        Ok(predicate(&self.sim))
    }

    fn anti_entropy(&mut self, nodes: &[usize]) -> Result<u64, GovernanceError> {
        let injected = anti_entropy(&mut self.sim, nodes)?;
        self.anti_entropy_frames = self.anti_entropy_frames.saturating_add(injected);
        Ok(injected)
    }

    fn settle(&mut self) -> Result<(), GovernanceError> {
        for _ in 0..SETTLE_ROUNDS {
            let mut ready = false;
            let deadline = self.sim.now().0.saturating_add(NETWORK_WINDOW_MS);
            loop {
                if all_settled(&self.sim) || self.is_converged()? {
                    ready = true;
                    break;
                }
                if self.sim.now().0 >= deadline {
                    break;
                }
                let next = self.sim.now().0.saturating_add(TICK_STEP_MS).min(deadline);
                self.sim.run_until(UnixMillis(next))?;
                self.sim.tick_all()?;
                self.total_ticks = self.total_ticks.saturating_add(1);
            }
            if !ready {
                ready = all_settled(&self.sim) || self.is_converged()?;
            }
            let injected = self.anti_entropy(&ALL_NODES)?;
            if injected == 0 && ready {
                return Ok(());
            }
            if injected > 0 {
                self.sim.tick_all()?;
                self.total_ticks = self.total_ticks.saturating_add(1);
            }
        }
        Err(GovernanceInvariant::NotSettled.into())
    }

    fn settle_subset(&mut self, nodes: &[usize]) -> Result<(), GovernanceError> {
        let predicate = |sim: &Simulation| all_settled_nodes(sim, nodes);
        for _ in 0..SETTLE_ROUNDS {
            let quiet = self.pump_until(NETWORK_WINDOW_MS, predicate)?;
            let injected = self.anti_entropy(nodes)?;
            if injected == 0 && quiet {
                return Ok(());
            }
        }
        Err(GovernanceInvariant::NotSettled.into())
    }

    fn is_converged(&self) -> Result<bool, GovernanceError> {
        let reference = self.registry_ops(ADMIN0)?;
        for node in ALL_NODES {
            if self.registry_ops(node)? != reference {
                return Ok(false);
            }
            let engine = self.sim.engine(node).ok_or(SimError::NoSuchNode(node))?;
            if engine.awaiting_recalc() != 0 {
                return Ok(false);
            }
        }
        let entities = self.plan.all_entities();
        for node in ALL_NODES {
            for entity in &entities {
                if self.sim.published_state(node, entity)
                    != self.sim.published_state(ADMIN0, entity)
                {
                    return Ok(false);
                }
            }
        }
        for &(node, op) in &self.plan.tracked {
            if !self
                .sim
                .engine(node)
                .is_some_and(|engine| engine.is_secured(&op))
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn reject_lossless_injections(&self) -> Result<(), GovernanceError> {
        if self.loss == 0 && self.anti_entropy_frames != 0 {
            return Err(GovernanceInvariant::LosslessAntiEntropy {
                injected: self.anti_entropy_frames,
            }
            .into());
        }
        Ok(())
    }

    fn reject_lossless_outside_partition(&self) -> Result<(), GovernanceError> {
        if self.loss == 0 {
            let injected = self
                .anti_entropy_frames
                .saturating_sub(self.partition_anti_entropy);
            if injected != 0 {
                return Err(GovernanceInvariant::LosslessAntiEntropy { injected }.into());
            }
        }
        Ok(())
    }

    fn expect_write(
        &mut self,
        node: usize,
        entity: &EntityName,
        value: &str,
    ) -> Result<OpId, GovernanceError> {
        let write = local_write(entity, value)?;
        let before = self.sim.trace().len();
        match self.sim.write(node, write) {
            Ok(()) => inserted_since(&self.sim, node, entity, before),
            Err(SimError::Engine(EngineError::AccessDenied { .. })) => {
                Err(GovernanceInvariant::WriteDenied {
                    node,
                    entity: entity.clone(),
                }
                .into())
            }
            Err(error) => Err(error.into()),
        }
    }

    fn expect_restored_write(
        &mut self,
        node: usize,
        entity: &EntityName,
        value: &str,
    ) -> Result<OpId, GovernanceError> {
        let write = local_write(entity, value)?;
        let before = self.sim.trace().len();
        match self.sim.write(node, write) {
            Ok(()) => inserted_since(&self.sim, node, entity, before),
            Err(SimError::Engine(EngineError::AccessDenied { .. })) => {
                Err(GovernanceInvariant::HonestNotRestored { node }.into())
            }
            Err(error) => Err(error.into()),
        }
    }

    fn expect_refused(
        &mut self,
        node: usize,
        entity: &EntityName,
        value: &str,
    ) -> Result<(), GovernanceError> {
        let write = local_write(entity, value)?;
        match self.sim.write(node, write) {
            Err(SimError::Engine(EngineError::AccessDenied { .. })) => Ok(()),
            Err(error) => Err(error.into()),
            Ok(()) => Err(GovernanceInvariant::ExpectedRefusal {
                node,
                entity: entity.clone(),
            }
            .into()),
        }
    }

    fn expect_secured(&self) -> Result<(), GovernanceError> {
        for &(node, op) in &self.plan.tracked {
            let secured = self
                .sim
                .engine(node)
                .is_some_and(|engine| engine.is_secured(&op));
            if !secured {
                return Err(GovernanceInvariant::NotSecured { node, op }.into());
            }
        }
        Ok(())
    }

    fn has_secured(&self, node: usize, op: OpId) -> bool {
        self.sim.trace().iter().any(|entry| {
            matches!(entry, TraceEntry::Secured { node: at, op: secured, .. } if *at == node && *secured == op)
        })
    }

    fn registry_ops(&self, node: usize) -> Result<BTreeSet<OpId>, GovernanceError> {
        registry_ops(&self.sim, node)
    }

    fn registry_divergence(&self, nodes: &[usize]) -> Result<usize, GovernanceError> {
        let Some(&first) = nodes.first() else {
            return Ok(0);
        };
        let reference = self.registry_ops(first)?;
        let mut diverged = 0_usize;
        for &node in nodes {
            if self.registry_ops(node)? != reference {
                diverged = diverged.saturating_add(1);
            }
        }
        Ok(diverged)
    }

    fn merged_entities_by_author(
        &self,
        node: usize,
        author: &PublicKey,
    ) -> Result<usize, GovernanceError> {
        let engine = self.sim.engine(node).ok_or(SimError::NoSuchNode(node))?;
        let entities = engine.store().entities_by_author(author)?;
        Ok(entities
            .iter()
            .filter(|entity| entity.cell() != RESERVED_CELL && entity.class() == DataClass::State)
            .count())
    }

    fn probe_fingerprints(&mut self) -> Result<Vec<RegistryFingerprint>, GovernanceError> {
        for &(a, b) in &PROBE_PAIRS {
            self.sim.disconnect(a, b)?;
            self.sim.reconnect(a, b, self.params)?;
        }
        let mut fingerprints = Vec::with_capacity(NODES);
        for node in 0..NODES {
            fingerprints.push(
                self.sim
                    .registry_fingerprint(node)
                    .ok_or(GovernanceInvariant::MissingFingerprint { node })?,
            );
        }
        Ok(fingerprints)
    }
}

fn link_params(loss_permille: u16) -> Result<LinkParams, GovernanceError> {
    Ok(LinkParams {
        latency: LATENCY,
        loss: Permille::try_from(loss_permille)?,
    })
}

fn external_signer(seed: u64, tag: u64) -> Ed25519Signer {
    let mut rng = SplitMix64::new(seed ^ tag);
    Ed25519Signer::from_seed(seed_from(&mut rng))
}

fn entity(text: &str) -> Result<EntityName, GovernanceError> {
    Ok(text.parse()?)
}

fn prefix(text: &str) -> Result<EntityPrefix, GovernanceError> {
    Ok(text.parse()?)
}

fn state_payload(text: &str) -> Result<Vec<u8>, GovernanceError> {
    Ok(Mutation::Set(text.as_bytes().to_vec()).encode()?)
}

fn local_write(entity: &EntityName, value: &str) -> Result<LocalWrite, GovernanceError> {
    Ok(LocalWrite {
        entity: entity.clone(),
        priority: Priority::Routine,
        payload: state_payload(value)?,
    })
}

fn signed_state_frame(
    signer: &Ed25519Signer,
    entity: &EntityName,
    hlc: Hlc,
    value: &str,
) -> Result<Frame, GovernanceError> {
    let op = Operation::new(
        entity.clone(),
        Vec::new(),
        hlc,
        signer.public_key(),
        Priority::Routine,
        state_payload(value)?,
    )?;
    Ok(encode_envelope_frame(&seal(&op, signer)?, FRAME_BUDGET)?)
}

fn inserted_since(
    sim: &Simulation,
    node: usize,
    entity: &EntityName,
    before: usize,
) -> Result<OpId, GovernanceError> {
    inserted_after(sim, node, before).ok_or_else(|| {
        GovernanceInvariant::WriteNotInserted {
            node,
            entity: entity.clone(),
        }
        .into()
    })
}

fn inserted_after(sim: &Simulation, node: usize, before: usize) -> Option<OpId> {
    let entries = sim.trace().get(before..).unwrap_or(&[]);
    for entry in entries {
        if let TraceEntry::Ingested {
            node: at,
            ingestion: Ingestion::Inserted(id),
            ..
        } = entry
        {
            if *at == node {
                return Some(*id);
            }
        }
    }
    None
}

fn all_settled(sim: &Simulation) -> bool {
    all_settled_nodes(sim, &ALL_NODES)
}

// « Calme » n'exclut plus une relance armée au-delà de la fenêtre réseau, qu'elle soit un renvoi de
// session ou une relance de parents : seule une échéance proche compte.
fn all_settled_nodes(sim: &Simulation, nodes: &[usize]) -> bool {
    let horizon = sim.now().0.saturating_add(NETWORK_WINDOW_MS);
    nodes.iter().all(|&node| {
        sim.engine(node).is_some_and(|engine| {
            engine.awaiting_recalc() == 0
                && engine.next_deadline().is_none_or(|due| due.0 > horizon)
        })
    })
}

fn registry_ops(sim: &Simulation, node: usize) -> Result<BTreeSet<OpId>, GovernanceError> {
    let engine = sim.engine(node).ok_or(SimError::NoSuchNode(node))?;
    let store = engine.store();
    let mut ids = BTreeSet::new();
    for key in store.sync_keys(None, usize::MAX)? {
        if let Some(op) = store.get(&key.id)? {
            if op.op().id().cell() == RESERVED_CELL {
                ids.insert(key.id);
            }
        }
    }
    Ok(ids)
}

fn anti_entropy(sim: &mut Simulation, nodes: &[usize]) -> Result<u64, GovernanceError> {
    let mut ops: BTreeMap<OpId, VerifiedOp> = BTreeMap::new();
    for &node in nodes {
        let engine = sim.engine(node).ok_or(SimError::NoSuchNode(node))?;
        let store = engine.store();
        for key in store.sync_keys(None, usize::MAX)? {
            if let Some(op) = store.get(&key.id)? {
                ops.entry(key.id).or_insert(op);
            }
        }
    }
    let order = causal_order(&ops);
    let mut injected = 0_u64;
    for &target in nodes {
        for id in &order {
            let present = sim
                .engine(target)
                .ok_or(SimError::NoSuchNode(target))?
                .store()
                .get(id)?
                .is_some();
            if present {
                continue;
            }
            if let Some(op) = ops.get(id) {
                let frame = encode_envelope_frame(&op.to_envelope(), INJECTED_FRAME_BUDGET)?;
                sim.inject(target, INJECTION_LINK, NodeId([0; 32]), frame)?;
                injected = injected.saturating_add(1);
            }
        }
    }
    Ok(injected)
}

fn causal_order(ops: &BTreeMap<OpId, VerifiedOp>) -> Vec<OpId> {
    let mut indegree: BTreeMap<OpId, usize> = ops.keys().map(|&id| (id, 0)).collect();
    let mut children: BTreeMap<OpId, Vec<OpId>> = BTreeMap::new();
    for (id, op) in ops {
        for parent in op.op().parents() {
            if ops.contains_key(parent) {
                children.entry(*parent).or_default().push(*id);
                if let Some(degree) = indegree.get_mut(id) {
                    *degree = degree.saturating_add(1);
                }
            }
        }
    }
    let mut ready: BTreeSet<OpId> = indegree
        .iter()
        .filter(|(_, degree)| **degree == 0)
        .map(|(&id, _)| id)
        .collect();
    let mut order = Vec::with_capacity(ops.len());
    while let Some(id) = ready.pop_first() {
        order.push(id);
        if let Some(next) = children.get(&id) {
            for &child in next {
                if let Some(degree) = indegree.get_mut(&child) {
                    *degree = degree.saturating_sub(1);
                    if *degree == 0 {
                        ready.insert(child);
                    }
                }
            }
        }
    }
    if order.len() < ops.len() {
        let ordered: BTreeSet<OpId> = order.iter().copied().collect();
        order.extend(ops.keys().copied().filter(|id| !ordered.contains(id)));
    }
    order
}
