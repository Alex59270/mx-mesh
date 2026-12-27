//! Harnais des cibles `engine_*` : un script d'octets devient une suite d'événements remis à un
//! moteur, et les invariants sont contrôlés après chacun.
//!
//! Le script est lu par [`run`] ; [`Script`] est son écriture, employée par l'exemple qui produit
//! les graines.

mod frames;
mod script;

use std::collections::BTreeSet;

use mx_core::{EntityName, Millis, NodeId, OpId, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_custody::{GuardFactor, RetransmitConfig, RetransmitSeed, StaticPolicy};
use mx_engine::{
    decode_frame, Action, Engine, EngineConfig, Event, HostTime, Ingestion, LinkId, Output,
    ReleasedBytes,
};
use mx_ports::{Frame, LocalWrite, Signer, Store};
use mx_registry::Registry;
use mx_store_mem::MemStore;

pub use frames::{composite, ADMIN_SEED, NODE_SEED, PEER_SEEDS};
pub use script::{Advance, Script};

use frames::World;
use script::Reader;

/// Identifiants de lien que le script tire, à partir de 0 : chacun peut être ouvert, et une trame
/// peut arriver d'un lien qui ne l'est pas.
const LINK_IDS: u32 = 5;

/// Trames remises au moteur par script, répétitions comprises.
const MAX_DELIVERIES: u32 = 1_024;

/// Trames émises gardées pour être renvoyées au moteur.
const MAX_SENT_KEPT: usize = 32;

/// Instant de départ, en millisecondes Unix.
pub const START_UNIX: UnixMillis = UnixMillis(0x019b_76da_a800);

/// Temps monotone de départ.
const START_MONOTONIC: u64 = 10_000;

type Node = Engine<MemStore, Ed25519Signer>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Profile {
    Default,
    Class0,
}

impl Profile {
    fn config(self) -> EngineConfig {
        match self {
            Self::Default => EngineConfig::default(),
            Self::Class0 => EngineConfig::class_0(),
        }
    }
}

/// Ce qu'un script a fait faire au moteur ; sert à vérifier que les graines sont admises.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct Report {
    /// Opérations insérées, dans l'ordre.
    pub inserted: Vec<OpId>,
    pub refused: Vec<String>,
    /// Erreurs des écritures locales ; celle d'un autre événement fait paniquer [`run`].
    pub errors: Vec<String>,
    pub secured: u64,
    pub published: u64,
    pub sent: u64,
    /// Les dernières trames émises, `MAX_SENT_KEPT` au plus.
    pub last_sent: Vec<Frame>,
    pub verifies: u64,
}

/// Seau de référence, en millièmes de vérification : il part de la rafale, ne reçoit que le temps
/// monotone écoulé et contient au moins ce que contient celui du moteur. Une dépense qu'il ne
/// couvre pas veut dire que le moteur a vérifié plus que sa rafale (une part au moins par membre)
/// et son débit ne permettent.
struct Allowance {
    credit: u128,
    cap: u128,
    per_milli: u128,
    refilled_at: Option<u64>,
}

impl Allowance {
    fn of(config: &EngineConfig) -> Option<Self> {
        let budget = config.admission.verif_budget?;
        let burst = u128::from(budget.burst.get());
        // À un remplissage, le moteur compte une part par lien ouvert, plus une pour les liens non
        // ouverts seulement si l'un d'eux a un travail en file : jamais plus que d'identifiants.
        let shares = u128::from(LINK_IDS);
        Some(Self {
            credit: burst * 1_000,
            cap: burst.max(shares) * 1_000,
            per_milli: u128::from(budget.per_second.get()),
            refilled_at: None,
        })
    }

    fn refill(&mut self, monotonic: u64) {
        let since = self
            .refilled_at
            .map_or(0, |at| monotonic.saturating_sub(at));
        self.refilled_at = Some(self.refilled_at.map_or(monotonic, |at| at.max(monotonic)));
        self.credit = self
            .cap
            .min(self.credit + u128::from(since) * self.per_milli);
    }

    fn spend(&mut self, verifies: u64) {
        let cost = u128::from(verifies) * 1_000;
        assert!(
            cost <= self.credit,
            "{verifies} vérifications pour {} millièmes permis",
            self.credit
        );
        self.credit -= cost;
    }
}

struct Harness {
    node: Node,
    config: EngineConfig,
    world: World,
    unix: u64,
    monotonic: u64,
    open: BTreeSet<LinkId>,
    allowance: Option<Allowance>,
    deliveries: u32,
    report: Report,
}

