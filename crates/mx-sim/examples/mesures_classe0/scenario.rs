//! Protocole de mesure du profil de classe 0 sur l'hôte, partagé par l'exemple de temps
//! (`mesures_classe0`) et l'outil de mémoire hors workspace (`tools/mesure-alloc`, qui inclut ce
//! fichier par `#[path]`). Un seul scénario, donc les mêmes opérations pour les deux mesures.
//!
//! Grandeurs nommées (la tranche 6 les réutilise) :
//! - `M_pic` : pic de tas au-dessus de l'état initial, du premier `FrameReceived` à la fin du
//!   recalcul de révocation (outil `mesure-alloc`) ;
//! - `M_stable` : tas retenu après l'admission, avant la révocation ;
//! - `M_journal` : tas du journal seul, les mêmes opérations dans un `MemStore` ;
//! - `M_moteur` : tas retenu par le moteur une fois le journal ôté (`M_stable` - `M_journal`) ;
//! - `M_transitoire` : surplus passager du pic sur le tas retenu (`M_pic` - `M_stable`) ;
//! - `M_recalc` : pic de tas de la seule révocation et de son recalcul, au-dessus de `M_stable` ;
//! - `D_adm` : débit d'admission, trames admises par seconde de temps d'hôte ;
//! - `T_adm` : durée d'admission d'une trame, `FrameReceived` plus sa part de `Tick` ;
//! - `T_tick` : durée d'un `Tick` qui traite des trames en attente (classe 0 seulement) ;
//! - `T_recalc` : durée du pire événement du recalcul de révocation, vérification comprise : le
//!   `FrameReceived` de la révocation sans budget de recalcul, sinon le plus long de cet
//!   événement et des `Tick` qui étalent le recalcul ;
//! - `N_attente` : nombre de `Tick` qu'attend la dernière entité recalculée (0 sans budget).

#![expect(
    dead_code,
    reason = "l'exemple de temps et l'outil de mémoire n'emploient chacun qu'une partie du protocole"
)]

use mx_ports::AllowAll;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use mx_core::{EntityName, Hlc, OpId, Operation, Priority, PublicKey, UnixMillis, VerifiedOp};
use mx_crdt::Mutation;
use mx_crypto::{open, seal_verified, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_envelope_frame, Engine, EngineConfig, Event, FrameBody, HostTime, LinkId,
};
use mx_ports::{Frame, Signer, Store};
use mx_registry::Registry;
use mx_store_mem::MemStore;
use mx_transport_sim::{Random, SplitMix64};

pub(crate) type Node = Engine<MemStore, Ed25519Signer, AllowAll>;

fn host(now: UnixMillis) -> HostTime {
    HostTime::new(now, mx_core::Millis(now.0))
}

const ADMIN_SEED: [u8; 32] = [0xa1; 32];
const BASE: u64 = 0x019b_76da_a800_0000;
const FROM: LinkId = LinkId(7);
const FRAME_BUDGET: usize = 400;

/// Instant de l'appelant : celui des horodatages de `BASE`, sans dérive.
pub(crate) fn now() -> UnixMillis {
    UnixMillis((BASE >> 16).saturating_add(DRAINED_MS.load(Ordering::Relaxed)))
}

/// Temps écoulé dans les `Tick` de vidage : sans lui, le seau des vérifications ne se remplit pas.
static DRAINED_MS: AtomicU64 = AtomicU64::new(0);

/// Ordre d'arrivée des opérations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    /// Une opération de chaque entité, puis la suivante : pire cas du cache LRU, chaque
    /// opération vise une entité que les `entities - 1` précédentes ont évincée.
    RoundRobin,
    /// Toutes les opérations d'une entité, puis l'entité suivante : meilleur cas du cache.
    Burst,
}

/// Charge d'un auteur : `entities` entités `state` en registre, `ops` opérations chacune.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Workload {
    pub(crate) entities: usize,
    pub(crate) ops: usize,
    pub(crate) order: Order,
    pub(crate) seed: u64,
}

/// Une opération scellée : la trame reçue et l'opération vérifiée pour le journal.
pub(crate) struct Sealed {
    pub(crate) frame: Frame,
    pub(crate) verified: VerifiedOp,
}

/// Génère les opérations une à une (le tas ne retient pas toute la charge) puis la révocation.
pub(crate) struct Generator {
    work: Workload,
    signer: Ed25519Signer,
    names: Vec<EntityName>,
    last: Vec<Option<OpId>>,
    rng: SplitMix64,
    next: usize,
}

