//! Rattrapage après une coupure sur une entité `state` (#636) : temps entre la remise au moteur
//! des opérations de l'autre côté et la publication d'une alerte `Flash` placée derrière elles,
//! journal `redb`, et lectures de parents que la fusion demande pendant cette remise. La colonne
//! `insertion` est le temps des seules insertions des mêmes opérations dans un journal `redb`
//! identique, sans moteur.
//!
//! `cargo run --release --manifest-path tools/mesure-alloc/Cargo.toml --bin mesure_coupure`.
//! Sortie : une ligne par cas. Variables : `MX_DIR`, dossier des journaux (temporaire sinon) ;
//! `MX_LECTURES_SEULES`, qui ne compte que les lectures, sans moteur, journal ni temps.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::time::Instant;

use mx_core::{EntityName, Hlc, Millis, NodeId, OpId, Operation, Priority, UnixMillis, VerifiedOp};
use mx_crdt::{Causality, EntityState, Entry, Mutation};
use mx_crypto::{seal_verified, Ed25519Signer};
use mx_custody::StaticPolicy;
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineConfig, Event, HostTime, Ingestion, LinkId,
};
use mx_ports::{AllowAll, Frame, LocalWrite, Signer, Store};
use mx_registry::Registry;
use mx_store_redb::RedbStore;

const THEATRE: &str = "t1";
const ADMIN: [u8; 32] = [0xa1; 32];
const NODE: [u8; 32] = [1; 32];
const PEER: [u8; 32] = [2; 32];
/// Heure de départ, en millisecondes Unix.
const START: u64 = 0x019b_76da_a800;

#[derive(Clone, Copy)]
enum Flavor {
    Register,
    Set,
    Map,
}

impl Flavor {
    fn name(self) -> EntityName {
        let text = match self {
            Self::Register => "/t1/c42/state/track/7f3a",
            Self::Set => "/t1/c42/state/set-tags/7f3a",
            Self::Map => "/t1/c42/state/map-attrs/7f3a",
        };
        text.parse().expect("nom conforme")
    }

    fn label(self) -> &'static str {
        match self {
            Self::Register => "registre",
            Self::Set => "ensemble",
            Self::Map => "dictionnaire",
        }
    }

    fn payload(self, index: u64) -> Vec<u8> {
        let value = index.to_be_bytes().to_vec();
        match self {
            Self::Register => Mutation::Set(value),
            // Ajouts et retraits du même élément, pour que les deux traces restent tenues.
            Self::Set if index % 2 == 0 => Mutation::Add(b"x".to_vec()),
            Self::Set => Mutation::Remove(b"x".to_vec()),
            Self::Map => Mutation::Put {
                key: b"k".to_vec(),
                value,
            },
        }
        .encode()
        .expect("encodable")
    }
}

/// `common` opérations partagées, puis `mine` écritures du nœud mesuré et `theirs` du pair
/// pendant la coupure.
#[derive(Clone, Copy)]
struct Case {
    flavor: Flavor,
    common: u64,
    mine: u64,
    theirs: u64,
}

fn signed(seed: [u8; 32], op: Operation) -> (mx_core::Envelope, VerifiedOp) {
    seal_verified(op, &Ed25519Signer::from_seed(seed)).expect("signature")
}

fn chain_op(
    seed: [u8; 32],
    flavor: Flavor,
    index: u64,
    parents: Vec<OpId>,
) -> (mx_core::Envelope, VerifiedOp) {
    let op = Operation::new(
        flavor.name(),
        parents,
        Hlc::from_raw((START + index) << 16),
        Ed25519Signer::from_seed(seed).public_key(),
        Priority::Routine,
        flavor.payload(index),
    )
    .expect("opération");
    signed(seed, op)
}

fn registry() -> Registry {
    let mut registry =
        Registry::new(THEATRE, [Ed25519Signer::from_seed(ADMIN).public_key()]).expect("théâtre");
    for seed in [NODE, PEER] {
        let key = Ed25519Signer::from_seed(seed).public_key();
        let (entity, payload) = mx_registry::enrolment(THEATRE, &key).expect("enrôlement");
        let op = Operation::new(
            entity,
            Vec::new(),
            Hlc::from_raw(1_000),
            Ed25519Signer::from_seed(ADMIN).public_key(),
            Priority::Flash,
            payload,
        )
        .expect("opération");
        registry.admit(&signed(ADMIN, op).1).expect("enrôlement");
    }
    registry
}

