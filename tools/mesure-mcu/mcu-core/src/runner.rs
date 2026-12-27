use core::fmt;
use core::num::NonZeroUsize;
use core::sync::atomic::{AtomicUsize, Ordering};

use mx_core::{NodeId, PublicKey, UnixMillis};
use mx_crypto::open;
use mx_custody::StaticPolicy;
use mx_engine::{decode_frame, Engine, EngineConfig, Event, FrameBody, HostTime, LinkId};
use mx_ports::{AllowAll, Frame, Store};
use mx_registry::Registry;

use crate::corpus::CorpusReader;
use crate::metrics::{HeapMetrics, HeapSamples};
#[cfg(not(feature = "signature"))]
use crate::signer::CountingSigner;
#[cfg(feature = "signature")]
use crate::signer::Ed25519CountingSigner;
use crate::store::BTreeStore;

/// Rafale de trames remise avant vidage des `Tick`, alignée sur `unverified_wait_capacity`
/// de la classe 0 (identique à `crates/mx-sim/examples/mesures_classe0/scenario.rs`).
pub const BURST: usize = 16;

/// `max_recalc_per_tick` fixé à la construction par `MX_RECALC_BUDGET` ; `None` (variable
/// absente) : la valeur de `EngineConfig::class_0()`, et un firmware inchangé.
const RECALC_BUDGET: Option<NonZeroUsize> = match option_env!("MX_RECALC_BUDGET") {
    Some(raw) => Some(parse_budget(raw)),
    None => None,
};

/// Évalué à la compilation : une valeur invalide arrête la construction.
const fn parse_budget(raw: &str) -> NonZeroUsize {
    let digits = raw.as_bytes();
    let mut value = 0usize;
    let mut idx = 0;
    while idx < digits.len() {
        assert!(
            digits[idx].is_ascii_digit(),
            "MX_RECALC_BUDGET : entier attendu"
        );
        value = value * 10 + (digits[idx] - b'0') as usize;
        idx += 1;
    }
    match NonZeroUsize::new(value) {
        Some(budget) => budget,
        None => panic!("MX_RECALC_BUDGET : entier strictement positif attendu"),
    }
}

const FROM: LinkId = LinkId(7);
const PEER: NodeId = NodeId([0; 32]);
#[cfg(not(feature = "signature"))]
const LOCAL_NODE_KEY: PublicKey = PublicKey([0x09; 32]);

/// Sonde fournie par l'environnement (hôte ou firmware bare-metal) pour observer le tas,
/// l'avancement (pour le diagnostic OOM) et, en option, les instructions émulées.
pub trait Probe {
    fn live_bytes(&self) -> usize;
    fn peak_bytes(&self) -> usize;
    fn reset_peak(&mut self);
    fn on_admitted(&mut self, _count: usize, _total: usize) {}
    fn on_phase(&mut self, _phase: Phase) {}
    fn read_instructions(&mut self) -> Option<u64> {
        None
    }
    /// Un événement de la révocation : `index` 0 pour la trame, puis un par `Tick` de recalcul ;
    /// `rebuilds` compte les lectures du journal d'une entité (une par reconstruction).
    #[cfg(feature = "detail")]
    fn on_recalc_event(&mut self, _index: usize, _rebuilds: usize, _actions: usize, _insns: u64) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Init,
    Admit,
    Revoke,
    JournalOnly,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunReport {
    pub entities: u32,
    pub ops_per_entity: u32,
    pub seed: u64,
    pub admitted_ops: usize,
    pub published_on_revoke: usize,
    pub recalc_ticks: usize,
    pub sign_calls: usize,
    pub heap: HeapMetrics,
    pub emulated_admit_insns: Option<u64>,
    pub emulated_revoke_frame_insns: Option<u64>,
    pub emulated_revoke_tick_worst_insns: Option<u64>,
    pub emulated_revoke_worst_insns: Option<u64>,
    pub emulated_revoke_total_insns: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunError {
    InvalidEnrolmentFrame,
    InvalidEnrolmentSignature,
    RegistrySetup,
    EngineHandle,
    UnexpectedPublishedCount { expected: usize, actual: usize },
    JournalDecode,
    JournalOpen,
    JournalInsert,
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEnrolmentFrame => write!(f, "trame d'enrôlement invalide"),
            Self::InvalidEnrolmentSignature => write!(f, "signature d'enrôlement invalide"),
            Self::RegistrySetup => write!(f, "échec d'initialisation du registre"),
            Self::EngineHandle => write!(f, "erreur retournée par Engine::handle"),
            Self::UnexpectedPublishedCount { expected, actual } => {
                write!(
                    f,
                    "publications après révocation : attendu {expected}, obtenu {actual}"
                )
            }
            Self::JournalDecode => write!(f, "décodage d'une trame du journal seul impossible"),
            Self::JournalOpen => write!(f, "ouverture d'une enveloppe du journal seul impossible"),
            Self::JournalInsert => write!(f, "insertion dans le journal seul impossible"),
        }
    }
}

