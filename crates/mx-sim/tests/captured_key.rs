mod common;

use std::collections::BTreeSet;

use common::each_seed;
use mx_core::{EntityName, EquivocationProof, Hlc, Millis, OpId, Operation, Priority, PublicKey};
use mx_crypto::{seal, verify_equivocation, Ed25519Signer};
use mx_engine::{encode_envelope_frame, EngineConfig, Ingestion, LinkId, Refusal};
use mx_ports::{Frame, LocalWrite, Signer, Store};
use mx_sim::scenario::Scenario;
use mx_sim::{Simulation, TraceEntry, START};
use mx_transport_sim::{LinkParams, Permille};

const S3: &str = include_str!("../scenarios/S3-compromission-revocation.toml");
const ENTITY: &str = "/t1/c42/state/track/7f3a";
const SEEDS: u64 = 10;
const CAPTURED_SEED: [u8; 32] = [0x42; 32];
const ADMINISTRATOR: usize = 0;
const WITNESS: usize = 1;
const HONEST: usize = 2;

fn link() -> LinkParams {
    LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(0).expect("au plus 1000"),
    }
}

fn set(value: u8) -> Vec<u8> {
    mx_crdt::Mutation::Set(vec![value])
        .encode()
        .expect("encodable")
}

fn root_frame(author: &Ed25519Signer, offset: u64, payload: u8) -> Frame {
    let op = Operation::new(
        ENTITY.parse().expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw((START.0 << 16) + offset),
        author.public_key(),
        Priority::Routine,
        set(payload),
    )
    .expect("state sans parent");
    encode_envelope_frame(&seal(&op, author).expect("auteur du signataire"), 200).expect("tient")
}

fn state(payload: u8) -> LocalWrite {
    LocalWrite {
        entity: ENTITY.parse().expect("nom conforme"),
        priority: Priority::Routine,
        payload: set(payload),
    }
}

fn equivocations(sim: &Simulation, node: usize, author: &PublicKey) -> u64 {
    sim.engine(node).expect("nœud").equivocations(author)
}

fn captured_heads(sim: &Simulation, node: usize, author: &PublicKey) -> usize {
    let entity: EntityName = ENTITY.parse().expect("nom conforme");
    let engine = sim.engine(node).expect("nœud");
    engine
        .store()
        .heads(&entity)
        .expect("têtes")
        .into_iter()
        .filter(|id| {
            engine
                .store()
                .get(id)
                .expect("lecture")
                .is_some_and(|held| held.op().author() == *author)
        })
        .count()
}

fn equivocation_proofs(sim: &Simulation, node: usize) -> Vec<&EquivocationProof> {
    sim.trace()
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Equivocation {
                node: at, proof, ..
            } if *at == node => Some(proof),
            _ => None,
        })
        .collect()
}

#[test]
fn a_captured_key_forking_an_entity_raises_only_its_own_counter_on_10_seeds() {
    for seed in 1..=SEEDS {
        let mut sim = Simulation::with_administrator(seed, 3, ADMINISTRATOR).expect("simulation");
        sim.connect(ADMINISTRATOR, WITNESS, link()).expect("lien");
        sim.connect(ADMINISTRATOR, HONEST, link()).expect("lien");
        sim.connect(WITNESS, HONEST, link()).expect("lien");
        let captured = Ed25519Signer::from_seed(CAPTURED_SEED);
        sim.enrol(ADMINISTRATOR, &captured.public_key())
            .expect("enrôlement");
        sim.run_until_idle().expect("exécution");

        sim.write(WITNESS, state(1)).expect("écriture");
        sim.write(HONEST, state(2)).expect("écriture");
        sim.inject(
            WITNESS,
            LinkId(0),
            mx_core::NodeId([0; 32]),
            root_frame(&captured, 1, 3),
        )
        .expect("injection");
        sim.inject(
            WITNESS,
            LinkId(0),
            mx_core::NodeId([0; 32]),
            root_frame(&captured, 2, 4),
        )
        .expect("injection");
        sim.run_until_idle().expect("exécution");

        assert_eq!(
            equivocations(&sim, WITNESS, &captured.public_key()),
            1,
            "graine {seed}"
        );
        for node in [ADMINISTRATOR, WITNESS, HONEST] {
            let key = sim.key(node).expect("clé du nœud");
            assert_eq!(
                equivocations(&sim, WITNESS, &key),
                0,
                "graine {seed}, nœud {node}"
            );
        }
    }
}

