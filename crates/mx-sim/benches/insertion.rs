//! Mesure d'insertion de la tranche 3 : ops/s, vérification comprise, sur le
//! chemin `FrameReceived` -> journal -> store mémoire. Forme 0 (unitaire), forme 1 (lot) et
//! forme 2 (lot avec preuve), N = 1, 10, 50.
//!
//! Trois lignes par cas, toutes en temps par opération (temps du groupe divisé par N) :
//! - `base` : l'ouverture de `mx-crypto` seule, sur l'enveloppe déjà décodée (ligne de base
//!   de la mesure) ;
//! - `decode+base` : `decode_frame` puis la même ouverture : isole le décodage de la trame ;
//! - `moteur` : `Engine::handle(FrameReceived)` sur un moteur neuf (registre, journal, horloge,
//!   dictionnaire des noms, store mémoire vide).
//!
//! Chaque exécution a sa graine (clé de l'auteur, donc signatures et identifiants) ; le moteur
//! et le store sont refaits avant chaque mesure, hors du chronométrage, de sorte que chaque
//! opération est réellement insérée (le banc le vérifie avant de mesurer).
//!
//! La valeur utile est de 64 octets. Le contenu d'une `obs` est ces 64 octets ; celui d'un
//! `state` est la mutation registre canonique qui les porte, soit 68 octets.
//!
//! `cargo bench -p mx-sim --bench insertion` ; `MX_RUNS`, `MX_MEASURES` et `MX_FORM3_MEASURES`
//! réduisent la mesure pour un essai.

use mx_ports::AllowAll;
use std::collections::HashMap;
use std::hint::black_box;
use std::process::Command;
use std::time::{Duration, Instant};

use mx_core::{
    AuthorFingerprint, CompressedUnit, EntityName, Envelope, Hlc, OpId, Operation, ParentPrefix,
    Priority, PublicKey, Resolver, ShortNameId, UnixMillis, VerifiedOp, DEFAULT_MAX_DRIFT_MS,
};
use mx_crdt::Mutation;
use mx_crypto::{
    author_fingerprint, compress_short, op_id, open, open_batch, open_compressed, open_proof, seal,
    seal_batch, seal_batch_proof, seal_verified, Ed25519Signer, NameDictionary,
};
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_envelope_frame, Engine, EngineConfig, Event,
    FrameBody, HostTime, Ingestion, LinkId, DEFAULT_NAME_DICTIONARY_CAPACITY,
};
use mx_ports::{Frame, Signer, Store};
use mx_registry::Registry;
use mx_store_mem::MemStore;

#[path = "../../mx-crypto/benches/stats.rs"]
mod stats;

fn host(now: UnixMillis) -> HostTime {
    HostTime::new(now, mx_core::Millis(now.0))
}

const FIRST_SEED: u8 = 0x07;
const ADMIN_SEED: [u8; 32] = [0xa1; 32];
const THEATRE: &str = "t1";
/// 2026-01-01T00:00:00Z, compteur 0 : le HLC des données de référence de `mx-crypto`.
const HLC_2026: u64 = 1_767_225_600_000 << 16;
const NOW: UnixMillis = UnixMillis(1_767_225_600_000);
const VALUE_LEN: usize = 64;
const SIZES: [usize; 3] = [1, 10, 50];
const LINK: LinkId = LinkId(1);
const PREFILL_STORE_LEN: usize = 10_000;
const DEFAULT_FORM3_MEASURES: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Obs,
    /// Chaîne : chaque `state` a pour parent le précédent, le premier n'a pas de parent.
    State,
}

impl Kind {
    const fn label(self) -> &'static str {
        match self {
            Self::Obs => "obs",
            Self::State => "state",
        }
    }

    const fn entity(self) -> &'static str {
        match self {
            Self::Obs => "/t1/c42/obs/track/7f3a",
            Self::State => "/t1/c42/state/track/7f3a",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Unit,
    Batch,
    Proof,
}

