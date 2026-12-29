//! Protocole de mesure du recalcul de classe 0 de la tranche 5b, partagé par l'exemple de temps
//! (`mesures_5b`) et l'outil de mémoire hors workspace (`tools/mesure-alloc`, qui l'inclut par
//! `#[path]`). Deux déclencheurs, mêmes entités `state` en chaîne de 20 opérations qu'en #298 :
//! un retrait ACL par préfixe et une révocation d'administrateur au seuil `k_admin = 2` sur une
//! ancre de trois clés.
//!
//! Grandeurs : celles de `mesures_classe0` (`T_recalc`, `N_attente`, `M_pic`, `M_stable`,
//! `M_journal`, `M_moteur`, `M_transitoire`, `M_recalc`), avec `T_recalc` et `M_recalc` pris au
//! pire des événements du déclencheur (votes de révocation compris) et des `Tick` d'étalement.

#![expect(
    dead_code,
    reason = "l'exemple de temps et l'outil de mémoire n'emploient chacun qu'une partie du protocole"
)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use mx_core::{
    EntityName, EntityPrefix, Hlc, NodeId, OpId, Operation, Priority, PublicKey, UnixMillis,
};
use mx_crdt::Mutation;
use mx_crypto::{open, seal_verified, Ed25519Signer};
use mx_custody::StaticPolicy;
use mx_engine::{
    decode_frame, encode_envelope_frame, Engine, EngineConfig, Event, FrameBody, HostTime, LinkId,
};
use mx_ports::{Frame, Signer, Store};
use mx_registry::{Registry, RegistryConfig};
use mx_store_mem::MemStore;
use mx_transport_sim::{Random, SplitMix64};

pub(crate) type Node = Engine<MemStore, Ed25519Signer>;

fn host(now: UnixMillis) -> HostTime {
    HostTime::new(now, mx_core::Millis(now.0))
}

const THEATRE: &str = "t1";
const BASE: u64 = 0x019b_76da_a800_0000;
const FROM: LinkId = LinkId(7);
const FRAME_BUDGET: usize = 400;
const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const ADMIN_SEEDS: [[u8; 32]; 3] = [[0xa1; 32], [0xa2; 32], [0xa3; 32]];
const ACL_PREFIX: &str = "c42/state";
const COMPROMISED_ADMIN: usize = 2;

/// Instant virtuel de l'appelant, celui des horodatages de `BASE`.
pub(crate) fn now() -> UnixMillis {
    UnixMillis((BASE >> 16).saturating_add(DRAINED_MS.load(Ordering::Relaxed)))
}

/// Temps écoulé dans les `Tick` de vidage : sans lui, le seau des vérifications ne se remplit pas.
static DRAINED_MS: AtomicU64 = AtomicU64::new(0);

/// Nature du déclencheur mesuré.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Case {
    /// Retrait du préfixe `c42/state` par un administrateur, à l'horizon qui garde la première
    /// opération de chaque entité.
    AclRetraction,
    /// Révocation de l'administrateur compromis par les deux autres clés de l'ancre, à
    /// l'horizon 0 : ses enrôlements et ses octrois ACL terrain sont invalidés.
    AdminThreshold,
}

impl Case {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::AclRetraction => "retrait ACL",
            Self::AdminThreshold => "révocation admin k_admin=2",
        }
    }
}

/// Charge d'un scénario : `entities` entités `state`, `ops` opérations chacune, une graine.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Workload {
    pub(crate) case: Case,
    pub(crate) entities: usize,
    pub(crate) ops: usize,
    pub(crate) seed: u64,
}

fn author_signer(seed: u64) -> Ed25519Signer {
    let mut key = [0x07; 32];
    key[..8].copy_from_slice(&seed.to_be_bytes());
    Ed25519Signer::from_seed(key)
}

fn admin_signer(index: usize) -> Ed25519Signer {
    Ed25519Signer::from_seed(ADMIN_SEEDS[index])
}

fn registry_op(entity: EntityName, payload: Vec<u8>, hlc: u64, author: PublicKey) -> Operation {
    Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(hlc),
        author,
        Priority::Flash,
        payload,
    )
    .expect("state sans parent")
}

fn admit(registry: &mut Registry, op: Operation, signer: &Ed25519Signer) {
    let (_, verified) = seal_verified(op, signer).expect("auteur du signataire");
    registry
        .admit(&verified)
        .expect("opération de registre valide");
}

fn acl_prefix() -> EntityPrefix {
    ACL_PREFIX.parse().expect("préfixe valide")
}

/// Génère les opérations une à une (le tas ne retient pas toute la charge), puis les trames de
/// révocation ou de retrait qui déclenchent le recalcul.
pub(crate) struct Generator {
    work: Workload,
    signer: Ed25519Signer,
    names: Vec<EntityName>,
    last: Vec<Option<OpId>>,
    rng: SplitMix64,
    next: usize,
}

