//! Une écriture bloquée vue depuis la simulation : la trace, et la valeur suivante.

use mx_core::{EntityName, Hlc, Millis, NodeId, OpId, Operation, Priority, PublicKey};
use mx_crypto::{seal, Ed25519Signer};
use mx_engine::{encode_envelope_frame, LinkId};
use mx_ports::{LocalWrite, Signer, Store};
use mx_sim::{Simulation, TraceEntry};
use mx_transport_sim::{LinkParams, Permille};

const ENTITY: &str = "/t1/c42/state/track/7f3a";
const REVOKED_SEED: [u8; 32] = [0x42; 32];
const ADMINISTRATOR: usize = 0;
const WRITER: usize = 1;
const READER: usize = 2;

fn entity() -> EntityName {
    ENTITY.parse().expect("nom conforme")
}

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

fn state(payload: u8) -> LocalWrite {
    LocalWrite {
        entity: entity(),
        priority: Priority::Routine,
        payload: set(payload),
    }
}

fn head(sim: &Simulation, node: usize) -> OpId {
    let engine = sim.engine(node).expect("nœud");
    let heads = engine.store().heads(&entity()).expect("têtes");
    match heads.as_slice() {
        [head] => *head,
        other => panic!("une tête attendue, obtenu {other:?}"),
    }
}

/// Fait recevoir à l'auteur honnête `len` écritures de `author`, empilées sur sa tête, et rend
/// l'horizon sous lequel cette tête reste et aucune d'elles.
fn pile(sim: &mut Simulation, author: &Ed25519Signer, len: u64) -> Hlc {
    let mut parent = head(sim, WRITER);
    let engine = sim.engine(WRITER).expect("nœud");
    let held = engine.store().get(&parent).expect("lecture");
    let horizon = held.expect("tête au journal").op().hlc();
    let peer = NodeId(sim.key(ADMINISTRATOR).expect("clé").0);
    for rank in 1..=len {
        let op = Operation::new(
            entity(),
            vec![parent],
            Hlc::from_raw(horizon.to_raw() + rank),
            author.public_key(),
            Priority::Routine,
            set(3),
        )
        .expect("opération");
        let sealed = seal(&op, author).expect("auteur du signataire");
        let frame = encode_envelope_frame(&sealed, 400).expect("tient");
        sim.inject(WRITER, LinkId(0), peer, frame)
            .expect("injection");
        parent = head(sim, WRITER);
    }
    horizon
}

/// Les écritures que la trace dit bloquées sur `node`, avec leur auteur.
fn blocked(sim: &Simulation, node: usize) -> Vec<(OpId, PublicKey)> {
    sim.trace()
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::WriteBlocked {
                node: at,
                entity: blocked,
                op,
                author,
                ..
            } if *at == node && *blocked == entity() => Some((*op, *author)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_pile_of_twenty_cut_writes_blocks_one_write_and_the_next_one_arrives() {
    let mut sim = Simulation::with_administrator(1, 3, ADMINISTRATOR).expect("simulation");
    sim.connect(ADMINISTRATOR, WRITER, link()).expect("lien");
    sim.connect(WRITER, READER, link()).expect("lien");
    let author = Ed25519Signer::from_seed(REVOKED_SEED);
    sim.enrol(ADMINISTRATOR, &author.public_key())
        .expect("enrôlement");
    sim.run_until_idle().expect("exécution");
    sim.write(WRITER, state(1)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    let horizon = pile(&mut sim, &author, 20);
    sim.write(WRITER, state(2)).expect("écriture");
    let above = head(&sim, WRITER);
    sim.run_until_idle().expect("exécution");

    sim.revoke(ADMINISTRATOR, &author.public_key(), horizon)
        .expect("révocation");
    sim.run_until_idle().expect("exécution");
    sim.write(WRITER, state(4)).expect("écriture");
    sim.run_until_idle().expect("exécution");

    let writer = sim.key(WRITER).expect("clé");
    assert_eq!(blocked(&sim, WRITER), vec![(above, writer)]);
    assert_eq!(sim.published_state(READER, &entity()), Some(&[4][..]));
}
