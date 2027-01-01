//! Un nœud feuille et un voisin dont les registres diffèrent : l'empreinte `05` répare l'écart.

use std::collections::VecDeque;

use mx_core::{EntityName, NodeId, OpId, Priority, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_custody::StaticPolicy;
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_parents_request_frame, Action, Engine,
    EngineConfig, Event, FrameBody, FrameBudget, Ingestion, LinkId, Output, ParentsRequest,
};
use mx_ports::{AllowAll, Frame, LocalWrite, Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    acl_prefix, enrolment_op, host, open_link, registry_enrolling, revocation_op, sealed, signer,
    state_at, ADMIN_SEED, REFERENCE_HLC,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const NEIGHBOUR_SEED: [u8; 32] = [0x41; 32];
const VICTIM_SEED: [u8; 32] = [0x42; 32];
const LINK: LinkId = LinkId(1);
const OTHER: LinkId = LinkId(2);
const CLOSED: LinkId = LinkId(9);
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn key(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn node(seed: [u8; 32], leaf: bool) -> TestEngine {
    let mut config = EngineConfig::default();
    config.leaf = leaf;
    config.frame_budget = FrameBudget(400);
    config.reconcile = false;
    // Aucun `LinkReady` dans ces essais : un crédit s'épuiserait.
    config.link_credit_frames = None;
    Engine::with_access(
        MemStore::new(),
        signer(seed),
        registry_enrolling(&[key(VICTIM_SEED)]),
        config,
        StaticPolicy::unsecured(),
        AllowAll,
    )
}

/// La feuille signe avec la clé d'administration : elle écrit le registre elle-même.
fn leaf() -> TestEngine {
    node(ADMIN_SEED, true)
}

fn write(engine: &mut TestEngine, (entity, payload): (EntityName, Vec<u8>)) -> OpId {
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity,
                priority: Priority::Flash,
                payload,
            },
            now: host(NOW),
        })
        .expect("écriture du registre");
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("insertion attendue, obtenu {other:?}"),
    }
}

fn revocation() -> (EntityName, Vec<u8>) {
    mx_registry::revocation("t1", &key(VICTIM_SEED), mx_core::Hlc::from_raw(0)).expect("révocation")
}

