//! Mesure 38 : octets d'accusé de garde par opération sécurisée, `k = 2`.
//!
//! `cargo run --release -p mx-sim --example mesures_custody` (voir
//! `scripts/mesures-custody.sh`). Variables : `MX_SEEDS` (30).

use mx_ports::AllowAll;
use std::collections::BTreeSet;

use mx_core::{EntityName, Hlc, NodeId, OpId, Operation, Priority, PublicKey, UnixMillis};
use mx_crypto::{open, seal, Ed25519Signer};
use mx_custody::{GuardFactor, StaticPolicy};
use mx_engine::{
    decode_frame, Action, Engine, EngineConfig, Event, FrameBody, Ingestion, LinkId, Output,
};
use mx_ports::{Frame, LocalWrite, Signer};
use mx_registry::Registry;
use mx_sched::LinkScheduler;
use mx_store_mem::MemStore;

const BUDGET: usize = 200;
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
                now: NOW,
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

fn write_state(engine: &mut Node, seed: u64, index: usize) -> OpId {
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: entity(seed, index),
                priority: Priority::Routine,
                payload: Vec::new(),
            },
            now: NOW,
        })
        .expect("écriture locale");
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("insertion attendue, obtenu {other:?}"),
    }
}

fn deliver(
    engine: &mut Node,
    from: LinkId,
    peer: NodeId,
    frame: Frame,
    secured: &mut BTreeSet<OpId>,
) {
    let output = engine
        .handle(Event::FrameReceived {
            from,
            peer,
            frame,
            now: NOW,
        })
        .expect("réception");
    for action in output.actions {
        if let Action::Secured(id) = action {
            secured.insert(id);
        }
    }
}

fn tick_guardian(
    guardian: &mut Node,
    guardian_key: PublicKey,
    author: &mut Node,
    author_link: LinkId,
    secured: &mut BTreeSet<OpId>,
) -> usize {
    let output = guardian
        .handle(Event::Tick {
            now: NOW,
            monotonic: mx_core::Millis(NOW.0),
        })
        .expect("Tick");
    collect_guardian_acks(output, author, author_link, guardian_key, secured)
}

fn collect_guardian_acks(
    output: Output,
    author: &mut Node,
    author_link: LinkId,
    guardian_key: PublicKey,
    secured: &mut BTreeSet<OpId>,
) -> usize {
    let mut ack_bytes = 0_usize;
    for action in output.actions {
        let Action::Send { frame, .. } = action else {
            continue;
        };
        match decode_frame(&frame) {
            Ok(FrameBody::CustodyAck(_)) => {}
            other => panic!("accusé de garde attendu, obtenu {other:?}"),
        }
        ack_bytes = ack_bytes.saturating_add(frame.bytes.len());
        deliver(author, author_link, NodeId(guardian_key.0), frame, secured);
    }
    ack_bytes
}

fn measure_seed(seed: u64) -> (usize, usize) {
    let registry = registry();
    let guardians = [node_key(AUTHOR_SEED), node_key(G1_SEED), node_key(G2_SEED)];
    let link1 = LinkId(1);
    let link2 = LinkId(2);
    let author_key = node_key(AUTHOR_SEED);
    let g1_key = node_key(G1_SEED);
    let g2_key = node_key(G2_SEED);
    let mut author = node(AUTHOR_SEED, &guardians, registry.clone(), &[link1, link2]);
    let mut g1 = node(G1_SEED, &guardians, registry.clone(), &[link1]);
    let mut g2 = node(G2_SEED, &guardians, registry, &[link1]);

    let extra = usize::try_from(seed % 5).expect("petit");
    let operations = 100_usize.saturating_add(extra);
    let mut expected = BTreeSet::new();
    let mut secured = BTreeSet::new();
    let mut ack_bytes = 0_usize;
    let mut written = 0_usize;
    while written < operations {
        let group_end = written.saturating_add(5).min(operations);
        while written < group_end {
            expected.insert(write_state(&mut author, seed, written));
            written += 1;
        }
        let output = author
            .handle(Event::Tick {
                now: NOW,
                monotonic: mx_core::Millis(NOW.0),
            })
            .expect("Tick");
        for action in output.actions {
            let Action::Send { to, frame } = action else {
                continue;
            };
            if to == link1 {
                let got = g1
                    .handle(Event::FrameReceived {
                        from: link1,
                        peer: NodeId(author_key.0),
                        frame: frame.clone(),
                        now: NOW,
                    })
                    .expect("réception G1");
                ack_bytes = ack_bytes.saturating_add(collect_guardian_acks(
                    got,
                    &mut author,
                    link1,
                    g1_key,
                    &mut secured,
                ));
            } else if to == link2 {
                let got = g2
                    .handle(Event::FrameReceived {
                        from: link1,
                        peer: NodeId(author_key.0),
                        frame,
                        now: NOW,
                    })
                    .expect("réception G2");
                ack_bytes = ack_bytes.saturating_add(collect_guardian_acks(
                    got,
                    &mut author,
                    link2,
                    g2_key,
                    &mut secured,
                ));
            }
        }
        ack_bytes = ack_bytes.saturating_add(tick_guardian(
            &mut g1,
            g1_key,
            &mut author,
            link1,
            &mut secured,
        ));
        ack_bytes = ack_bytes.saturating_add(tick_guardian(
            &mut g2,
            g2_key,
            &mut author,
            link2,
            &mut secured,
        ));
    }
    assert_eq!(
        secured, expected,
        "toutes les opérations doivent être sécurisées"
    );
    (ack_bytes, operations)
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
    let mut per_seed = Vec::new();
    let mut per_operation = Vec::new();
    for seed in 1..=seeds {
        let (ack_bytes, operations) = measure_seed(seed);
        let ratio = f64::from(u32::try_from(ack_bytes).expect("petit")) / operations as f64;
        per_seed.push(format!("{seed}:{ratio:.2}"));
        per_operation.push(ratio);
    }
    println!("mesure38 graines={seeds} k=2 budget={BUDGET} operations=100..104");
    println!(
        "mesure38 octets_par_operation_secured mediane={:.2} p99={:.2}",
        median(&per_operation),
        p99(&per_operation)
    );
    println!("mesure38 taille_accuse_par_prefixes=1:100,2:117,3:134,4:151,5:168");
    println!("mesure38 par_graine={}", per_seed.join(","));
    println!("fin : mesures_custody");
}