fn signer(seed: [u8; 32]) -> Ed25519Signer {
    Ed25519Signer::from_seed(seed)
}

impl Generator {
    pub(crate) fn new(work: Workload) -> Self {
        let mut key = [0x07; 32];
        key[..8].copy_from_slice(&work.seed.to_be_bytes());
        let names = (0..work.entities)
            .map(|index| {
                format!("/t1/c42/state/track/{index:04x}")
                    .parse()
                    .expect("nom conforme")
            })
            .collect();
        Self {
            work,
            signer: signer(key),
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

    /// Plus petit horodatage brut qui garde la première opération de chaque entité : la
    /// révocation à cet horizon supprime les `ops - 1` suivantes de chaque entité.
    fn horizon(&self) -> u64 {
        BASE + 100 + self.work.entities as u64 - 1
    }

    /// Registre qui enrôle l'auteur des opérations.
    pub(crate) fn registry(&self) -> Registry {
        let mut registry =
            Registry::new("t1", [signer(ADMIN_SEED).public_key()]).expect("théâtre valide");
        let (entity, payload) = mx_registry::enrolment("t1", &self.writer()).expect("enrôlement");
        let admin = signer(ADMIN_SEED);
        let op = Operation::new(
            entity,
            Vec::new(),
            Hlc::from_raw(1_000),
            admin.public_key(),
            Priority::Flash,
            payload,
        )
        .expect("state sans parent");
        let (_, verified) = seal_verified(op, &admin).expect("auteur du signataire");
        registry.admit(&verified).expect("enrôlement valide");
        registry
    }

    /// Opération suivante dans l'ordre de la charge, `None` une fois toutes rendues.
    pub(crate) fn next_op(&mut self) -> Option<Sealed> {
        if self.next >= self.total() {
            return None;
        }
        let index = self.next;
        self.next += 1;
        let (entity, round) = match self.work.order {
            Order::RoundRobin => (index % self.work.entities, index / self.work.entities),
            Order::Burst => (index / self.work.ops, index % self.work.ops),
        };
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
        let frame = encode_envelope_frame(&envelope, FRAME_BUDGET).expect("tient");
        Some(Sealed { frame, verified })
    }

    /// Trame de révocation de l'auteur, à l'horizon qui garde la première opération de chaque
    /// entité.
    pub(crate) fn revocation(&self) -> Frame {
        let admin = signer(ADMIN_SEED);
        let (entity, payload) =
            mx_registry::revocation("t1", &self.writer(), Hlc::from_raw(self.horizon()))
                .expect("révocation");
        let hlc = BASE + 100 + self.total() as u64 + 2_000;
        let op = Operation::new(
            entity,
            Vec::new(),
            Hlc::from_raw(hlc),
            admin.public_key(),
            Priority::Flash,
            payload,
        )
        .expect("state sans parent");
        let (envelope, _) = seal_verified(op, &admin).expect("auteur du signataire");
        encode_envelope_frame(&envelope, FRAME_BUDGET).expect("tient")
    }
}

/// Moteur récepteur, `MemStore`, qui connaît l'auteur de `generator`.
pub(crate) fn node(config: EngineConfig, generator: &Generator) -> Node {
    Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        generator.registry(),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

/// Réglages de la ligne de base : aucun plafond, aucun cache borné.
pub(crate) fn baseline_config() -> EngineConfig {
    let mut config = EngineConfig::default();
    config.admission.verif_budget = None;
    config
}

/// Classe 0 dont le cache d'états retient `capacity` entités (`None` : non borné).
pub(crate) fn class_0_with_cache(capacity: Option<usize>) -> EngineConfig {
    let mut config = EngineConfig::class_0();
    config.state_cache_capacity = capacity.and_then(NonZeroUsize::new);
    config
}

/// Vrai si le moteur borne ses vérifications.
pub(crate) fn bounds_verifs(config: &EngineConfig) -> bool {
    config.admission.verif_budget.is_some()
}

/// Remet une trame au moteur ; rend le nombre d'actions publiées.
pub(crate) fn receive(node: &mut Node, frame: Frame) -> usize {
    node.handle(Event::FrameReceived {
        peer: mx_core::NodeId([0; 32]),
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

/// Trames qui arrivent entre deux séries de `Tick` : un lien qui livre une rafale d'un coup.
/// Égal au tampon d'attente de la classe 0 (`unverified_wait_capacity`), sans l'excéder.
pub(crate) const BURST: usize = 16;

/// Durées d'une admission : par trame (la part de `Tick` répartie sur la rafale), par `Tick`, et
/// la somme.
pub(crate) struct Timings {
    pub(crate) per_frame: Vec<Duration>,
    pub(crate) ticks: Vec<Duration>,
    pub(crate) total: Duration,
}

/// Remet `frames` au moteur par rafales de [`BURST`] trames. Sans borne (`bounded` à `false`),
/// chaque trame est vérifiée à sa réception. Avec le seau, les trames au-delà de la rafale
/// attendent, puis des `Tick` espacés d'une seconde, chacun sur un seau plein, les traitent :
/// chaque `Tick` est chronométré seul (`T_tick`).
pub(crate) fn admit_timed(node: &mut Node, frames: Vec<Frame>, bounded: bool) -> Timings {
    let mut timings = Timings {
        per_frame: Vec::with_capacity(frames.len()),
        ticks: Vec::new(),
        total: Duration::ZERO,
    };
    let mut iter = frames.into_iter();
    loop {
        let burst: Vec<Frame> = iter.by_ref().take(BURST).collect();
        if burst.is_empty() {
            break;
        }
        let size = burst.len();
        let mut spent = Duration::ZERO;
        for frame in burst {
            let started = Instant::now();
            receive(node, frame);
            spent += started.elapsed();
        }
        if bounded {
            for tick_time in drain_timed(node, size) {
                timings.ticks.push(tick_time);
                spent += tick_time;
            }
        }
        let share = spent / u32::try_from(size).expect("rafale petite");
        timings.per_frame.extend(std::iter::repeat_n(share, size));
        timings.total += spent;
    }
    timings
}

/// Remet les opérations de `generator` au moteur sans les chronométrer, par rafales de
/// [`BURST`] trames ; `bounded` : un dernier `Tick` après la dernière rafale.
pub(crate) fn admit_all(node: &mut Node, generator: &mut Generator, bounded: bool) {
    let mut size = 0;
    while let Some(sealed) = generator.next_op() {
        receive(node, sealed.frame);
        size += 1;
        if size == BURST {
            drain_timed(node, size);
            size = 0;
        }
    }
    drain_timed(node, size);
    if bounded {
        DRAINED_MS.fetch_add(1_000, Ordering::Relaxed);
        // Les vérifications du dernier `Tick` ont pu vider le seau : sans ce `Tick` à vide, la
        // révocation arrivante serait mise en attente au lieu d'être recalculée.
        tick(node);
    }
}

/// `Tick` successifs, à une seconde d'écart, tant que le moteur annonce une échéance (des trames
/// attendent leur vérification) ; au plus `size + 1`, une trame par `Tick` au minimum. Rend la
/// durée de chacun.
fn drain_timed(node: &mut Node, size: usize) -> Vec<Duration> {
    let mut spent = Vec::new();
    while node.next_deadline().is_some() && spent.len() <= size {
        DRAINED_MS.fetch_add(1_000, Ordering::Relaxed);
        let started = Instant::now();
        tick(node);
        spent.push(started.elapsed());
    }
    spent
}

/// Reçoit la révocation puis, tant que des entités attendent leur recalcul, fait des `Tick`.
pub(crate) fn revoke_timed(node: &mut Node, frame: Frame) -> Revocation {
    let started = Instant::now();
    let mut published = receive(node, frame);
    let mut worst = started.elapsed();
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

/// Ce que coûte la révocation : le pire événement, les actions publiées en tout et les `Tick`
/// du recalcul étalé.
pub(crate) struct Revocation {
    pub(crate) worst: Duration,
    pub(crate) published: usize,
    pub(crate) ticks: usize,
}

/// Journal seul : les mêmes opérations, ouvertes comme le moteur les ouvre (décodage de la trame
/// puis `open`), insérées directement dans un `MemStore`. Les `VerifiedOp` de `Sealed` ne servent
/// pas : elles retiennent plus de tas que celles que le moteur reçoit d'une trame (mesuré).
pub(crate) fn journal_only(generator: &mut Generator) -> MemStore {
    let mut store = MemStore::new();
    while let Some(sealed) = generator.next_op() {
        let Ok(FrameBody::Envelope(envelope)) = decode_frame(&sealed.frame) else {
            panic!("une enveloppe unitaire attendue");
        };
        store
            .insert(open(envelope).expect("signature valide"))
            .expect("insertion");
    }
    store
}
