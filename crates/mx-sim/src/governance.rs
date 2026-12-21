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
const INJECTION_BUDGET: usize = 4_096;
const SETTLE_MAX_MS: u64 = 60_000;
const SETTLE_ROUNDS: u8 = 8;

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
const ADMIN_PAIRS: [(usize, usize); 3] = [(ADMIN0, ADMIN1), (ADMIN0, ADMIN2), (ADMIN1, ADMIN2)];
const WRITERS: [usize; 7] = [ADMIN0, ADMIN1, ADMIN2, W1, W2, W3, W4];

const ANTI_ENTROPY_LINK: LinkId = LinkId(u32::MAX);
const CAPTURED_TAG: u64 = 0xC0FF_EE00_0000_0001;
const GHOST_TAG: u64 = 0x6057_0000_0000_0002;

fn partition_edges() -> Vec<(usize, usize)> {
    let mut edges: Vec<(usize, usize)> = ADMIN_PAIRS.to_vec();
    for writer in WRITERS {
        for guardian in GUARDIANS {
            edges.push((writer, guardian));
        }
    }
    for guardian in GUARDIANS {
        edges.push((LEAF, guardian));
    }
    edges.push((LEAF, ADMIN0));
    edges
}

/// Résumé chiffré d'une graine du scénario.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GovernanceSummary {
    /// Graine du scénario.
    pub seed: u64,
    /// Perte appliquée à chaque lien, en pour mille.
    pub loss_permille: u16,
    /// Trames confiées au transport, perdues comprises.
    pub frames_sent: u64,
    /// Trames perdues par les liens.
    pub frames_lost: u64,
    /// Trames livrées aux nœuds, injections d'anti-entropie comprises.
    pub frames_delivered: u64,
    /// Trames injectées par l'anti-entropie de stabilisation.
    pub anti_entropy_frames: u64,
    /// Rounds de `tick_all` depuis la reconnexion jusqu'à la convergence.
    pub ticks_to_convergence: u64,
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
    #[error("blocs _mx divergents après synchronisation sans perte sur {nodes} nœuds")]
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

struct Scenario {
    seed: u64,
    loss: u16,
    params: LinkParams,
    sim: Simulation,
    ticks: u64,
    convergence_ticks: u64,
    anti_entropy_frames: u64,
}

fn run(seed: u64, loss: u16) -> Result<(GovernanceSummary, Vec<TraceEntry>), GovernanceError> {
    let params = link_params(loss)?;
    let registry_config = RegistryConfig::for_anchor(ADMIN_COUNT).with_k_admin(2);
    let retransmit = RetransmitConfig::new(Millis(100), Millis(400), RetransmitSeed(seed));
    let setup = SimulationSetup::new(seed, NODES, ADMIN_COUNT)
        .with_registry_config(registry_config)
        .with_engine_config(EngineConfig::default())
        .with_node_engine_config(LEAF, EngineConfig::class_0())
        .with_custody(&GUARDIANS, GuardFactor::new(2), retransmit)
        .with_fail_closed(true)
        .with_initial_enrolments(false);
    let sim = Simulation::from_setup(setup)?;
    let mut scenario = Scenario {
        seed,
        loss,
        params,
        sim,
        ticks: 0,
        convergence_ticks: 0,
        anti_entropy_frames: 0,
    };
    scenario.execute()?;
    let summary = scenario.summary()?;
    let trace = scenario.sim.trace().to_vec();
    Ok((summary, trace))
}