fn receive(engine: &mut TestEngine, from: LinkId, frame: Frame) -> Output {
    engine
        .handle(Event::FrameReceived {
            from,
            peer: NodeId([0; 32]),
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

fn frames(output: Output) -> Vec<(LinkId, Frame)> {
    output
        .actions
        .into_iter()
        .filter_map(|action| match action {
            Action::Send { to, frame } => Some((to, frame)),
            _ => None,
        })
        .collect()
}

/// Ouvre `LINK` des deux côtés et livre tout ce que chacun émet, jusqu'au silence.
fn link_up_and_exchange(a: &mut TestEngine, b: &mut TestEngine) {
    let mut queue = VecDeque::new();
    for (to, engine) in [(1, &mut *a), (0, &mut *b)] {
        let up = engine
            .handle(Event::LinkUp {
                link: LINK,
                now: host(NOW),
            })
            .expect("LinkUp");
        queue.extend(frames(up).into_iter().map(|(_, frame)| (to, frame)));
    }
    for _ in 0..200 {
        let Some((to, frame)) = queue.pop_front() else {
            return;
        };
        let engine = if to == 0 { &mut *a } else { &mut *b };
        let output = receive(engine, LINK, frame);
        queue.extend(frames(output).into_iter().map(|(_, frame)| (1 - to, frame)));
    }
    panic!("les deux nœuds ne se taisent pas");
}

fn holds(engine: &TestEngine, id: OpId) -> bool {
    engine.store().get(&id).expect("lecture").is_some()
}

fn refuses_the_victim(engine: &mut TestEngine) -> bool {
    refuses(engine, VICTIM_SEED)
}

fn refuses(engine: &mut TestEngine, author: [u8; 32]) -> bool {
    let state = state_at(
        author,
        "/t1/c42/state/leaf/a",
        REFERENCE_HLC,
        Vec::new(),
        vec![1],
    );
    let frame = encode_envelope_frame(&sealed(&state, author), 400).expect("tient");
    let output = receive(engine, LINK, frame);
    !matches!(output.ingestions.as_slice(), [Ingestion::Inserted(_)])
}

#[test]
fn a_neighbour_without_the_revocation_accepts_the_victim() {
    let mut neighbour = node(NEIGHBOUR_SEED, false);
    open_link(&mut neighbour, LINK);
    assert!(!refuses_the_victim(&mut neighbour), "témoin");
}

#[test]
fn a_revocation_written_by_a_leaf_while_the_link_was_down_reaches_the_neighbour() {
    let mut leaf = leaf();
    let mut neighbour = node(NEIGHBOUR_SEED, false);
    let id = write(&mut leaf, revocation());

    link_up_and_exchange(&mut leaf, &mut neighbour);

    assert!(holds(&neighbour, id));
    assert!(refuses_the_victim(&mut neighbour));
}

#[test]
fn a_revocation_a_leaf_got_from_a_departed_node_reaches_the_neighbour() {
    for neighbour_leaf in [true, false] {
        let mut leaf = node([0x43; 32], true);
        let mut neighbour = node(NEIGHBOUR_SEED, neighbour_leaf);
        let op = revocation_op(&key(VICTIM_SEED), 0, 2_000, Vec::new());
        let frame = encode_envelope_frame(&sealed(&op, ADMIN_SEED), 400).expect("tient");
        let _ = receive(&mut leaf, CLOSED, frame);

        link_up_and_exchange(&mut leaf, &mut neighbour);

        assert!(
            holds(&neighbour, mx_crypto::op_id(&op)),
            "voisin feuille : {neighbour_leaf}"
        );
        assert!(
            refuses_the_victim(&mut neighbour),
            "voisin feuille : {neighbour_leaf}"
        );
    }
}

#[test]
fn an_enrolment_a_grant_and_a_retraction_written_by_a_leaf_reach_the_neighbour() {
    let mut leaf = leaf();
    let mut neighbour = node(NEIGHBOUR_SEED, false);
    let target = key([0x44; 32]);
    let prefix = acl_prefix("c42/state/leaf");
    let ids = [
        write(
            &mut leaf,
            mx_registry::enrolment("t1", &target).expect("enrôlement"),
        ),
        write(
            &mut leaf,
            mx_registry::acl_grant("t1", &target, &prefix).expect("octroi"),
        ),
        write(
            &mut leaf,
            mx_registry::acl_retraction("t1", &target, &prefix, mx_core::Hlc::from_raw(1))
                .expect("retrait"),
        ),
    ];

    link_up_and_exchange(&mut leaf, &mut neighbour);

    for (rank, id) in ids.into_iter().enumerate() {
        assert!(holds(&neighbour, id), "écriture {rank}");
    }
}

#[test]
fn a_neighbour_that_also_missed_the_parent_enrolment_gets_both() {
    let mut leaf = node([0x43; 32], true);
    let mut neighbour = node(NEIGHBOUR_SEED, false);
    let parent = enrolment_op(&key([0x44; 32]), 1_000);
    let child = revocation_op(&key([0x44; 32]), 0, 2_000, vec![mx_crypto::op_id(&parent)]);
    for op in [&parent, &child] {
        let frame = encode_envelope_frame(&sealed(op, ADMIN_SEED), 400).expect("tient");
        let _ = receive(&mut leaf, CLOSED, frame);
    }

    link_up_and_exchange(&mut leaf, &mut neighbour);

    assert!(holds(&neighbour, mx_crypto::op_id(&parent)));
    assert!(holds(&neighbour, mx_crypto::op_id(&child)));
    assert!(refuses(&mut neighbour, [0x44; 32]));
}

#[test]
fn between_equal_registries_a_leaf_sends_nothing_but_fingerprints() {
    let mut leaf = leaf();
    let mut neighbour = node(NEIGHBOUR_SEED, false);
    let op = revocation_op(&key([0x44; 32]), 0, 2_000, Vec::new());
    for engine in [&mut leaf, &mut neighbour] {
        let frame = encode_envelope_frame(&sealed(&op, ADMIN_SEED), 400).expect("tient");
        let _ = receive(engine, CLOSED, frame);
        assert!(holds(engine, mx_crypto::op_id(&op)));
    }
    link_up_and_exchange(&mut leaf, &mut neighbour);

    let period = EngineConfig::default().sync_period.0;
    let mut sent = Vec::new();
    for step in 1..=10 {
        let now = host(UnixMillis(NOW.0 + step * period));
        let ticked = frames(leaf.handle(Event::Tick { now }).expect("Tick"));
        for (_, frame) in frames(neighbour.handle(Event::Tick { now }).expect("Tick")) {
            let output = leaf
                .handle(Event::FrameReceived {
                    from: LINK,
                    peer: NodeId([0; 32]),
                    frame,
                    now,
                })
                .expect("réception");
            sent.extend(frames(output));
        }
        sent.extend(ticked);
    }

    assert!(
        !sent.is_empty(),
        "témoin : la feuille annonce son empreinte"
    );
    for (_, frame) in sent {
        assert!(matches!(
            decode_frame(&frame),
            Ok(FrameBody::RegistryFingerprint(_))
        ));
    }
}

#[test]
fn a_leaf_neither_relays_at_reception_nor_serves_anothers_registry_parent() {
    let mut leaf = node([0x43; 32], true);
    open_link(&mut leaf, LINK);
    open_link(&mut leaf, OTHER);
    let op = enrolment_op(&key([0x44; 32]), 1_000);
    let frame = encode_envelope_frame(&sealed(&op, ADMIN_SEED), 400).expect("tient");

    let received = receive(&mut leaf, LINK, frame);

    assert!(matches!(
        received.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert!(frames(received).is_empty(), "aucun relais");

    let request = ParentsRequest::new(vec![mx_crypto::op_id(&op).prefix()], Vec::new())
        .expect("demande valide");
    let asked = receive(
        &mut leaf,
        LINK,
        encode_parents_request_frame(&request, 200).expect("tient"),
    );
    let mut answered = frames(asked);
    answered.extend(frames(
        leaf.handle(Event::Tick { now: host(NOW) }).expect("Tick"),
    ));
    assert!(answered.is_empty(), "aucune réponse : {answered:?}");
}