fn host(now: UnixMillis) -> HostTime {
    HostTime::new(now, mx_core::Millis(now.0))
}

#[cfg(not(feature = "signature"))]
fn local_signer(calls: &AtomicUsize) -> CountingSigner<'_> {
    CountingSigner::new(LOCAL_NODE_KEY, calls)
}

#[cfg(feature = "signature")]
fn local_signer(calls: &AtomicUsize) -> Ed25519CountingSigner<'_> {
    Ed25519CountingSigner::new(core::hint::black_box([9; 32]), calls)
}

fn receive<S: Store, G: mx_ports::Signer>(
    node: &mut Engine<S, G, AllowAll>,
    frame_bytes: &[u8],
    now: UnixMillis,
) -> Result<usize, RunError> {
    let out = node
        .handle(Event::FrameReceived {
            from: FROM,
            peer: PEER,
            frame: Frame {
                bytes: frame_bytes.to_vec(),
            },
            now: host(now),
        })
        .map_err(|_| RunError::EngineHandle)?;
    Ok(out.actions.len())
}

fn tick<S: Store, G: mx_ports::Signer>(
    node: &mut Engine<S, G, AllowAll>,
    now: UnixMillis,
) -> Result<usize, RunError> {
    let out = node
        .handle(Event::Tick { now: host(now) })
        .map_err(|_| RunError::EngineHandle)?;
    Ok(out.actions.len())
}

/// Pas de temps d'un `Tick` de vidage : de quoi remplir le seau des vérifications.
const DRAIN_STEP_MS: u64 = 1_000;

fn drain_ticks<S: Store, G: mx_ports::Signer>(
    node: &mut Engine<S, G, AllowAll>,
    size: usize,
    now: &mut UnixMillis,
) -> Result<(), RunError> {
    let mut spent = 0;
    while node.next_deadline().is_some() && spent <= size {
        now.0 = now.0.saturating_add(DRAIN_STEP_MS);
        let _ = tick(node, *now)?;
        spent += 1;
    }
    Ok(())
}