fn host(ms: u64) -> HostTime {
    HostTime::new(UnixMillis(ms), Millis(ms))
}

/// Les `common` opérations partagées, puis les `theirs` du pair.
type Peer = (Vec<VerifiedOp>, Vec<(mx_core::Envelope, VerifiedOp)>);

fn peer_ops(case: Case) -> Peer {
    let mut parents = Vec::new();
    let mut shared = Vec::new();
    for index in 0..case.common {
        let (_, op) = chain_op(PEER, case.flavor, index, parents);
        parents = vec![op.id()];
        shared.push(op);
    }
    let mut theirs = Vec::new();
    for index in 0..case.theirs {
        let (envelope, op) = chain_op(PEER, case.flavor, case.common + index, parents);
        parents = vec![op.id()];
        theirs.push((envelope, op));
    }
    (shared, theirs)
}

/// Journal neuf qui détient `shared`.
fn journal_of(path: &Path, shared: &[VerifiedOp]) -> RedbStore {
    let _ = std::fs::remove_file(path);
    let node_key = Ed25519Signer::from_seed(NODE).public_key();
    let mut store = RedbStore::open(path, THEATRE, node_key).expect("journal");
    for op in shared {
        store.insert(op.clone()).expect("insertion");
    }
    store.commit().expect("validation");
    store
}

/// Millisecondes des seules insertions des opérations mesurées, sans moteur.
fn inserted_alone(case: Case, path: &Path, (shared, theirs): &Peer) -> f64 {
    let mut store = journal_of(path, shared);
    let mut theirs = theirs.iter().map(|(_, op)| op.clone());
    if case.mine == 0 {
        store
            .insert(theirs.next().expect("une opération"))
            .expect("insertion");
        store.commit().expect("validation");
    }
    let measured: Vec<VerifiedOp> = theirs.collect();
    let started = Instant::now();
    for op in measured {
        store.insert(op).expect("insertion");
        store.commit().expect("validation");
    }
    let millis = started.elapsed().as_secs_f64() * 1_000.0;
    drop(store);
    let _ = std::fs::remove_file(path);
    millis
}

/// Millisecondes entre la remise de la première opération mesurée et l'alerte publiée.
fn timed(case: Case, path: &Path, (shared, theirs): &Peer) -> f64 {
    let store = journal_of(path, shared);

    // Toute la remise tombe au même instant : sans cela, les trames attendraient un jeton de
    // vérification et non la fusion.
    let mut config = EngineConfig::default();
    config.admission.verif_budget = None;
    let mut engine = Engine::with_access(
        store,
        Ed25519Signer::from_seed(NODE),
        registry(),
        config,
        StaticPolicy::unsecured(),
        AllowAll,
    );
    let now = START + case.common + case.theirs + 1;
    for index in 0..case.mine {
        engine
            .handle(Event::LocalWrite {
                write: LocalWrite {
                    entity: case.flavor.name(),
                    priority: Priority::Routine,
                    payload: case.flavor.payload(index),
                },
                now: host(now + index),
            })
            .expect("écriture");
        engine.commit().expect("validation");
    }

    let budget = EngineConfig::default().frame_budget.0;
    let mut frames: Vec<Frame> = theirs
        .iter()
        .map(|(envelope, _)| encode_envelope_frame(envelope, budget).expect("trame"))
        .collect();
    let alert_name: EntityName = "/t1/c42/obs/alerte/1".parse().expect("nom");
    let alert = Operation::new(
        alert_name.clone(),
        Vec::new(),
        Hlc::from_raw(now << 16),
        Ed25519Signer::from_seed(PEER).public_key(),
        Priority::Flash,
        b"alerte".to_vec(),
    )
    .expect("alerte");
    let (alert, verified_alert) = signed(PEER, alert);
    frames.push(encode_envelope_frame(&alert, budget).expect("trame"));
    let sent: Vec<OpId> = theirs
        .iter()
        .map(|(_, op)| op.id())
        .chain([verified_alert.id()])
        .collect();

    // Une trame refusée ou différée ne serait pas fusionnée : le temps ne mesurerait rien.
    let mut deliver = |(id, frame): (OpId, Frame)| {
        let output = engine
            .handle(Event::FrameReceived {
                from: LinkId(1),
                peer: NodeId(Ed25519Signer::from_seed(PEER).public_key().0),
                frame,
                now: host(now + case.mine),
            })
            .expect("réception");
        engine.commit().expect("validation");
        assert!(
            matches!(output.ingestions.as_slice(), [Ingestion::Inserted(held)] if *held == id),
            "opération non insérée : {:?}",
            output.ingestions
        );
        output
    };
    let mut frames = sent.into_iter().zip(frames);
    // Sans écriture locale, la première réception charge l'état : hors du temps mesuré.
    if case.mine == 0 {
        deliver(frames.next().expect("une opération"));
    }
    let started = Instant::now();
    let mut published = false;
    for frame in frames {
        let output = deliver(frame);
        published |= output
            .actions
            .iter()
            .any(|action| matches!(action, Action::Publish(update) if update.entity == alert_name));
    }
    let millis = started.elapsed().as_secs_f64() * 1_000.0;
    assert!(published, "l'alerte doit être publiée");
    drop(engine);
    let _ = std::fs::remove_file(path);
    millis
}