impl Harness {
    fn new(profile: Profile) -> Self {
        let config = profile.config();
        let world = World::new();
        let own = world.node.public_key();
        let mut registry: Registry = world.registry();
        let mut store = MemStore::new();
        for op in frames::registry_ops() {
            registry.admit(op).expect("opération de registre valide");
            store.insert(op.clone()).expect("journal en mémoire");
        }
        let custody = StaticPolicy::with_retransmit(
            own,
            world.peers.iter().map(Signer::public_key),
            GuardFactor::new(2),
            RetransmitConfig::new(Millis(1_000), Millis(8_000), RetransmitSeed(0)),
        )
        .expect("assez de gardiens");
        let node = Engine::new(store, frames::node_signer(), registry, config, custody);
        Self {
            allowance: Allowance::of(&config),
            node,
            config,
            world,
            unix: START_UNIX.0,
            monotonic: START_MONOTONIC,
            open: BTreeSet::new(),
            deliveries: 0,
            report: Report::default(),
        }
    }

    fn now(&self) -> HostTime {
        HostTime::new(UnixMillis(self.unix), Millis(self.monotonic))
    }

    fn handle(&mut self, event: Event) {
        let down = match &event {
            Event::LinkUp { link, .. } => {
                self.open.insert(*link);
                None
            }
            Event::LinkDown { link } => Some(*link),
            _ => None,
        };
        if let Some(link) = down {
            self.open.remove(&link);
        } else if let Some(allowance) = self.allowance.as_mut() {
            allowance.refill(self.monotonic);
        }
        let local_write = matches!(event, Event::LocalWrite { .. });
        let before = self.node.metrics().energy().verify_strict;
        let outcome = self.node.handle(event);
        let verifies = self.node.metrics().energy().verify_strict - before;
        self.report.verifies += verifies;
        if let Some(allowance) = self.allowance.as_mut() {
            allowance.spend(verifies);
        }
        match outcome {
            Ok(output) => self.observe(output),
            Err(error) => {
                assert!(local_write, "erreur hors d'une écriture locale : {error}");
                self.report.errors.push(error.to_string());
            }
        }
        self.check_queues();
    }

    fn observe(&mut self, output: Output) {
        for action in output.actions {
            match action {
                Action::Send { to, frame } => {
                    assert!(self.open.contains(&to), "envoi sur un lien fermé");
                    let budget = self.node.link_frame_budget(to).0;
                    assert!(
                        frame.bytes.len() <= budget,
                        "trame de {} o pour un budget de {budget}",
                        frame.bytes.len()
                    );
                    assert!(decode_frame(&frame).is_ok(), "trame émise illisible");
                    self.report.sent += 1;
                    if self.report.last_sent.len() == MAX_SENT_KEPT {
                        self.report.last_sent.remove(0);
                    }
                    self.report.last_sent.push(frame);
                }
                Action::Publish(_) => self.report.published += 1,
                Action::Secured(_) => self.report.secured += 1,
                _ => {}
            }
        }
        for ingestion in output.ingestions {
            match ingestion {
                Ingestion::Inserted(id) => {
                    self.report.inserted.push(id);
                    self.world.remember_id(id);
                }
                Ingestion::Refused(refusal) => self.report.refused.push(refusal.to_string()),
                _ => {}
            }
        }
    }

    /// Les files que le moteur expose. La file des réponses, celle des messages de réconciliation
    /// et le dictionnaire de noms n'ont pas d'accesseur.
    fn check_queues(&self) {
        let metrics = self.node.metrics();
        let levels = metrics.levels();
        let at_most = |what: &str, held: u64, capacity: usize| {
            assert!(
                held <= capacity as u64,
                "{what} : {held} pour une capacité de {capacity}"
            );
        };
        at_most(
            "attente de parents",
            levels.awaiting_parents,
            self.config.parents_wait_capacity.get(),
        );
        at_most(
            "attente de références",
            levels.awaiting_references,
            self.config.unverified_wait_capacity.get(),
        );
        at_most(
            "trames différées",
            levels.deferred_frames,
            self.config.unverified_wait_capacity.get(),
        );
        if let Some(capacity) = self.config.state_cache_capacity {
            at_most("états en mémoire", levels.cached_states, capacity.get());
        }
        at_most(
            "preuves d'horloge",
            self.node.clock_evidence_len() as u64,
            2 * self.config.clock_guard.evidence_capacity.get(),
        );
        at_most(
            "liens comptés",
            metrics.links().len() as u64,
            self.open.len(),
        );
    }

    fn deliver(&mut self, from: LinkId, peer: NodeId, frame: &Frame, times: u32) {
        for _ in 0..times {
            if self.deliveries == MAX_DELIVERIES {
                return;
            }
            self.deliveries += 1;
            let now = self.now();
            self.handle(Event::FrameReceived {
                from,
                peer,
                frame: frame.clone(),
                now,
            });
        }
    }