/// Exécute le protocole de mesure classe 0 sur un corpus binaire pré-signé.
///
/// # Errors
///
/// Rend [`RunError`] si le corpus, le registre ou le moteur échoue ou si toutes les entités
/// attendues ne sont pas republiées après la révocation.
pub fn run_class_0(
    corpus: &CorpusReader<'_>,
    probe: &mut impl Probe,
) -> Result<RunReport, RunError> {
    probe.on_phase(Phase::Init);
    let header = corpus.header();
    let mut now = UnixMillis(header.base_hlc >> 16);
    let total = usize::try_from(header.op_count).unwrap_or(usize::MAX);

    let enrol_frame = Frame {
        bytes: corpus.enrolment_frame().to_vec(),
    };
    let FrameBody::Envelope(enrol_env) =
        decode_frame(&enrol_frame).map_err(|_| RunError::InvalidEnrolmentFrame)?
    else {
        return Err(RunError::InvalidEnrolmentFrame);
    };
    let enrol_verified = open(enrol_env).map_err(|_| RunError::InvalidEnrolmentSignature)?;
    let mut registry =
        Registry::new("t1", [PublicKey(header.admin_key)]).map_err(|_| RunError::RegistrySetup)?;
    registry
        .admit(&enrol_verified)
        .map_err(|_| RunError::RegistrySetup)?;
    drop(enrol_verified);
    drop(enrol_frame);

    let sign_calls = AtomicUsize::new(0);
    let mut config = EngineConfig::class_0();
    if let Some(budget) = RECALC_BUDGET {
        config.max_recalc_per_tick = Some(budget);
    }
    let has_verif_cap = config.admission.verif_budget.is_some();

    let base = probe.live_bytes();
    let mut node = Engine::with_access(
        BTreeStore::new(),
        local_signer(&sign_calls),
        registry,
        config,
        StaticPolicy::unsecured(),
        AllowAll,
    );

    probe.on_phase(Phase::Admit);
    probe.reset_peak();
    let admit_start = probe.read_instructions();
    let mut burst_size = 0usize;
    let mut admitted_ops = 0usize;
    for frame in corpus.frames() {
        let _ = receive(&mut node, frame, now)?;
        admitted_ops += 1;
        probe.on_admitted(admitted_ops, total);
        burst_size += 1;
        if burst_size == BURST {
            drain_ticks(&mut node, burst_size, &mut now)?;
            burst_size = 0;
        }
    }
    if burst_size > 0 {
        drain_ticks(&mut node, burst_size, &mut now)?;
    }
    if has_verif_cap {
        now.0 = now.0.saturating_add(DRAIN_STEP_MS);
        let _ = tick(&mut node, now)?;
    }
    let admit_end = probe.read_instructions();
    let emulated_admit_insns = match (admit_start, admit_end) {
        (Some(start), Some(end)) => Some(end.saturating_sub(start)),
        _ => None,
    };

    let ingest_peak = probe.peak_bytes();
    let stable = probe.live_bytes();

    probe.on_phase(Phase::Revoke);
    probe.reset_peak();
    #[cfg(feature = "detail")]
    let _ = crate::store::take_rebuilds();
    let rev_start = probe.read_instructions();
    let mut published = receive(&mut node, corpus.revocation_frame(), now)?;
    let rev_after_frame = probe.read_instructions();
    let emulated_revoke_frame_insns = match (rev_start, rev_after_frame) {
        (Some(start), Some(end)) => Some(end.saturating_sub(start)),
        _ => None,
    };
    #[cfg(feature = "detail")]
    probe.on_recalc_event(
        0,
        crate::store::take_rebuilds(),
        published,
        emulated_revoke_frame_insns.unwrap_or(0),
    );
    let mut worst_tick_insns: Option<u64> = None;
    let mut worst_insns = emulated_revoke_frame_insns;

    let mut recalc_ticks = 0usize;
    while node.awaiting_recalc() > 0 {
        let t_start = probe.read_instructions();
        let actions = tick(&mut node, now)?;
        published += actions;
        let t_end = probe.read_instructions();
        #[cfg(feature = "detail")]
        probe.on_recalc_event(
            recalc_ticks + 1,
            crate::store::take_rebuilds(),
            actions,
            t_end.unwrap_or(0).saturating_sub(t_start.unwrap_or(0)),
        );
        if let (Some(start), Some(end)) = (t_start, t_end) {
            let delta = end.saturating_sub(start);
            worst_tick_insns = Some(worst_tick_insns.map_or(delta, |prev| prev.max(delta)));
            worst_insns = Some(worst_insns.map_or(delta, |prev| prev.max(delta)));
        }
        recalc_ticks += 1;
    }
    let rev_end = probe.read_instructions();
    let emulated_revoke_total_insns = match (rev_start, rev_end) {
        (Some(start), Some(end)) => Some(end.saturating_sub(start)),
        _ => None,
    };

    let expected = if header.ops_per_entity > 1 {
        usize::try_from(header.entities).unwrap_or(usize::MAX)
    } else {
        0
    };
    if published != expected {
        return Err(RunError::UnexpectedPublishedCount {
            expected,
            actual: published,
        });
    }

    let revoke_peak = probe.peak_bytes();
    drop(node);

    probe.on_phase(Phase::JournalOnly);
    let journal_base = probe.live_bytes();
    let mut journal_store = BTreeStore::new();
    for frame in corpus.frames() {
        let wrapped = Frame {
            bytes: frame.to_vec(),
        };
        let FrameBody::Envelope(envelope) =
            decode_frame(&wrapped).map_err(|_| RunError::JournalDecode)?
        else {
            return Err(RunError::JournalDecode);
        };
        let verified = open(envelope).map_err(|_| RunError::JournalOpen)?;
        let _ = journal_store
            .insert(verified)
            .map_err(|_| RunError::JournalInsert)?;
    }
    let journal = probe.live_bytes().saturating_sub(journal_base);
    drop(journal_store);

    probe.on_phase(Phase::Done);
    let heap = HeapMetrics::from_samples(HeapSamples {
        base,
        ingest_peak,
        stable,
        revoke_peak,
        journal,
    });

    Ok(RunReport {
        entities: header.entities,
        ops_per_entity: header.ops_per_entity,
        seed: header.seed,
        admitted_ops,
        published_on_revoke: published,
        recalc_ticks,
        sign_calls: sign_calls.load(Ordering::Relaxed),
        heap,
        emulated_admit_insns,
        emulated_revoke_frame_insns,
        emulated_revoke_tick_worst_insns: worst_tick_insns,
        emulated_revoke_worst_insns: worst_insns,
        emulated_revoke_total_insns,
    })
}