impl Form {
    const fn label(self) -> &'static str {
        match self {
            Self::Unit => "forme 0",
            Self::Batch => "forme 1",
            Self::Proof => "forme 2",
        }
    }
}

fn env_or(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

fn content(kind: Kind) -> Vec<u8> {
    let value = vec![0x22; VALUE_LEN];
    match kind {
        Kind::Obs => value,
        Kind::State => Mutation::Set(value).encode().expect("mutation registre"),
    }
}

fn chain(kind: Kind, n: usize, author: PublicKey) -> Vec<Operation> {
    let entity: EntityName = kind.entity().parse().expect("nom de référence");
    let mut ops: Vec<Operation> = Vec::with_capacity(n);
    for index in (0u64..).take(n) {
        let parents = match (kind, ops.last()) {
            (Kind::State, Some(previous)) => vec![op_id(previous)],
            _ => Vec::<OpId>::new(),
        };
        let priority = match kind {
            Kind::Obs => Priority::Routine,
            Kind::State => Priority::Immediate,
        };
        ops.push(
            Operation::new(
                entity.clone(),
                parents,
                Hlc::from_raw(HLC_2026 + index),
                author,
                priority,
                content(kind),
            )
            .expect("parents conformes à la classe"),
        );
    }
    ops
}

fn enrolment(admin: &Ed25519Signer, target: &PublicKey) -> VerifiedOp {
    let (name, payload) = mx_registry::enrolment(THEATRE, target).expect("enrôlement valide");
    let op = Operation::new(
        name,
        Vec::<OpId>::new(),
        Hlc::from_raw(1_000),
        admin.public_key(),
        Priority::Flash,
        payload,
    )
    .expect("state sans parent");
    open(seal(&op, admin).expect("auteur du signataire")).expect("signature valide")
}

/// Ce qu'une exécution (une graine) mesure : le registre qui enrôle l'auteur, et les enveloppes
/// de la forme, dans l'ordre du fil.
struct Fixture {
    registry: Registry,
    envelopes: Vec<Envelope>,
    frames: Vec<Frame>,
}

fn fixture(kind: Kind, form: Form, n: usize, seed: u8) -> Fixture {
    let author = Ed25519Signer::from_seed([seed; 32]);
    let admin = Ed25519Signer::from_seed(ADMIN_SEED);
    let mut registry = Registry::new(THEATRE, [admin.public_key()]).expect("théâtre valide");
    registry
        .admit(&enrolment(&admin, &author.public_key()))
        .expect("enrôlement valide");
    let ops = chain(kind, n, author.public_key());
    let envelopes: Vec<Envelope> = match form {
        Form::Unit => ops
            .iter()
            .map(|op| seal(op, &author).expect("scellement"))
            .collect(),
        Form::Batch => vec![seal_batch(&ops, &author).expect("scellement du lot")],
        Form::Proof => (0u32..)
            .take(n)
            .map(|position| seal_batch_proof(&ops, position, &author).expect("scellement"))
            .collect(),
    };
    let frames = envelopes
        .iter()
        .map(|envelope| encode_envelope_frame(envelope, usize::MAX).expect("trame"))
        .collect();
    Fixture {
        registry,
        envelopes,
        frames,
    }
}

fn new_engine(fixture: &Fixture) -> Engine<MemStore, Ed25519Signer, AllowAll> {
    Engine::with_access(
        MemStore::new(),
        Ed25519Signer::from_seed([0x55; 32]),
        fixture.registry.clone(),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn events(fixture: &Fixture) -> Vec<Event> {
    fixture
        .frames
        .iter()
        .map(|frame| Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LINK,
            frame: frame.clone(),
            now: host(NOW),
        })
        .collect()
}

fn open_envelope(envelope: Envelope) -> usize {
    match envelope {
        Envelope::Batch { .. } => open_batch(envelope).map_or(0, |ops| ops.len()),
        Envelope::BatchProof { .. } => usize::from(open_proof(envelope).is_ok()),
        unit => usize::from(open(unit).is_ok()),
    }
}

/// Le banc ne mesure que des insertions réussies : une trame refusée ou déjà présente fausserait
/// le temps sans qu'aucune alarme ne sonne.
fn check_inserted(fixture: &Fixture, n: usize) {
    let mut engine = new_engine(fixture);
    let mut inserted = 0_usize;
    for event in events(fixture) {
        let output = engine.handle(event).expect("moteur");
        for ingestion in output.ingestions {
            assert!(
                matches!(ingestion, Ingestion::Inserted(_)),
                "opération non insérée : {ingestion:?}"
            );
            inserted += 1;
        }
    }
    assert_eq!(inserted, n, "nombre d'opérations insérées");
}

fn timed<T>(work: impl FnOnce() -> T) -> Duration {
    let start = Instant::now();
    black_box(work());
    start.elapsed()
}

fn micros(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e6
}

struct Line {
    label: String,
    runs: Vec<Vec<Duration>>,
}

fn print(line: &Line) {
    let pooled: Vec<Duration> = line.runs.iter().flatten().copied().collect();
    let median = stats::median(&pooled);
    let p99 = stats::p99(&pooled);
    let per_run = |f: fn(&[Duration]) -> Duration| -> String {
        line.runs
            .iter()
            .map(|run| format!("{:.2}", micros(f(run))))
            .collect::<Vec<_>>()
            .join(" ")
    };
    println!(
        "{:<34} médiane {:>8.2} us  p99 {:>8.2} us | ops/s médiane {:>9.0}  p99 {:>9.0} | par exécution, médiane [{}] p99 [{}]",
        line.label,
        micros(median),
        micros(p99),
        1.0 / median.as_secs_f64(),
        1.0 / p99.as_secs_f64(),
        per_run(stats::median),
        per_run(stats::p99),
    );
}

#[derive(Clone, Copy)]
enum Variant {
    Base,
    DecodeBase,
    Engine,
}

impl Variant {
    const fn label(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::DecodeBase => "decode+base",
            Self::Engine => "moteur",
        }
    }
}

fn sample(variant: Variant, fixture: &Fixture, n: usize) -> Duration {
    let divisor = u32::try_from(n).expect("N petit");
    let total = match variant {
        Variant::Base => {
            let envelopes = fixture.envelopes.clone();
            timed(|| envelopes.into_iter().map(open_envelope).sum::<usize>())
        }
        Variant::DecodeBase => {
            let frames = fixture.frames.clone();
            timed(|| {
                frames
                    .iter()
                    .filter_map(|frame| match decode_frame(frame) {
                        Ok(FrameBody::Envelope(envelope)) => Some(open_envelope(envelope)),
                        _ => None,
                    })
                    .sum::<usize>()
            })
        }
        Variant::Engine => {
            let mut engine = new_engine(fixture);
            let events = events(fixture);
            timed(|| {
                for event in events {
                    black_box(engine.handle(event).ok());
                }
            })
        }
    };
    total / divisor
}

fn run(kind: Kind, form: Form, n: usize, variant: Variant, runs: usize, measures: usize) -> Line {
    let runs = (0..runs)
        .map(|run| {
            let seed = FIRST_SEED.saturating_add(u8::try_from(run).expect("peu d'exécutions"));
            let fixture = fixture(kind, form, n, seed);
            check_inserted(&fixture, n);
            (0..measures)
                .map(|_| sample(variant, &fixture, n))
                .collect()
        })
        .collect();
    Line {
        label: format!(
            "{} {} N={n} {}",
            kind.label(),
            form.label(),
            variant.label()
        ),
        runs,
    }
}

/// Les étapes de l'ingestion d'une opération, chacune chronométrée seule sur des structures
/// neuves, en temps par opération : ce que le moteur ajoute à `decode+base`, sans le journal
/// ni les copies de sortie. Forme 0, N opérations.
fn components(kind: Kind, n: usize, runs: usize, measures: usize) {
    let divisor = u32::try_from(n).expect("N petit");
    let mut lines: Vec<(&str, Vec<Vec<Duration>>)> = [
        "registre : is_authorized",
        "horloge : Hlc::receive",
        "dictionnaire : learn",
        "store : insert (store neuf)",
        "store : get (parent, copie)",
    ]
    .into_iter()
    .map(|label| (label, Vec::new()))
    .collect();
    for run in 0..runs {
        let seed = FIRST_SEED.saturating_add(u8::try_from(run).expect("peu d'exécutions"));
        let fixture = fixture(kind, Form::Unit, n, seed);
        let verified: Vec<VerifiedOp> = fixture
            .envelopes
            .iter()
            .map(|envelope| open(envelope.clone()).expect("signature valide"))
            .collect();
        let mut columns: Vec<Vec<Duration>> = vec![Vec::new(); lines.len()];
        for _ in 0..measures {
            let registry = &fixture.registry;
            let ops = &verified;
            let t = timed(|| {
                ops.iter()
                    .filter(|v| registry.is_authorized(&v.op().author(), v.op().hlc()))
                    .count()
            });
            columns[0].push(t / divisor);
            let t = timed(|| {
                let mut clock = Hlc::default();
                for v in ops {
                    clock = clock
                        .receive(v.op().hlc(), NOW, DEFAULT_MAX_DRIFT_MS)
                        .unwrap_or(clock);
                }
                clock
            });
            columns[1].push(t / divisor);
            let mut names = NameDictionary::new(DEFAULT_NAME_DICTIONARY_CAPACITY);
            let t = timed(|| {
                for v in ops {
                    black_box(names.learn(v.op().id()));
                }
            });
            columns[2].push(t / divisor);
            let mut store = MemStore::new();
            let copies = verified.clone();
            let t = timed(|| {
                for v in copies {
                    black_box(store.insert(v).ok());
                }
            });
            columns[3].push(t / divisor);
            let t = timed(|| {
                for v in ops {
                    for parent in v.op().parents() {
                        black_box(store.get(parent).ok());
                    }
                }
            });
            columns[4].push(t / divisor);
        }
        for (line, column) in lines.iter_mut().zip(columns) {
            line.1.push(column);
        }
    }
    for (label, runs) in lines {
        print(&Line {
            label: format!("{} forme 0 N={n} {label}", kind.label()),
            runs,
        });
    }
}

/// Hypothèse du résidu de la forme 0 : une vérification Ed25519 (~50 us) évince des caches le
/// code et les tables du journal, si bien que l'ingestion d'une trame isolée se paie à froid,
/// alors qu'une boucle sur N opérations d'un lot la paie à chaud. Même enchaînement (registre,
/// horloge, dictionnaire, store) pour une opération, avec ou sans ouverture juste avant.
fn cold_ingestion(kind: Kind, runs: usize, measures: usize) {
    for after_open in [false, true] {
        let label = if after_open {
            "ingestion d'une opération, après une ouverture"
        } else {
            "ingestion d'une opération, à chaud"
        };
        let runs: Vec<Vec<Duration>> = (0..runs)
            .map(|run| {
                let seed = FIRST_SEED.saturating_add(u8::try_from(run).expect("peu d'exécutions"));
                let fixture = fixture(kind, Form::Unit, 1, seed);
                let envelope = fixture.envelopes.first().expect("une enveloppe").clone();
                let verified = open(envelope.clone()).expect("signature valide");
                (0..measures)
                    .map(|_| {
                        let mut names = NameDictionary::new(DEFAULT_NAME_DICTIONARY_CAPACITY);
                        let mut store = MemStore::new();
                        let copy = verified.clone();
                        if after_open {
                            black_box(open(envelope.clone()).ok());
                        }
                        timed(|| {
                            let op = copy.op();
                            black_box(fixture.registry.is_authorized(&op.author(), op.hlc()));
                            black_box(
                                Hlc::default()
                                    .receive(op.hlc(), NOW, DEFAULT_MAX_DRIFT_MS)
                                    .ok(),
                            );
                            black_box(names.learn(op.id()));
                            black_box(store.insert(copy).ok());
                        })
                    })
                    .collect()
            })
            .collect();
        print(&Line {
            label: format!("{} forme 0 N=1 {label}", kind.label()),
            runs,
        });
    }
}

fn command(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map_or_else(|| "inconnu".to_owned(), |text| text.trim().to_owned())
}

fn cpu_model() -> String {
    if let Ok(identifier) = std::env::var("PROCESSOR_IDENTIFIER") {
        return identifier;
    }
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|info| {
            info.lines()
                .find(|line| line.starts_with("model name"))
                .and_then(|line| line.split_once(':'))
                .map(|(_, name)| name.trim().to_owned())
        })
        .unwrap_or_else(|| command("sysctl", &["-n", "machdep.cpu.brand_string"]))
}