#[test]
fn a_branch_bomb_from_a_captured_key_is_capped_by_the_ceiling_with_a_verifiable_proof() {
    const BRANCHES: u64 = 50;
    let config = EngineConfig::class_0();
    let ceiling = config.max_heads_per_author.get();
    assert_eq!(ceiling, 8);
    let expected_refused =
        usize::try_from(BRANCHES.saturating_sub(u64::try_from(ceiling).expect("petit")))
            .expect("petit");
    for seed in 1..=SEEDS {
        let mut sim = Simulation::with_administrator_and_config(seed, 3, ADMINISTRATOR, config)
            .expect("simulation");
        sim.connect(ADMINISTRATOR, WITNESS, link()).expect("lien");
        sim.connect(ADMINISTRATOR, HONEST, link()).expect("lien");
        sim.connect(WITNESS, HONEST, link()).expect("lien");
        let captured = Ed25519Signer::from_seed(CAPTURED_SEED);
        sim.enrol(ADMINISTRATOR, &captured.public_key())
            .expect("enrôlement");
        sim.run_until_idle().expect("exécution");

        for offset in 1..=BRANCHES {
            let payload = u8::try_from(offset).expect("au plus 50");
            sim.inject(
                WITNESS,
                LinkId(0),
                mx_core::NodeId([0; 32]),
                root_frame(&captured, offset, payload),
            )
            .expect("injection");
            sim.run_until_idle().expect("exécution");
        }

        let captured_key = captured.public_key();
        assert_eq!(
            captured_heads(&sim, WITNESS, &captured_key),
            ceiling,
            "graine {seed}"
        );
        let refused = sim
            .trace()
            .iter()
            .filter(|entry| {
                matches!(
                    entry,
                    TraceEntry::Ingested {
                        node,
                        ingestion: Ingestion::Refused(Refusal::TooManyHeads { .. }),
                        ..
                    } if *node == WITNESS
                )
            })
            .count();
        assert_eq!(refused, expected_refused, "graine {seed}");
        let proofs = equivocation_proofs(&sim, WITNESS);
        assert_eq!(proofs.len(), 1, "graine {seed}");
        for proof in &proofs {
            assert_eq!(verify_equivocation(proof), Ok(()), "graine {seed}");
        }
        assert_eq!(
            equivocations(&sim, WITNESS, &captured_key),
            1,
            "graine {seed}"
        );
    }
}

/// Indices de S3 : quatre nœuds honnêtes, dont `a` qui écrit, et `c` dont la clé est capturée.
const HONEST_NODES: [usize; 4] = [0, 1, 2, 3];
const A: usize = 2;
const PILE_END_MS: u64 = 4_200_000;
const LAST_20_MIN_MS: u64 = 1_200_000;