#[cfg(test)]
mod tests {
    use alloc::format;
    use alloc::vec;
    use alloc::vec::Vec;

    use mx_core::{EntityName, Hlc, OpId, Operation, Priority, UnixMillis};
    use mx_crdt::Mutation;
    use mx_crypto::{seal_verified, Ed25519Signer};
    use mx_engine::encode_envelope_frame;
    use mx_ports::Signer;
    use mx_transport_sim::{Random, SplitMix64};

    use crate::corpus::{CorpusReader, CORPUS_MAGIC, CORPUS_VERSION};
    use crate::runner::{run_class_0, Probe};

    struct DummyProbe {
        insns: u64,
    }

    impl Probe for DummyProbe {
        fn live_bytes(&self) -> usize {
            0
        }
        fn peak_bytes(&self) -> usize {
            0
        }
        fn reset_peak(&mut self) {}
        fn read_instructions(&mut self) -> Option<u64> {
            self.insns += 100;
            Some(self.insns)
        }
    }

    fn build_signed_corpus(entities: usize, ops_per_entity: usize, seed: u64) -> Vec<u8> {
        let admin = Ed25519Signer::from_seed([0xa1; 32]);
        let mut writer_seed = [0x07; 32];
        writer_seed[..8].copy_from_slice(&seed.to_be_bytes());
        let writer = Ed25519Signer::from_seed(writer_seed);
        let base_hlc: u64 = 0x019b_76da_a800_0000;

        let (enrol_entity, enrol_payload) =
            mx_registry::enrolment("t1", &writer.public_key()).expect("enrôlement");
        let enrol_op = Operation::new(
            enrol_entity,
            Vec::new(),
            Hlc::from_raw(1_000),
            admin.public_key(),
            Priority::Flash,
            enrol_payload,
        )
        .expect("enrôlement valide");
        let (enrol_env, _) = seal_verified(enrol_op, &admin).expect("scellement");
        let enrol_frame = encode_envelope_frame(&enrol_env, 400).expect("tient");

        let names: Vec<EntityName> = (0..entities)
            .map(|idx| {
                format!("/t1/c42/state/track/{idx:04x}")
                    .parse()
                    .expect("nom")
            })
            .collect();
        let mut last: Vec<Option<OpId>> = vec![None; entities];
        let mut rng = SplitMix64::new(seed ^ 0x5eed);
        let total = entities * ops_per_entity;
        let mut frames = Vec::with_capacity(total);
        for index in 0..total {
            let entity = index % entities;
            let round = index / entities;
            let mut value = [0u8; 16];
            for chunk in value.chunks_mut(8) {
                chunk.copy_from_slice(&rng.next_u64().to_be_bytes());
            }
            let hlc = base_hlc + 100 + (round * entities + entity) as u64;
            let parents: Vec<OpId> = last[entity].into_iter().collect();
            let op = Operation::new(
                names[entity].clone(),
                parents,
                Hlc::from_raw(hlc),
                writer.public_key(),
                Priority::Routine,
                Mutation::Set(value.to_vec()).encode().expect("encodable"),
            )
            .expect("op valide");
            let (env, verified) = seal_verified(op, &writer).expect("scellement");
            last[entity] = Some(verified.id());
            frames.push(encode_envelope_frame(&env, 400).expect("tient").bytes);
        }

        let horizon = base_hlc + 100 + entities as u64 - 1;
        let (rev_entity, rev_payload) =
            mx_registry::revocation("t1", &writer.public_key(), Hlc::from_raw(horizon))
                .expect("révocation");
        let rev_op = Operation::new(
            rev_entity,
            Vec::new(),
            Hlc::from_raw(base_hlc + 100 + total as u64 + 2_000),
            admin.public_key(),
            Priority::Flash,
            rev_payload,
        )
        .expect("révocation valide");
        let (rev_env, _) = seal_verified(rev_op, &admin).expect("scellement");
        let rev_frame = encode_envelope_frame(&rev_env, 400).expect("tient");

        let mut out = Vec::new();
        out.extend_from_slice(&CORPUS_MAGIC);
        out.push(CORPUS_VERSION);
        out.extend_from_slice(&[0u8; 3]);
        out.extend_from_slice(&(entities as u32).to_le_bytes());
        out.extend_from_slice(&(ops_per_entity as u32).to_le_bytes());
        out.extend_from_slice(&seed.to_le_bytes());
        out.extend_from_slice(&base_hlc.to_le_bytes());
        out.extend_from_slice(&admin.public_key().0);
        out.extend_from_slice(&(enrol_frame.bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&enrol_frame.bytes);
        out.extend_from_slice(&(rev_frame.bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&rev_frame.bytes);
        out.extend_from_slice(&(frames.len() as u32).to_le_bytes());
        for frame in &frames {
            out.extend_from_slice(&(frame.len() as u16).to_le_bytes());
            out.extend_from_slice(frame);
        }
        let _ = UnixMillis(base_hlc >> 16);
        out
    }

    #[test]
    fn class_0_runner_admits_revokes_and_never_signs() {
        let blob = build_signed_corpus(16, 4, 1);
        let reader = CorpusReader::parse(&blob).expect("corpus");
        let mut probe = DummyProbe { insns: 0 };
        let report = run_class_0(&reader, &mut probe).expect("exécution classe 0");
        assert_eq!(report.admitted_ops, 64);
        assert_eq!(report.published_on_revoke, 16);
        assert_eq!(report.recalc_ticks, 2);
        assert_eq!(report.sign_calls, 0);
        assert!(report.emulated_admit_insns.is_some());
        assert!(report.emulated_revoke_frame_insns.is_some());
        assert!(report.emulated_revoke_tick_worst_insns.is_some());
        assert!(report.emulated_revoke_worst_insns.is_some());
    }

    #[cfg(feature = "detail")]
    #[test]
    fn each_recalc_tick_rebuilds_one_entity_per_publication() {
        #[derive(Default)]
        struct Detail {
            events: Vec<(usize, usize)>,
        }
        impl Probe for Detail {
            fn live_bytes(&self) -> usize {
                0
            }
            fn peak_bytes(&self) -> usize {
                0
            }
            fn reset_peak(&mut self) {}
            fn on_recalc_event(&mut self, _: usize, rebuilds: usize, actions: usize, _: u64) {
                self.events.push((rebuilds, actions));
            }
        }
        let blob = build_signed_corpus(20, 4, 1);
        let reader = CorpusReader::parse(&blob).expect("corpus");
        let mut probe = Detail::default();
        run_class_0(&reader, &mut probe).expect("exécution classe 0");
        assert_eq!(probe.events, vec![(0, 0), (8, 8), (8, 8), (4, 4)]);
    }
}
