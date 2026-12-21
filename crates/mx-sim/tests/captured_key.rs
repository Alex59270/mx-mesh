use mx_core::{EntityName, EquivocationProof, Hlc, Millis, Operation, Priority, PublicKey};
use mx_crypto::{seal, verify_equivocation, Ed25519Signer};
use mx_engine::{encode_envelope_frame, EngineConfig, Ingestion, LinkId, Refusal};
use mx_ports::{Frame, LocalWrite, Signer, Store};
use mx_sim::{Simulation, TraceEntry, START};
use mx_transport_sim::{LinkParams, Permille};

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