/// S3 jusqu'à ses liens : `b` est coupé pendant que `c` empile `pile` écritures d'après l'horizon
/// sur une valeur de `a`, que `a` écrit par-dessus avant la révocation puis après elle.
fn pile_scenario(pile: u64) -> Scenario {
    let head = S3.split("[[events]]").next().expect("en-tête");
    let mut text = head.replace("duration_ms = 1_800_000", "duration_ms = 4_200_000");
    let write = |at: u64, node: &str, len: u64, count: u64, every: u64| {
        format!(
            "[[events]]\nkind = \"write\"\nat_ms = {at}\nnode = \"{node}\"\n\
             entity = \"{ENTITY}\"\npriority = \"routine\"\npayload_o = {len}\n\
             count = {count}\nevery_ms = {every}\n"
        )
    };
    text.push_str(&write(30_000, "a", 16, 1, 1));
    text.push_str("[[events]]\nkind = \"cut\"\nat_ms = 40_000\nlink = \"b-relais\"\n");
    if pile > 0 {
        text.push_str(&write(80_000, "c", 20, pile, 5_000));
    }
    text.push_str(&write(600_000, "a", 14, 3, 10_000));
    text.push_str(
        "[[events]]\nkind = \"revoke\"\nat_ms = 700_000\nnode = \"admin\"\ntarget = \"c\"\n\
         horizon_ms = 60_000\n[[events]]\nkind = \"restore\"\nat_ms = 800_000\n\
         link = \"b-relais\"\n",
    );
    text.push_str(&write(900_000, "a", 18, 5, 30_000));
    Scenario::parse(&text).expect("lu")
}

fn bytes_of_the_last_20_minutes(sim: &Simulation) -> usize {
    let from = START.0 + PILE_END_MS - LAST_20_MIN_MS;
    sim.trace()
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Sent { at, len, .. }
            | TraceEntry::Lost { at, len, .. }
            | TraceEntry::Dropped { at, len, .. }
                if at.0 >= from =>
            {
                Some(*len)
            }
            _ => None,
        })
        .sum()
}

/// Les trois écritures de `a` posées sur la pile, de contenus de 14 o, au journal de `node`.
fn written_on_the_pile(sim: &Simulation, node: usize) -> BTreeSet<OpId> {
    let store = sim.engine(node).expect("nœud").store();
    let author = sim.key(A).expect("a");
    store
        .sync_keys(None, usize::MAX)
        .expect("journal")
        .into_iter()
        .filter(|key| {
            store.get(&key.id).expect("lecture").is_some_and(|held| {
                let written = key.hlc.to_raw() >> 16;
                held.op().author() == author
                    && (START.0 + 600_000..START.0 + 700_000).contains(&written)
            })
        })
        .map(|key| key.id)
        .collect()
}

/// Sur une seule entité. Le nœud coupé ne reçoit jamais les écritures bloquées : les journaux
/// restent différents, ce que le trafic ne doit pas payer de plus d'un quart.
fn a_pile_is_reported_and_costs_no_lasting_traffic(pile: u64) {
    let (with_pile, control) = (pile_scenario(pile), pile_scenario(0));
    each_seed(&[1, 2, 3], |seed| {
        let run = with_pile.run(seed).expect("exécution");
        let sim = &run.simulation;
        let mut holders = 0;
        for node in HONEST_NODES {
            let held = written_on_the_pile(sim, node);
            let reported: BTreeSet<OpId> = sim
                .trace()
                .iter()
                .filter_map(|entry| match entry {
                    TraceEntry::WriteBlocked { node: at, op, .. } if *at == node => Some(*op),
                    _ => None,
                })
                .collect();
            assert_eq!(reported, held, "graine {seed}, nœud {node}");
            holders += usize::from(held.len() == 3);
            assert_eq!(
                sim.published_state(node, &ENTITY.parse().expect("nom conforme")),
                Some(&[4; 18][..]),
                "graine {seed}, nœud {node}"
            );
        }
        assert_eq!(holders, 3, "graine {seed} : tous sauf le nœud coupé");
        let calm = control.run(seed).expect("exécution");
        let (with, without) = (
            bytes_of_the_last_20_minutes(sim),
            bytes_of_the_last_20_minutes(&calm.simulation),
        );
        assert!(
            with <= without * 5 / 4,
            "graine {seed} : {with} o contre {without} o"
        );
    });
}

#[test]
fn a_captured_key_pile_of_twenty_is_reported_and_costs_no_lasting_traffic() {
    a_pile_is_reported_and_costs_no_lasting_traffic(20);
}

#[test]
fn a_captured_key_pile_of_sixty_is_reported_and_costs_no_lasting_traffic() {
    a_pile_is_reported_and_costs_no_lasting_traffic(60);
}