fn header(runs: usize, measures: usize) {
    let features = include_str!("../../../Cargo.toml")
        .lines()
        .find(|line| line.trim_start().starts_with("ed25519-dalek"))
        .unwrap_or("ed25519-dalek : ligne introuvable")
        .trim();
    println!("commit : {}", command("git", &["rev-parse", "HEAD"]));
    println!(
        "arbre modifié : {}",
        if command("git", &["status", "--porcelain"]).is_empty() {
            "non"
        } else {
            "oui"
        }
    );
    println!("compilateur : {}", command("rustc", &["-V"]));
    println!("processeur : {}", cpu_model());
    println!(
        "machine : {} {}, {} threads logiques",
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::thread::available_parallelism().map_or(0, usize::from)
    );
    println!("features : {features}");
    println!(
        "{runs} exécutions de {measures} mesures, une graine par exécution à partir de {FIRST_SEED:#04x} ; \
         contenu obs {} o, state {} o ; durées par opération (temps du groupe / N), moteur neuf avant chaque mesure\n",
        content(Kind::Obs).len(),
        content(Kind::State).len()
    );
}

struct FixedResolver {
    author_fp: AuthorFingerprint,
    author: PublicKey,
    names: NameDictionary,
    parents: HashMap<ParentPrefix, OpId>,
}