impl Scenario {
    fn execute(&mut self) -> Result<(), GovernanceError> {
        let admin2_key = self.key(ADMIN2)?;
        let w1_key = self.key(W1)?;
        let w2_key = self.key(W2)?;
        let w3_key = self.key(W3)?;
        let w4_key = self.key(W4)?;
        let leaf_key = self.key(LEAF)?;
        let captured = external_signer(self.seed, CAPTURED_TAG);
        let captured_key = captured.public_key();
        let ghost = external_signer(self.seed, GHOST_TAG);
        let ghost_key = ghost.public_key();

        let g1 = entity("/t1/c42/state/track/g1")?;
        let g2 = entity("/t1/c42/state/track/g2")?;
        let g3 = entity("/t1/c42/state/track/g3")?;
        let out = entity("/t1/c23/state/track/out")?;
        let part = entity("/t1/c42/state/track/part")?;
        let e0 = entity("/t1/c90/state/track/e0")?;
        let e1 = entity("/t1/c90/state/track/e1")?;
        let lock1 = entity("/t1/c90/state/track/lock1")?;
        let q0 = entity("/t1/c51/state/track/q0")?;
        let q1 = entity("/t1/c51/state/track/q1")?;
        let c51_probe = entity("/t1/c51/state/track/probe")?;
        let ghost_a = entity("/t1/c70/state/track/ghost-a")?;
        let ghost_b = entity("/t1/c70/state/track/ghost-b")?;
        let ghost_mid = entity("/t1/c70/state/track/ghost-mid")?;
        let ghost_late = entity("/t1/c70/state/track/ghost-late")?;
        let bomb = entity("/t1/c60/state/track/bomb")?;
        let mut c50 = Vec::new();
        for index in 0..10 {
            c50.push(entity(&format!("/t1/c50/state/track/p{index}"))?);
        }

        let p_guarded = prefix("c42/state/track")?;
        let p_c90 = prefix("c90/state")?;
        let p_c50 = prefix("c50/state")?;
        let p_c51 = prefix("c51/state")?;
        let p_c60 = prefix("c60/state")?;
        let p_c70 = prefix("c70/state")?;

        // Réseau initial : triangle des administrateurs et chaque écrivain relié aux trois
        // gardiens ; le nœud feuille arrive après les enrôlements.
        for (a, b) in ADMIN_PAIRS {
            self.sim.connect(a, b, self.params)?;
        }
        for writer in WRITERS {
            for guardian in GUARDIANS {
                self.sim.connect(writer, guardian, self.params)?;
            }
        }
        self.pump(3_000)?;

        // Séquence 1 : enrôlements (dont un expirant), octrois ACL, puis arrivée du nœud
        // feuille qui apprend le registre au LinkUp par la trame 05.
        let expiry = Hlc::from_raw((self.sim.now().0.saturating_add(10_000)) << 16);
        self.sim.enrol_with_expiry(ADMIN0, &w4_key, expiry)?;
        for key in [&w1_key, &w2_key, &w3_key, &leaf_key] {
            self.sim.enrol(ADMIN0, key)?;
        }
        for key in [self.key(G1)?, self.key(G2)?, self.key(G3)?, captured_key] {
            self.sim.enrol(ADMIN0, &key)?;
        }
        for key in [&w1_key, &w2_key, &w3_key, &captured_key] {
            self.sim.grant_acl(ADMIN0, key, &p_guarded)?;
        }
        self.sim.grant_acl(ADMIN0, &captured_key, &p_c60)?;
        self.sim.grant_acl(ADMIN1, &w4_key, &p_c90)?;
        self.sim.grant_acl(ADMIN1, &leaf_key, &p_c50)?;
        self.sim.grant_acl(ADMIN1, &leaf_key, &p_c51)?;
        self.pump(500)?;

        self.sim.connect(LEAF, ADMIN0, self.params)?;
        if self.loss == 0 {
            if !self.pump_until_registry_equal(&[ADMIN0, LEAF], 30_000)? {
                let nodes = self.registry_divergence(&[ADMIN0, LEAF])?;
                return Err(GovernanceInvariant::RegistryOpsDiverged { nodes }.into());
            }
            if self.registry_ops(LEAF)? != self.registry_ops(ADMIN0)? {
                return Err(GovernanceInvariant::RegistryOpsDiverged { nodes: 1 }.into());
            }
        } else {
            self.pump(1_000)?;
        }
        for guardian in GUARDIANS {
            self.sim.connect(LEAF, guardian, self.params)?;
        }
        if self.loss == 0 {
            if !self.pump_until_registry_equal(&[ADMIN0, LEAF], 30_000)? {
                let nodes = self.registry_divergence(&[ADMIN0, LEAF])?;
                return Err(GovernanceInvariant::RegistryOpsDiverged { nodes }.into());
            }
        } else {
            self.pump(2_000)?;
        }
        if self.sim.registry_fingerprint(LEAF).is_none() {
            return Err(GovernanceInvariant::MissingFingerprint { node: LEAF }.into());
        }
        self.anti_entropy(&ALL_NODES)?;
        self.settle()?;

        // Séquence 2 : écritures autorisées et refusées, expiration puis renouvellement.
        let mut tracked: Vec<(usize, OpId)> = vec![
            (W1, self.expect_write(W1, &g1, "v1")?),
            (W2, self.expect_write(W2, &g2, "w2-v1")?),
            (W3, self.expect_write(W3, &g3, "w3-v1")?),
            (W4, self.expect_write(W4, &e0, "before-expiry")?),
        ];
        let c50_horizon = Hlc::from_raw((self.sim.now().0.saturating_add(1)) << 16);
        let pre_values = ["pre-0", "pre-1", "pre-2", "pre-3", "pre-4", "pre-5"];
        for (index, value) in pre_values.iter().enumerate() {
            let id = self.expect_write(LEAF, &c50[index], value)?;
            tracked.push((LEAF, id));
        }
        self.expect_refused(W1, &out, "out-of-prefix")?;
        self.expect_refused(G1, &g1, "guardian")?;

        self.pump(20_000)?;
        self.expect_secured(&tracked)?;
        if !self.has_secured(W1, tracked[0].1) {
            return Err(GovernanceInvariant::NotSecured {
                node: W1,
                op: tracked[0].1,
            }
            .into());
        }

        let expiry_ms = expiry.to_raw() >> 16;
        self.advance_to(expiry_ms.saturating_add(1_000))?;
        self.expect_refused(W4, &e1, "expired")?;

        self.sim.enrol(ADMIN1, &w4_key)?;
        self.anti_entropy(&ALL_NODES)?;
        self.pump(500)?;
        let e1_op = self.expect_write(W4, &e1, "after-renewal")?;
        tracked.push((W4, e1_op));
        self.pump(20_000)?;
        self.expect_secured(&tracked)?;

        // Partition en deux camps ; le camp B porte l'administrateur compromis.
        for (a, b) in partition_edges() {
            if SIDE_A.contains(&a) != SIDE_A.contains(&b) {
                self.sim.disconnect(a, b)?;
            }
        }
        self.pump(200)?;

        // Écritures concurrentes de part et d'autre de la partition.
        self.expect_write(W2, &part, "part-a")?;
        self.expect_write(W3, &part, "part-b")?;
        self.anti_entropy(&SIDE_A)?;
        self.anti_entropy(&SIDE_B)?;

        // Séquence 3 : compromission de l'administrateur 2.
        self.advance_to(self.sim.now().0.saturating_add(1_000))?;
        let attack_now = self.sim.now().0;
        let recent_horizon = Hlc::from_raw(attack_now << 16);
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
        self.anti_entropy(&SIDE_B)?;
        self.pump(500)?;
        let ghost_hlc = Hlc::from_raw((self.sim.now().0 << 16).saturating_add(0x100));
        let ghost_frame_a = signed_state_frame(&ghost, &ghost_a, ghost_hlc, "ghost-a")?;
        let ghost_frame_b = signed_state_frame(
            &ghost,
            &ghost_b,
            Hlc::from_raw(ghost_hlc.to_raw().saturating_add(1)),
            "ghost-b",
        )?;
        for &node in &SIDE_B {
            self.sim.inject(
                node,
                ANTI_ENTROPY_LINK,
                NodeId([0; 32]),
                ghost_frame_a.clone(),
            )?;
            self.sim.inject(
                node,
                ANTI_ENTROPY_LINK,
                NodeId([0; 32]),
                ghost_frame_b.clone(),
            )?;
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

        // Reconnexion.
        for (a, b) in partition_edges() {
            if SIDE_A.contains(&a) != SIDE_A.contains(&b) {
                self.sim.reconnect(a, b, self.params)?;
            }
        }
        self.ticks = 0;
        self.pump(3_000)?;
        self.anti_entropy(&ALL_NODES)?;
        self.settle()?;

        // Épreuves avant récupération : verrou 1, verrou 2, nœud fantôme publié.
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
        tracked.push((W4, lock1_op));
        for (node, target_entity) in [(W1, &g1), (W2, &g2), (W3, &g3)] {
            self.expect_refused(node, target_entity, "burst-solo")?;
        }
        let lock2_op = self.expect_write(LEAF, &c51_probe, "lock2-ok")?;
        tracked.push((LEAF, lock2_op));
        self.anti_entropy(&ALL_NODES)?;
        self.pump(3_000)?;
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

        // Récupération : révocation de l'administrateur compromis par les deux autres.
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
                .inject(node, ANTI_ENTROPY_LINK, NodeId([0; 32]), mid_frame.clone())?;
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
        tracked.push((W1, self.expect_restored_write(W1, &g1, "v2")?));
        tracked.push((W2, self.expect_restored_write(W2, &g2, "w2-v2")?));
        tracked.push((W3, self.expect_restored_write(W3, &g3, "w3-v2")?));
        tracked.push((W2, self.expect_restored_write(W2, &part, "part-merge")?));
        self.settle()?;
        self.expect_secured(&tracked)?;

        // Séquence 4 : écritures post-horizon puis retrait ACL du préfixe c50/state.
        for (index, entity) in c50.iter().enumerate().skip(6) {
            let text = format!("post-{index}");
            let id = self.expect_write(LEAF, entity, &text)?;
            tracked.push((LEAF, id));
        }
        let p5_post = self.expect_write(LEAF, &c50[5], "post-5")?;
        tracked.push((LEAF, p5_post));
        tracked.push((LEAF, self.expect_write(LEAF, &q0, "keep-0")?));
        tracked.push((LEAF, self.expect_write(LEAF, &q1, "keep-1")?));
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
        self.sim
            .revoke_acl(ADMIN1, &leaf_key, &p_c50, c50_horizon)?;
        let retraction =
            inserted_after(&self.sim, ADMIN1, before_revoke).ok_or(SimError::NoSuchNode(ADMIN1))?;
        let op = self
            .sim
            .engine(ADMIN1)
            .ok_or(SimError::NoSuchNode(ADMIN1))?
            .store()
            .get(&retraction)?
            .ok_or(SimError::NoSuchNode(ADMIN1))?;
        let frame = encode_envelope_frame(&op.to_envelope(), INJECTION_BUDGET)?;
        self.sim
            .inject(LEAF, ANTI_ENTROPY_LINK, NodeId([0; 32]), frame)?;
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
        tracked.push((LEAF, self.expect_write(LEAF, &q0, "keep-0b")?));
        self.settle()?;
        self.expect_secured(&tracked)?;
        self.convergence_ticks = self.ticks;

        // Séquence 5 : équivoque et bombe de branches sur le nœud feuille classe 0.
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
            let frame = encode_envelope_frame(&seal(&op, &captured)?, INJECTION_BUDGET)?;
            self.sim
                .inject(LEAF, ANTI_ENTROPY_LINK, NodeId([0; 32]), frame)?;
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

        // Vérifications finales d'état et d'empreinte.
        for node in ALL_NODES {
            for entity in [&ghost_a, &ghost_b, &ghost_mid, &ghost_late] {
                if self.sim.published_state(node, entity).is_some() {
                    return Err(GovernanceInvariant::GhostPublished {
                        node,
                        entity: entity.clone(),
                    }
                    .into());
                }
            }
        }
        for node in HONEST_NODES {
            for entity in &c50[6..] {
                if self.sim.published_state(node, entity).is_some() {
                    return Err(GovernanceInvariant::PostHorizonPublished {
                        node,
                        entity: entity.clone(),
                    }
                    .into());
                }
            }
        }
        let mut expected: Vec<(EntityName, &[u8])> = vec![
            (g1.clone(), b"v2"),
            (g2.clone(), b"w2-v2"),
            (g3.clone(), b"w3-v2"),
            (part.clone(), b"part-merge"),
            (e0.clone(), b"before-expiry"),
            (e1.clone(), b"after-renewal"),
            (lock1.clone(), b"lock1-ok"),
            (c51_probe.clone(), b"lock2-ok"),
            (q0.clone(), b"keep-0b"),
            (q1.clone(), b"keep-1"),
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
            expected.push((c50[index].clone(), value));
        }
        let reference = ADMIN0;
        for node in HONEST_NODES {
            for (entity, value) in &expected {
                if self.sim.published_state(node, entity) != Some(*value) {
                    return Err(GovernanceInvariant::StateDiverged {
                        node,
                        entity: entity.clone(),
                    }
                    .into());
                }
                if self.sim.published_state(reference, entity) != Some(*value) {
                    return Err(GovernanceInvariant::StateDiverged {
                        node: reference,
                        entity: entity.clone(),
                    }
                    .into());
                }
            }
            for entity in &c50[6..] {
                if self.sim.published_state(node, entity).is_some()
                    || self.sim.published_state(reference, entity).is_some()
                {
                    return Err(GovernanceInvariant::PostHorizonPublished {
                        node,
                        entity: entity.clone(),
                    }
                    .into());
                }
            }
        }

        let late_frame = signed_state_frame(
            &ghost,
            &ghost_late,
            Hlc::from_raw(self.sim.now().0 << 16),
            "ghost-late",
        )?;
        let mark = self.sim.trace().len();
        self.sim
            .inject(W1, ANTI_ENTROPY_LINK, NodeId([0; 32]), late_frame)?;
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

    fn summary(&self) -> Result<GovernanceSummary, GovernanceError> {
        let mut frames_sent = 0_u64;
        let mut frames_lost = 0_u64;
        let mut frames_delivered = 0_u64;
        let mut equivocation_proofs = 0_u64;
        let mut too_many_heads_refusals = 0_u64;
        for entry in self.sim.trace() {
            match entry {
                TraceEntry::Sent { .. } => frames_sent = frames_sent.saturating_add(1),
                TraceEntry::Lost { .. } => {
                    frames_sent = frames_sent.saturating_add(1);
                    frames_lost = frames_lost.saturating_add(1);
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
        Ok(GovernanceSummary {
            seed: self.seed,
            loss_permille: self.loss,
            frames_sent,
            frames_lost,
            frames_delivered,
            anti_entropy_frames: self.anti_entropy_frames,
            ticks_to_convergence: self.convergence_ticks,
            equivocation_proofs,
            too_many_heads_refusals,
        })
    }

    fn key(&self, node: usize) -> Result<PublicKey, GovernanceError> {
        self.sim.key(node).ok_or(SimError::NoSuchNode(node).into())
    }

    fn pump(&mut self, duration_ms: u64) -> Result<(), GovernanceError> {
        let target = self.sim.now().0.saturating_add(duration_ms);
        while self.sim.now().0 < target {
            let next = self.sim.now().0.saturating_add(TICK_STEP_MS).min(target);
            self.sim.run_until(UnixMillis(next))?;
            self.sim.tick_all()?;
            self.ticks = self.ticks.saturating_add(1);
        }
        Ok(())
    }

    fn advance_to(&mut self, until_ms: u64) -> Result<(), GovernanceError> {
        let now = self.sim.now().0;
        if now < until_ms {
            self.pump(until_ms.saturating_sub(now))?;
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
            self.ticks = self.ticks.saturating_add(1);
        }
        Ok(predicate(&self.sim))
    }

    fn pump_until_registry_equal(
        &mut self,
        nodes: &[usize],
        max_ms: u64,
    ) -> Result<bool, GovernanceError> {
        let Some(&first) = nodes.first() else {
            return Ok(true);
        };
        let deadline = self.sim.now().0.saturating_add(max_ms);
        loop {
            let reference = self.registry_ops(first)?;
            let mut equal = true;
            for &node in nodes {
                if self.registry_ops(node)? != reference {
                    equal = false;
                    break;
                }
            }
            if equal {
                return Ok(true);
            }
            if self.sim.now().0 >= deadline {
                return Ok(false);
            }
            let next = self.sim.now().0.saturating_add(TICK_STEP_MS).min(deadline);
            self.sim.run_until(UnixMillis(next))?;
            self.sim.tick_all()?;
            self.ticks = self.ticks.saturating_add(1);
        }
    }

    fn anti_entropy(&mut self, nodes: &[usize]) -> Result<u64, GovernanceError> {
        let injected = anti_entropy(&mut self.sim, nodes)?;
        self.anti_entropy_frames = self.anti_entropy_frames.saturating_add(injected);
        Ok(injected)
    }

    fn settle(&mut self) -> Result<(), GovernanceError> {
        for _ in 0..SETTLE_ROUNDS {
            self.anti_entropy(&ALL_NODES)?;
            let settled = self.pump_until(SETTLE_MAX_MS, all_settled)?;
            if settled {
                let extra = self.anti_entropy(&ALL_NODES)?;
                if extra == 0 && all_settled(&self.sim) {
                    return Ok(());
                }
            }
        }
        Err(GovernanceInvariant::NotSettled.into())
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

    fn expect_secured(&self, tracked: &[(usize, OpId)]) -> Result<(), GovernanceError> {
        for &(node, op) in tracked {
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
    Ok(encode_envelope_frame(
        &seal(&op, signer)?,
        INJECTION_BUDGET,
    )?)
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
    ALL_NODES.iter().all(|&node| {
        sim.engine(node)
            .is_some_and(|engine| engine.awaiting_recalc() == 0 && engine.next_deadline().is_none())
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
                let frame = encode_envelope_frame(&op.to_envelope(), INJECTION_BUDGET)?;
                sim.inject(target, ANTI_ENTROPY_LINK, NodeId([0; 32]), frame)?;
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