    fn step(&mut self, script: &mut Reader<'_>) -> Option<()> {
        match script.u8()? % 8 {
            script::RAW => {
                let (from, peer, times) = self.header(script)?;
                let len = usize::from(script.u16()?);
                let frame = Frame {
                    bytes: script.bytes(len).to_vec(),
                };
                self.deliver(from, peer, &frame, times);
            }
            script::TICK => {
                self.clock(script)?;
                let now = self.now();
                self.handle(Event::Tick { now });
            }
            script::LINK_UP => {
                let link = link(script.u8()?);
                self.clock(script)?;
                let now = self.now();
                self.handle(Event::LinkUp { link, now });
            }
            script::LINK_DOWN => {
                let link = link(script.u8()?);
                self.handle(Event::LinkDown { link });
            }
            script::LINK_READY => {
                let link = link(script.u8()?);
                let bytes = ReleasedBytes(usize::from(script.u16()?));
                self.clock(script)?;
                let now = self.now();
                self.handle(Event::LinkReady { link, bytes, now });
            }
            script::WRITE => {
                let entity: EntityName = frames::entity(script.u8()?);
                let priority = frames::priority(script.u8()?);
                let payload = frames::payload(script)?;
                self.clock(script)?;
                let now = self.now();
                self.handle(Event::LocalWrite {
                    write: LocalWrite {
                        entity,
                        priority,
                        payload,
                    },
                    now,
                });
            }
            script::BUILT => {
                let (from, peer, times) = self.header(script)?;
                let corrupt = script.u16()?;
                let count = 1 + script.u8()? % 4;
                let mut items = Vec::new();
                for _ in 0..count {
                    items.extend(self.world.item(script, self.unix)?);
                }
                if let Some(mut frame) = frames::frame_of(items) {
                    // 0 : trame intacte ; sinon l'octet de ce rang est altéré.
                    if let Some(at) = usize::from(corrupt).checked_sub(1) {
                        let len = frame.bytes.len();
                        frame.bytes[at % len] ^= 0x01;
                    }
                    self.deliver(from, peer, &frame, times);
                }
            }
            _ => {
                let (from, peer, times) = self.header(script)?;
                let at = usize::from(script.u8()?);
                let sent = &self.report.last_sent;
                if let Some(frame) = sent.get(at % sent.len().max(1)).cloned() {
                    self.deliver(from, peer, &frame, times);
                }
            }
        }
        Some(())
    }

    /// Lien, voisin, répétitions et instant d'une réception.
    fn header(&mut self, script: &mut Reader<'_>) -> Option<(LinkId, NodeId, u32)> {
        let from = link(script.u8()?);
        let peer = self.world.peer(script.u8()?);
        let repeat = script.u8()?;
        self.clock(script)?;
        // Une seule fois le plus souvent : les rafales coûtent cher.
        let times = match repeat.checked_sub(224) {
            Some(burst) => (u32::from(burst) + 1) * 16,
            None => 1,
        };
        Some((from, peer, times))
    }

    fn clock(&mut self, script: &mut Reader<'_>) -> Option<()> {
        self.unix = shifted(self.unix, script.u8()?, script.u8()?);
        self.monotonic = shifted(self.monotonic, script.u8()?, script.u8()?);
        Some(())
    }
}

fn link(byte: u8) -> LinkId {
    LinkId(u32::from(byte) % LINK_IDS)
}

/// `at` avancé, inchangé ou reculé de `delta << scale`, borné aux valeurs de `u64`. Les grandes
/// échelles sont rares : l'horloge reste le plus souvent proche de son départ.
fn shifted(at: u64, delta: u8, scale: u8) -> u64 {
    let scale = if scale < 0xf0 { scale % 16 } else { scale % 64 };
    let moved = i128::from(at) + (i128::from(delta.cast_signed()) << scale);
    u64::try_from(moved.clamp(0, i128::from(u64::MAX))).unwrap_or(u64::MAX)
}

/// Exécute le script `data` sur un moteur neuf de profil `profile`.
///
/// # Panics
///
/// Si un invariant est violé.
pub fn run(profile: Profile, data: &[u8]) -> Report {
    let mut harness = Harness::new(profile);
    let mut script = Reader::new(data);
    while harness.step(&mut script).is_some() {}
    harness.report
}

/// Identifiants d'opérations connus du harnais.
type Known = Vec<OpId>;

/// Clé publique d'un membre du réseau.
fn node_id(key: PublicKey) -> NodeId {
    NodeId(key.0)
}
