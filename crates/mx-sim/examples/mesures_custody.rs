//! Mesure 38 : octets d'accusé de garde par opération sécurisée, `k = 2`. L'horloge avance de
//! `STEP` à chaque tour, les trames sont remises sans délai ni perte (simulé). Deux charges :
//! `groupes` écrit 5 opérations par tour, `rafale` les écrit toutes au premier.
//!
//! `cargo run --release -p mx-sim --example mesures_custody` (voir
//! `scripts/mesures-custody.sh`). Variables : `MX_SEEDS` (30).

use mx_ports::AllowAll;
use std::collections::{BTreeSet, VecDeque};

use mx_core::{EntityName, Hlc, NodeId, OpId, Operation, Priority, PublicKey, UnixMillis};
use mx_crypto::{open, seal, Ed25519Signer};
use mx_custody::{GuardFactor, StaticPolicy};
use mx_engine::{
    decode_frame, Action, Engine, EngineConfig, Event, FrameBody, HostTime, Ingestion, LinkId,
    ReleasedBytes,
};
use mx_ports::{Frame, LocalWrite, Signer};
use mx_registry::Registry;
use mx_sched::LinkScheduler;
use mx_store_mem::MemStore;

fn host(now: UnixMillis) -> HostTime {
    HostTime::new(now, mx_core::Millis(now.0))
}

const BUDGET: usize = 200;
/// Avance de l'horloge entre deux tours, en millisecondes.
const STEP: u64 = 100;
/// Tours au plus avant d'abandonner : 10 minutes simulées.
const MAX_ROUNDS: u64 = 6_000;
const BASE_HLC: u64 = 0x019b_76da_a800_0000;
const NOW: UnixMillis = UnixMillis(BASE_HLC >> 16);
const THEATRE: &str = "t1";
const ADMIN_SEED: [u8; 32] = [0xa1; 32];
const AUTHOR_SEED: [u8; 32] = [0x09; 32];
const G1_SEED: [u8; 32] = [0x11; 32];
const G2_SEED: [u8; 32] = [0x12; 32];

type Node = Engine<MemStore, Ed25519Signer, AllowAll, LinkScheduler, StaticPolicy>;

fn node_signer(seed: [u8; 32]) -> Ed25519Signer {
    Ed25519Signer::from_seed(seed)
}

fn node_key(seed: [u8; 32]) -> PublicKey {
    node_signer(seed).public_key()
}

fn registry() -> Registry {
    let admin = node_signer(ADMIN_SEED);
    let mut registry = Registry::new(THEATRE, [admin.public_key()]).expect("théâtre valide");
    for seed in [AUTHOR_SEED, G1_SEED, G2_SEED] {
        let target = node_key(seed);
        let (name, payload) = mx_registry::enrolment(THEATRE, &target).expect("enrôlement");
        let op = Operation::new(
            name,
            Vec::new(),
            Hlc::from_raw(1_000),
            admin.public_key(),
            Priority::Flash,
            payload,
        )
        .expect("opération de registre");
        let verified = open(seal(&op, &admin).expect("scellée")).expect("ouverte");
        registry.admit(&verified).expect("enrôlement admis");
    }
    registry
}

fn node(seed: [u8; 32], guardians: &[PublicKey], registry: Registry, links: &[LinkId]) -> Node {
    let policy = StaticPolicy::with_factor(
        node_key(seed),
        guardians.iter().copied(),
        GuardFactor::new(2),
    )
    .expect("politique de garde valide");
    let mut engine = Engine::with_access(
        MemStore::new(),
        node_signer(seed),
        registry,
        EngineConfig::default(),
        policy,
        AllowAll,
    );
    for link in links {
        engine
            .handle(Event::LinkUp {
                link: *link,
                now: host(NOW),
            })
            .expect("LinkUp");
    }
    engine
}

fn entity(seed: u64, index: usize) -> EntityName {
    format!("/t1/c42/state/track/s{seed:02}o{index:04}")
        .parse()
        .expect("nom conforme")
}

/// Les trois moteurs : l'auteur (indice 0) est relié au gardien `i` par son lien `LinkId(i)`,
/// chaque gardien à l'auteur par `LinkId(1)`.
struct Network {
    nodes: [Node; 3],
    keys: [PublicKey; 3],
    /// Trames en transit : émetteur, lien d'émission, trame.
    wire: VecDeque<(usize, LinkId, Frame)>,
    now: UnixMillis,
    secured: BTreeSet<OpId>,
    ack_bytes: usize,
}

impl Network {
    fn apply(&mut self, node: usize, event: Event) -> Vec<Ingestion> {
        let output = self.nodes[node].handle(event).expect("événement");
        for action in output.actions {
            match action {
                Action::Send { to, frame } => self.wire.push_back((node, to, frame)),
                Action::Secured(id) if node == 0 => {
                    self.secured.insert(id);
                }
                _ => {}
            }
        }
        output.ingestions
    }