impl Generator {
    pub(crate) fn new(work: Workload) -> Self {
        let names = (0..work.entities)
            .map(|index| {
                format!("/t1/c42/state/track/{index:04x}")
                    .parse()
                    .expect("nom conforme")
            })
            .collect();
        Self {
            work,
            signer: author_signer(work.seed),
            names,
            last: vec![None; work.entities],
            rng: SplitMix64::new(work.seed ^ 0x5eed),
            next: 0,
        }
    }

    pub(crate) fn writer(&self) -> PublicKey {
        self.signer.public_key()
    }

    pub(crate) fn total(&self) -> usize {
        self.work.entities * self.work.ops
    }

    /// Horizon qui garde la première opération de chaque entité : le retrait ACL supprime les
    /// `ops - 1` suivantes de chaque entité.
    fn horizon(&self) -> u64 {
        BASE + 100 + (self.work.entities as u64).saturating_sub(1)
    }

    /// Registre de départ : l'auteur y est enrôlé et autorisé sur `c42/state`, par un seul
    /// administrateur (retrait ACL) ou par l'administrateur compromis (révocation au seuil).
    pub(crate) fn registry(&self) -> Registry {
        let writer = self.writer();
        match self.work.case {
            Case::AclRetraction => {
                let admin = admin_signer(0);
                let mut registry =
                    Registry::new(THEATRE, [admin.public_key()]).expect("théâtre valide");
                let (name, payload) = mx_registry::enrolment(THEATRE, &writer).expect("enrôlement");
                admit(
                    &mut registry,
                    registry_op(name, payload, BASE, admin.public_key()),
                    &admin,
                );
                let (name, payload) =
                    mx_registry::acl_grant(THEATRE, &writer, &acl_prefix()).expect("octroi ACL");
                admit(
                    &mut registry,
                    registry_op(name, payload, BASE + 1, admin.public_key()),
                    &admin,
                );
                registry
            }
            Case::AdminThreshold => {
                let admins: Vec<Ed25519Signer> = (0..3).map(admin_signer).collect();
                let anchor: Vec<PublicKey> = admins.iter().map(Signer::public_key).collect();
                let mut registry =
                    Registry::with_config(THEATRE, anchor, RegistryConfig::for_anchor(3))
                        .expect("configuration valide");
                let compromised = &admins[COMPROMISED_ADMIN];
                let (name, payload) = mx_registry::enrolment(THEATRE, &writer).expect("enrôlement");
                admit(
                    &mut registry,
                    registry_op(name, payload, BASE, compromised.public_key()),
                    compromised,
                );
                let (name, payload) =
                    mx_registry::acl_grant(THEATRE, &writer, &acl_prefix()).expect("octroi ACL");
                admit(
                    &mut registry,
                    registry_op(name, payload, BASE + 1, compromised.public_key()),
                    compromised,
                );
                registry
            }
        }
    }

    /// Opération suivante dans l'ordre de la charge, `None` une fois toutes rendues.
    pub(crate) fn next_op(&mut self) -> Option<Frame> {
        if self.next >= self.total() {
            return None;
        }
        let index = self.next;
        self.next += 1;
        let entity = index % self.work.entities;
        let round = index / self.work.entities;
        let mut value = [0_u8; 16];
        for chunk in value.chunks_mut(8) {
            chunk.copy_from_slice(&self.rng.next_u64().to_be_bytes());
        }
        let hlc = BASE + 100 + (round * self.work.entities + entity) as u64;
        let parents: Vec<OpId> = self.last[entity].into_iter().collect();
        let op = Operation::new(
            self.names[entity].clone(),
            parents,
            Hlc::from_raw(hlc),
            self.writer(),
            Priority::Routine,
            Mutation::Set(value.to_vec()).encode().expect("encodable"),
        )
        .expect("un parent au plus");
        let (envelope, verified) = seal_verified(op, &self.signer).expect("auteur du signataire");
        self.last[entity] = Some(verified.id());
        Some(encode_envelope_frame(&envelope, FRAME_BUDGET).expect("tient"))
    }

    /// Trames du déclencheur : une pour le retrait ACL, les deux votes de révocation de
    /// l'administrateur compromis pour le seuil `k_admin = 2`.
    pub(crate) fn trigger_frames(&self) -> Vec<Frame> {
        let end = BASE + 100 + self.total() as u64 + 2_000;
        match self.work.case {
            Case::AclRetraction => {
                let admin = admin_signer(0);
                let (name, payload) = mx_registry::acl_retraction(
                    THEATRE,
                    &self.writer(),
                    &acl_prefix(),
                    Hlc::from_raw(self.horizon()),
                )
                .expect("retrait ACL");
                let op = registry_op(name, payload, end, admin.public_key());
                let (envelope, _) = seal_verified(op, &admin).expect("auteur du signataire");
                vec![encode_envelope_frame(&envelope, FRAME_BUDGET).expect("tient")]
            }
            Case::AdminThreshold => {
                let compromised = admin_signer(COMPROMISED_ADMIN).public_key();
                let mut frames = Vec::with_capacity(2);
                for (rank, admin_index) in [0usize, 1].into_iter().enumerate() {
                    let signer = admin_signer(admin_index);
                    let (name, payload) =
                        mx_registry::revocation(THEATRE, &compromised, Hlc::from_raw(0))
                            .expect("révocation");
                    let op = registry_op(name, payload, end + rank as u64, signer.public_key());
                    let (envelope, _) = seal_verified(op, &signer).expect("auteur du signataire");
                    frames.push(encode_envelope_frame(&envelope, FRAME_BUDGET).expect("tient"));
                }
                frames
            }
        }
    }
}