impl Resolver for FixedResolver {
    fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey> {
        if fingerprint == self.author_fp {
            vec![self.author]
        } else {
            Vec::new()
        }
    }

    fn name_candidates(&self, short: ShortNameId) -> Vec<EntityName> {
        self.names.name_candidates(short)
    }

    fn parent_candidates(&self, prefix: ParentPrefix) -> Vec<OpId> {
        self.parents.get(&prefix).copied().into_iter().collect()
    }
}

struct Form3Fixture {
    registry: Registry,
    prefill: Vec<VerifiedOp>,
    warmup_frame: Frame,
    resolver: FixedResolver,
    units: Vec<CompressedUnit>,
    frames: Vec<Frame>,
}

#[derive(Clone, Copy)]
enum PrefillLayout {
    /// 9 999 opérations sur des entités distinctes + 1 racine sur l'entité mesurée :
    /// isole la recherche par préfixe sur un store de 10 000 opérations.
    MultiEntity,
    /// 10 000 opérations chaînées sur la même entité mesurée : sollicite aussi `Store::heads`.
    SingleEntity,
}

fn form3_fixture(
    prefill_len: usize,
    measures: usize,
    seed: u8,
    layout: PrefillLayout,
) -> Form3Fixture {
    assert!(
        prefill_len >= 1,
        "au moins une opération de pré-remplissage"
    );
    let author = Ed25519Signer::from_seed([seed; 32]);
    let admin = Ed25519Signer::from_seed(ADMIN_SEED);
    let mut registry = Registry::new(THEATRE, [admin.public_key()]).expect("théâtre valide");
    registry
        .admit(&enrolment(&admin, &author.public_key()))
        .expect("enrôlement valide");
    let entity: EntityName = Kind::State.entity().parse().expect("nom de référence");
    let (prefill, tail_ops) = match layout {
        PrefillLayout::SingleEntity => {
            let ops = chain(Kind::State, prefill_len + measures, author.public_key());
            let prefill: Vec<VerifiedOp> = ops[..prefill_len - 1]
                .iter()
                .map(|op| {
                    seal_verified(op.clone(), &author)
                        .expect("scellement pré-remplissage")
                        .1
                })
                .collect();
            (prefill, ops[prefill_len - 1..].to_vec())
        }
        PrefillLayout::MultiEntity => {
            let prefill: Vec<VerifiedOp> = (0..prefill_len - 1)
                .map(|index| {
                    let bg_entity: EntityName = format!("/t1/c42/state/bg/{index}")
                        .parse()
                        .expect("nom de fond valide");
                    let op = Operation::new(
                        bg_entity,
                        Vec::<OpId>::new(),
                        Hlc::from_raw(HLC_2026 + u64::try_from(index).expect("index petit")),
                        author.public_key(),
                        Priority::Immediate,
                        content(Kind::State),
                    )
                    .expect("state sans parent");
                    seal_verified(op, &author)
                        .expect("scellement pré-remplissage")
                        .1
                })
                .collect();
            let tail_ops = chain(Kind::State, 1 + measures, author.public_key());
            (prefill, tail_ops)
        }
    };
    let warmup_env = seal(&tail_ops[0], &author).expect("scellement amorce");
    let warmup_frame = encode_envelope_frame(&warmup_env, usize::MAX).expect("trame amorce");
    let mut names = NameDictionary::new(DEFAULT_NAME_DICTIONARY_CAPACITY);
    names.learn(&entity);
    let mut parents = HashMap::with_capacity(measures);
    let mut units = Vec::with_capacity(measures);
    let mut frames = Vec::with_capacity(measures);
    for window in tail_ops.windows(2) {
        let parent_id = op_id(&window[0]);
        parents.insert(parent_id.prefix(), parent_id);
        let env = seal(&window[1], &author).expect("scellement forme 3");
        let unit = compress_short(&env).expect("compression forme 3");
        let frame = encode_compressed_frame(&unit, usize::MAX).expect("trame forme 3");
        units.push(unit);
        frames.push(frame);
    }
    let resolver = FixedResolver {
        author_fp: author_fingerprint(&author.public_key()),
        author: author.public_key(),
        names,
        parents,
    };
    Form3Fixture {
        registry,
        prefill,
        warmup_frame,
        resolver,
        units,
        frames,
    }
}

