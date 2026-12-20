use mx_core::{Hlc, Millis, Operation, Priority, PublicKey};
use mx_crypto::{seal, Ed25519Signer};
use mx_engine::{encode_envelope_frame, LinkId};
use mx_ports::{Frame, LocalWrite, Signer};
use mx_sim::{Simulation, START};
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