    fn deliver_all(&mut self) {
        while let Some((from, link, frame)) = self.wire.pop_front() {
            let (to, to_link) = if from == 0 {
                let guardian = usize::try_from(link.0).expect("petit");
                (guardian, LinkId(1))
            } else {
                (0, LinkId(u32::try_from(from).expect("petit")))
            };
            let bytes = frame.bytes.len();
            if from != 0 {
                match decode_frame(&frame).expect("trame valide") {
                    FrameBody::CustodyAck(_) => {
                        self.ack_bytes = self.ack_bytes.saturating_add(bytes);
                    }
                    // Un accusé rangé dans une composite ne serait pas compté.
                    FrameBody::Composite(items) => assert!(
                        !items
                            .iter()
                            .any(|item| matches!(item, FrameBody::CustodyAck(_))),
                        "accusé dans une trame composite"
                    ),
                    _ => {}
                }
            }
            let now = host(self.now);
            self.apply(
                to,
                Event::FrameReceived {
                    from: to_link,
                    peer: NodeId(self.keys[from].0),
                    frame,
                    now,
                },
            );
            self.apply(
                from,
                Event::LinkReady {
                    link,
                    bytes: ReleasedBytes(bytes),
                    now,
                },
            );
        }
    }

    fn write_state(&mut self, seed: u64, index: usize) -> OpId {
        let now = host(self.now);
        let ingestions = self.apply(
            0,
            Event::LocalWrite {
                write: LocalWrite {
                    entity: entity(seed, index),
                    priority: Priority::Routine,
                    payload: Vec::new(),
                },
                now,
            },
        );
        match ingestions.as_slice() {
            [Ingestion::Inserted(id)] => *id,
            other => panic!("insertion attendue, obtenu {other:?}"),
        }
    }
}

struct Measure {
    ack_bytes: usize,
    operations: usize,
    /// Temps simulé jusqu'à la sécurisation de la dernière opération.
    elapsed_ms: u64,
}

fn measure_seed(seed: u64, group: Option<usize>) -> Measure {
    let registry = registry();
    let guardians = [node_key(AUTHOR_SEED), node_key(G1_SEED), node_key(G2_SEED)];
    let link1 = LinkId(1);
    let link2 = LinkId(2);
    let mut network = Network {
        nodes: [
            node(AUTHOR_SEED, &guardians, registry.clone(), &[link1, link2]),
            node(G1_SEED, &guardians, registry.clone(), &[link1]),
            node(G2_SEED, &guardians, registry, &[link1]),
        ],
        keys: guardians,
        wire: VecDeque::new(),
        now: NOW,
        secured: BTreeSet::new(),
        ack_bytes: 0,
    };

    let extra = usize::try_from(seed % 5).expect("petit");
    let operations = 100_usize.saturating_add(extra);
    let group = group.unwrap_or(operations);
    let mut expected = BTreeSet::new();
    let mut written = 0_usize;
    for _ in 0..MAX_ROUNDS {
        let group_end = written.saturating_add(group).min(operations);
        while written < group_end {
            expected.insert(network.write_state(seed, written));
            written += 1;
        }
        for index in 0..3 {
            let now = host(network.now);
            network.apply(index, Event::Tick { now });
        }
        network.deliver_all();
        if written == operations && network.secured == expected {
            return Measure {
                ack_bytes: network.ack_bytes,
                operations,
                elapsed_ms: network.now.0 - NOW.0,
            };
        }
        network.now = UnixMillis(network.now.0 + STEP);
    }
    panic!(
        "{} opérations sécurisées sur {operations} après {MAX_ROUNDS} tours",
        network.secured.len()
    );
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let len = sorted.len();
    if len % 2 == 1 {
        sorted[len / 2]
    } else {
        (sorted[len / 2 - 1] + sorted[len / 2]) / 2.0
    }
}

fn p99(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = (sorted.len() * 99).div_ceil(100);
    sorted[rank.saturating_sub(1)]
}

fn main() {
    let seeds: u64 = std::env::var("MX_SEEDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(30);
    println!("mesure38 graines={seeds} k=2 budget={BUDGET} operations=100..104");
    for (load, group) in [("groupes", Some(5)), ("rafale", None)] {
        let mut per_seed = Vec::new();
        let mut per_operation = Vec::new();
        let mut elapsed = Vec::new();
        for seed in 1..=seeds {
            let measure = measure_seed(seed, group);
            let ratio = f64::from(u32::try_from(measure.ack_bytes).expect("petit"))
                / measure.operations as f64;
            per_seed.push(format!("{seed}:{ratio:.2}"));
            per_operation.push(ratio);
            elapsed.push(f64::from(u32::try_from(measure.elapsed_ms).expect("petit")));
        }
        println!(
            "mesure38 charge={load} octets_par_operation_secured mediane={:.2} p99={:.2} tout_securise_ms mediane={:.0} p99={:.0}",
            median(&per_operation),
            p99(&per_operation),
            median(&elapsed),
            p99(&elapsed)
        );
        println!("mesure38 charge={load} par_graine={}", per_seed.join(","));
    }
    println!("mesure38 taille_accuse_par_prefixes=1:100,2:117,3:134,4:151,5:168");
    println!("fin : mesures_custody");
}