fn new_prefilled_engine(fixture: &Form3Fixture) -> Engine<MemStore, Ed25519Signer, AllowAll> {
    let mut store = MemStore::new();
    for op in &fixture.prefill {
        store.insert(op.clone()).expect("insertion pré-remplissage");
    }
    let mut engine = Engine::with_access(
        store,
        Ed25519Signer::from_seed([0x55; 32]),
        fixture.registry.clone(),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let output = engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LINK,
            frame: fixture.warmup_frame.clone(),
            now: host(NOW),
        })
        .expect("moteur amorce");
    assert!(
        matches!(output.ingestions.as_slice(), [Ingestion::Inserted(_)]),
        "amorce non insérée : {:?}",
        output.ingestions
    );
    engine
}

fn check_inserted_form3(fixture: &Form3Fixture) {
    for unit in &fixture.units {
        assert!(
            open_compressed(unit, &fixture.resolver).is_ok(),
            "ouverture forme 3 échouée"
        );
    }
    let mut engine = new_prefilled_engine(fixture);
    let mut inserted = 0_usize;
    for frame in &fixture.frames {
        let output = engine
            .handle(Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: LINK,
                frame: frame.clone(),
                now: host(NOW),
            })
            .expect("moteur forme 3");
        for ingestion in output.ingestions {
            assert!(
                matches!(ingestion, Ingestion::Inserted(_)),
                "opération forme 3 non insérée : {ingestion:?}"
            );
            inserted += 1;
        }
    }
    assert_eq!(
        inserted,
        fixture.frames.len(),
        "nombre d'opérations forme 3 insérées"
    );
}