/// Moteur récepteur, `MemStore`, politique d'accès du registre (fail-closed).
pub(crate) fn node(config: EngineConfig, generator: &Generator) -> Node {
    Engine::new(
        MemStore::new(),
        Ed25519Signer::from_seed(RECEIVER_SEED),
        generator.registry(),
        config,
        StaticPolicy::unsecured(),
    )
}

/// Vrai si le moteur borne ses vérifications.
pub(crate) fn bounds_verifs(config: &EngineConfig) -> bool {
    config.admission.verif_budget.is_some()
}

/// Remet une trame au moteur ; rend le nombre d'actions publiées.
pub(crate) fn receive(node: &mut Node, frame: Frame) -> usize {
    node.handle(Event::FrameReceived {
        peer: NodeId([0; 32]),
        from: FROM,
        frame,
        now: host(now()),
    })
    .expect("réception")
    .actions
    .len()
}

/// Un `Tick` ; rend le nombre d'actions publiées.
pub(crate) fn tick(node: &mut Node) -> usize {
    node.handle(Event::Tick { now: host(now()) })
        .expect("tick")
        .actions
        .len()
}

/// Trames qui arrivent entre deux séries de `Tick` (tampon d'attente de la classe 0).
pub(crate) const BURST: usize = 16;

/// Remet les opérations de `generator` au moteur sans les chronométrer, par rafales de
/// [`BURST`] trames ; `bounded` : un dernier `Tick` après la dernière rafale.
pub(crate) fn admit_all(node: &mut Node, generator: &mut Generator, bounded: bool) {
    let mut size = 0;
    while let Some(frame) = generator.next_op() {
        receive(node, frame);
        size += 1;
        if size == BURST {
            drain(node, size);
            size = 0;
        }
    }
    drain(node, size);
    if bounded {
        // La file de parents sort au débit du lien : le temps doit avancer avant ce `Tick`.
        DRAINED_MS.fetch_add(1_000, Ordering::Relaxed);
        tick(node);
    }
}

/// `Tick` successifs, à une seconde d'écart, tant que le moteur annonce une échéance ; au plus
/// `size + 1`.
fn drain(node: &mut Node, size: usize) {
    let mut turns = 0;
    while node.next_deadline().is_some() && turns <= size {
        DRAINED_MS.fetch_add(1_000, Ordering::Relaxed);
        tick(node);
        turns += 1;
    }
}

/// Nombre d'actions publiées attendues : une par entité quand `ops > 1`.
pub(crate) fn expected(workload: Workload) -> usize {
    if workload.ops > 1 {
        workload.entities
    } else {
        0
    }
}

/// Reçoit les trames du déclencheur puis, tant que des entités attendent leur recalcul, fait
/// des `Tick` ; rend le nombre d'actions publiées.
pub(crate) fn revoke(node: &mut Node, frames: Vec<Frame>) -> usize {
    let mut published = 0;
    for frame in frames {
        published += receive(node, frame);
    }
    while node.awaiting_recalc() > 0 {
        published += tick(node);
    }
    published
}

/// Ce que coûte le déclencheur : le pire événement (vote ou `Tick`), les actions publiées en
/// tout et les `Tick` du recalcul étalé.
pub(crate) struct Revocation {
    pub(crate) worst: Duration,
    pub(crate) published: usize,
    pub(crate) ticks: usize,
}

/// Reçoit les trames du déclencheur en chronométrant chaque événement puis chaque `Tick` du
/// recalcul ; rend le pire, les actions publiées et le nombre de `Tick`.
pub(crate) fn revoke_timed(node: &mut Node, frames: Vec<Frame>) -> Revocation {
    let mut published = 0;
    let mut worst = Duration::ZERO;
    for frame in frames {
        let started = Instant::now();
        published += receive(node, frame);
        worst = worst.max(started.elapsed());
    }
    let mut ticks = 0;
    while node.awaiting_recalc() > 0 {
        let started = Instant::now();
        published += tick(node);
        worst = worst.max(started.elapsed());
        ticks += 1;
    }
    Revocation {
        worst,
        published,
        ticks,
    }
}

/// Journal seul : les mêmes opérations, ouvertes comme le moteur les ouvre (décodage de la trame
/// puis `open`), insérées directement dans un `MemStore`.
pub(crate) fn journal_only(generator: &mut Generator) -> MemStore {
    let mut store = MemStore::new();
    while let Some(frame) = generator.next_op() {
        let Ok(FrameBody::Envelope(envelope)) = decode_frame(&frame) else {
            panic!("une enveloppe unitaire attendue");
        };
        store
            .insert(open(envelope).expect("signature valide"))
            .expect("insertion");
    }
    store
}