/// Journal en mémoire qui compte les lectures de parents.
#[derive(Default)]
struct Journal {
    parents: BTreeMap<OpId, Vec<OpId>>,
    calls: Cell<usize>,
}

impl Causality for Journal {
    type Error = Infallible;

    fn parents(&self, id: &OpId) -> Result<Option<Vec<OpId>>, Infallible> {
        self.calls.set(self.calls.get() + 1);
        Ok(self.parents.get(id).cloned())
    }
}

/// Lectures demandées par la fusion seule pour intégrer les opérations du pair.
fn reads(case: Case, shared: &[VerifiedOp], theirs: &[(mx_core::Envelope, VerifiedOp)]) -> usize {
    let mut mine = Vec::new();
    let mut tip: Vec<OpId> = shared.last().map(VerifiedOp::id).into_iter().collect();
    for index in 0..case.mine {
        let (_, op) = chain_op(NODE, case.flavor, index, tip);
        tip = vec![op.id()];
        mine.push(op);
    }
    let mut journal = Journal::default();
    let mut state = EntityState::new(&case.flavor.name()).expect("classe");
    let received = theirs.iter().map(|(_, op)| op);
    let measured_from = shared.len() + mine.len() + usize::from(case.mine == 0);
    let mut start = 0;
    for (at, op) in shared.iter().chain(&mine).chain(received).enumerate() {
        if at == measured_from {
            start = journal.calls.get();
        }
        journal.parents.insert(op.id(), op.op().parents().to_vec());
        state.apply(&Entry::of(op), &journal).expect("fusion");
    }
    journal.calls.get() - start
}

fn main() {
    let dir = std::env::var_os("MX_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let case = |flavor, common, mine, theirs| Case {
        flavor,
        common,
        mine,
        theirs,
    };
    let cases = [
        case(Flavor::Register, 1_000, 60, 60),
        case(Flavor::Register, 10_000, 60, 60),
        case(Flavor::Register, 10_000, 1_000, 1_000),
        case(Flavor::Set, 10_000, 60, 60),
        case(Flavor::Map, 10_000, 60, 60),
        // Un seul côté écrit ; la première opération, hors mesure, charge l'état.
        case(Flavor::Register, 10_000, 0, 2_001),
        case(Flavor::Set, 10_000, 0, 2_001),
        case(Flavor::Map, 10_000, 0, 2_001),
    ];
    let reads_only = std::env::var_os("MX_LECTURES_SEULES").is_some();
    println!("registre N m_nœud m_pair lectures millisecondes insertion");
    for case in cases {
        let ops = peer_ops(case);
        let path = dir.join("mesure_coupure.redb");
        let (millis, inserted) = if reads_only {
            ("-".to_owned(), "-".to_owned())
        } else {
            (
                format!("{:.2}", timed(case, &path, &ops)),
                format!("{:.2}", inserted_alone(case, &path, &ops)),
            )
        };
        println!(
            "{} {} {} {} {} {millis} {inserted}",
            case.flavor.label(),
            case.common,
            case.mine,
            case.theirs,
            reads(case, &ops.0, &ops.1),
        );
    }
}