fn run_form3(runs: usize, measures: usize) {
    println!(
        "\nForme compressée 3 (nom court, state chaîné) sur store pré-rempli de {PREFILL_STORE_LEN} opérations ({runs} exécutions de {measures} mesures) :"
    );
    let mut base_runs = Vec::with_capacity(runs);
    let mut decode_runs = Vec::with_capacity(runs);
    let mut engine_multi_runs = Vec::with_capacity(runs);
    let mut engine_single_runs = Vec::with_capacity(runs);
    for run in 0..runs {
        let seed = FIRST_SEED.saturating_add(u8::try_from(run).expect("peu d'exécutions"));
        let multi = form3_fixture(
            PREFILL_STORE_LEN,
            measures,
            seed,
            PrefillLayout::MultiEntity,
        );
        check_inserted_form3(&multi);
        let base: Vec<Duration> = multi
            .units
            .iter()
            .map(|unit| timed(|| open_compressed(unit, &multi.resolver).is_ok()))
            .collect();
        let decode: Vec<Duration> = multi
            .frames
            .iter()
            .map(|frame| {
                timed(|| match decode_frame(frame) {
                    Ok(FrameBody::CompressedUnit(unit)) => {
                        open_compressed(&unit, &multi.resolver).is_ok()
                    }
                    _ => false,
                })
            })
            .collect();
        let mut engine_multi = new_prefilled_engine(&multi);
        let events_multi: Vec<Event> = multi
            .frames
            .iter()
            .map(|frame| Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: LINK,
                frame: frame.clone(),
                now: host(NOW),
            })
            .collect();
        let engine_multi_times: Vec<Duration> = events_multi
            .into_iter()
            .map(|event| timed(|| engine_multi.handle(event).ok()))
            .collect();
        base_runs.push(base);
        decode_runs.push(decode);
        engine_multi_runs.push(engine_multi_times);

        let single = form3_fixture(
            PREFILL_STORE_LEN,
            measures,
            seed,
            PrefillLayout::SingleEntity,
        );
        check_inserted_form3(&single);
        let mut engine_single = new_prefilled_engine(&single);
        let events_single: Vec<Event> = single
            .frames
            .iter()
            .map(|frame| Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: LINK,
                frame: frame.clone(),
                now: host(NOW),
            })
            .collect();
        let engine_single_times: Vec<Duration> = events_single
            .into_iter()
            .map(|event| timed(|| engine_single.handle(event).ok()))
            .collect();
        engine_single_runs.push(engine_single_times);
    }
    for (variant, runs) in [
        (Variant::Base, base_runs),
        (Variant::DecodeBase, decode_runs),
        (Variant::Engine, engine_multi_runs),
    ] {
        print(&Line {
            label: format!("state forme 3 N=1 {}", variant.label()),
            runs,
        });
    }
    print(&Line {
        label: "state forme 3 (1e) N=1 moteur".to_owned(),
        runs: engine_single_runs,
    });
}

fn main() {
    let runs = env_or("MX_RUNS", 5);
    let measures = env_or("MX_MEASURES", 1_000);
    let form3_measures = env_or("MX_FORM3_MEASURES", DEFAULT_FORM3_MEASURES);
    header(runs, measures);
    for kind in [Kind::Obs, Kind::State] {
        for form in [Form::Unit, Form::Batch, Form::Proof] {
            for n in SIZES {
                for variant in [Variant::Base, Variant::DecodeBase, Variant::Engine] {
                    print(&run(kind, form, n, variant, runs, measures));
                }
            }
        }
    }
    run_form3(runs, form3_measures);
    println!();
    for kind in [Kind::Obs, Kind::State] {
        for n in SIZES {
            components(kind, n, runs, measures);
        }
        cold_ingestion(kind, runs, measures);
    }
}
