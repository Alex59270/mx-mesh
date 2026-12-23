use mx_core::{NodeId, OpId, Operation, Priority, PublicKey, UnixMillis};
use mx_crypto::{name_short_id, Ed25519Signer};
use mx_custody::{GuardFactor, StaticPolicy};
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_parents_request_frame,
    encode_registry_fingerprint_frame, Action, Engine, EngineConfig, Event, FrameBody, FrameBudget,
    Ingestion, LinkId, Output, ParentsRequest,
};
use mx_ports::AllowAll;
use mx_ports::{Frame, LocalWrite, Signer};
use mx_registry::RegistryFingerprint;
use mx_store_mem::MemStore;

use crate::support::{
    enrolment_op, name, open_link, read_sent_all, registry_enrolling, sealed, set, signer,
    state_at, Observer, ADMIN_SEED, REFERENCE_HLC,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const LEAF_SEED: [u8; 32] = [0x31; 32];
const AUTHOR_SEED: [u8; 32] = [0x32; 32];
const G1_SEED: [u8; 32] = [0x33; 32];
const G2_SEED: [u8; 32] = [0x34; 32];
const G3_SEED: [u8; 32] = [0x35; 32];
const LINK: LinkId = LinkId(5);
const CLOSED: LinkId = LinkId(9);
const ENTITY: &str = "/t1/c42/state/leaf/a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn config_with_leaf(leaf: bool) -> EngineConfig {
    let mut config = crate::support::quiet_config();
    config.leaf = leaf;
    config
}

fn key(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn plain(seed: [u8; 32], config: EngineConfig) -> TestEngine {
    plain_enrolled(seed, config, &[])
}

fn plain_enrolled(seed: [u8; 32], config: EngineConfig, enrolled: &[PublicKey]) -> TestEngine {
    Engine::with_access(
        MemStore::new(),
        signer(seed),
        registry_enrolling(enrolled),
        config,
        StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn deliver(
    engine: &mut TestEngine,
    op: &Operation,
    seed: [u8; 32],
    link: LinkId,
    now: UnixMillis,
) -> Output {
    let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: link,
            frame,
            now,
        })
        .expect("réception")
}

fn inserted(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("insertion attendue, obtenu {other:?}"),
    }
}

fn sends(output: &Output) -> Vec<Frame> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame.clone()),
            _ => None,
        })
        .collect()
}

fn ask(engine: &mut TestEngine, request: &ParentsRequest) -> Vec<Frame> {
    let frame = encode_parents_request_frame(request, 200).expect("tient");
    let output = engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: LINK,
            frame,
            now: NOW,
        })
        .expect("réception");
    let mut actions = output.actions;
    let mut turns = 0;
    while engine.next_deadline() == Some(NOW) {
        let tick = engine
            .handle(Event::Tick {
                now: NOW,
                monotonic: mx_core::Millis(NOW.0),
            })
            .expect("Tick");
        actions.extend(tick.actions);
        turns += 1;
        assert!(turns < 8, "les réponses attendues ne se vident pas");
    }
    actions
        .into_iter()
        .filter_map(|action| match action {
            Action::Send { to, frame } => {
                assert_eq!(to, LINK);
                Some(frame)
            }
            _ => None,
        })
        .collect()
}

fn relay_scene(leaf: bool) -> (TestEngine, OpId) {
    let mut engine = plain(LEAF_SEED, config_with_leaf(leaf));
    open_link(&mut engine, LINK);
    let enrolment = enrolment_op(&key(AUTHOR_SEED), 1_000);
    let fed = deliver(&mut engine, &enrolment, ADMIN_SEED, LINK, NOW);
    let _ = inserted(&fed);
    let state = state_at(AUTHOR_SEED, ENTITY, REFERENCE_HLC, Vec::new(), vec![1; 60]);
    let received = deliver(&mut engine, &state, AUTHOR_SEED, LINK, NOW);
    (engine, inserted(&received))
}

fn custody_acks(local_seed: [u8; 32], author_seed: [u8; 32], config: EngineConfig) -> usize {
    let local = key(local_seed);
    let g2 = key(G2_SEED);
    let g3 = key(G3_SEED);
    let policy = StaticPolicy::with_factor(local, [local, g2, g3], GuardFactor::new(2))
        .expect("politique de garde valide");
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(local_seed),
        registry_enrolling(&[key(author_seed), local, g2, g3]),
        config,
        policy,
        AllowAll,
    );
    open_link(&mut engine, LINK);
    let state = state_at(author_seed, ENTITY, REFERENCE_HLC, Vec::new(), vec![1; 8]);
    let received = deliver(&mut engine, &state, author_seed, LINK, NOW);
    let _ = inserted(&received);
    let mut actions = received.actions;
    let tick = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: mx_core::Millis(NOW.0),
        })
        .expect("Tick");
    actions.extend(tick.actions);
    actions
        .iter()
        .filter(|action| {
            matches!(
                action,
                Action::Send { frame, .. }
                    if matches!(decode_frame(frame), Ok(FrameBody::CustodyAck(_)))
            )
        })
        .count()
}

fn released_operations(leaf: bool) -> Vec<Operation> {
    let mut config = config_with_leaf(leaf);
    config.frame_budget = FrameBudget(400);
    let mut engine = plain(LEAF_SEED, config);
    let target = key(G3_SEED);
    let enrolment = enrolment_op(&target, 1_000);
    let fed = deliver(&mut engine, &enrolment, ADMIN_SEED, CLOSED, NOW);
    let _ = inserted(&fed);
    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: NOW,
        })
        .expect("LinkUp");
    let [Action::Send { frame, .. }] = up.actions.as_slice() else {
        panic!(
            "une trame d'empreinte attendue au LinkUp, obtenu {:?}",
            up.actions
        );
    };
    assert!(matches!(
        decode_frame(frame),
        Ok(FrameBody::RegistryFingerprint(_))
    ));
    let written = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(ENTITY),
                priority: Priority::Routine,
                payload: set(&[7]),
            },
            now: NOW,
        })
        .expect("écriture locale");
    let _ = inserted(&written);
    assert!(
        sends(&written).is_empty(),
        "lien en amorçage : écriture retenue"
    );
    let peer = RegistryFingerprint::new([0xab; 32]);
    let frame = encode_registry_fingerprint_frame(&peer, 400).expect("tient");
    let released = engine
        .handle(Event::FrameReceived {
            peer: NodeId(key(G1_SEED).0),
            from: LINK,
            frame,
            now: UnixMillis(NOW.0 + 1),
        })
        .expect("empreinte du voisin");
    let observer = Observer {
        keys: vec![key(ADMIN_SEED), key(LEAF_SEED)],
        names: vec![
            mx_registry::key_entity_name("t1", &target).expect("nom"),
            name(ENTITY),
        ],
        store: engine.store(),
    };
    sends(&released)
        .iter()
        .flat_map(|frame| read_sent_all(frame, &observer))
        .map(|sent| sent.op().clone())
        .collect()
}

#[test]
fn class_0_enables_leaf_and_default_keeps_it_off() {
    assert!(!crate::support::quiet_config().leaf);
    assert!(EngineConfig::class_0().leaf);
    let mut deactivated = EngineConfig::class_0();
    deactivated.leaf = false;
    assert!(!deactivated.leaf);
    let mut activated = crate::support::quiet_config();
    activated.leaf = true;
    assert!(activated.leaf);
}

#[test]
fn a_leaf_emits_no_custody_ack_for_another_authors_state() {
    assert_eq!(
        custody_acks(G1_SEED, AUTHOR_SEED, crate::support::quiet_config()),
        1,
        "témoin : un gardien non feuille émet son accusé"
    );
    assert_eq!(
        custody_acks(G1_SEED, AUTHOR_SEED, EngineConfig::class_0()),
        0,
        "classe 0 : feuille par défaut"
    );
    let mut deactivated = EngineConfig::class_0();
    deactivated.leaf = false;
    assert_eq!(
        custody_acks(G1_SEED, AUTHOR_SEED, deactivated),
        1,
        "classe 0 : mode feuille désactivé"
    );
    assert_eq!(
        custody_acks(G1_SEED, AUTHOR_SEED, config_with_leaf(true)),
        0,
        "toute classe : mode feuille activé"
    );
}

#[test]
fn a_leaf_answers_no_parents_or_name_request_for_another_authors_operations() {
    let (mut leaf, id) = relay_scene(true);
    let prefixes = ParentsRequest::new(vec![id.prefix()], Vec::new()).expect("demande valide");
    assert!(
        ask(&mut leaf, &prefixes).is_empty(),
        "une demande de parents pour l'opération d'un autre reste sans réponse"
    );
    let names = ParentsRequest::new(Vec::new(), vec![name_short_id(&name(ENTITY))])
        .expect("demande valide");
    assert!(
        ask(&mut leaf, &names).is_empty(),
        "une demande de nom pour l'opération d'un autre reste sans réponse"
    );

    let (mut full, id) = relay_scene(false);
    let prefixes = ParentsRequest::new(vec![id.prefix()], Vec::new()).expect("demande valide");
    assert!(
        !ask(&mut full, &prefixes).is_empty(),
        "témoin : un nœud complet répond à la demande de parents"
    );
    let names = ParentsRequest::new(Vec::new(), vec![name_short_id(&name(ENTITY))])
        .expect("demande valide");
    assert!(
        !ask(&mut full, &names).is_empty(),
        "témoin : un nœud complet répond à la demande de nom"
    );
}

#[test]
fn a_leaf_still_emits_its_own_write_and_serves_requests_for_it() {
    let mut engine = plain_enrolled(LEAF_SEED, config_with_leaf(true), &[key(LEAF_SEED)]);
    open_link(&mut engine, LINK);
    let written = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(ENTITY),
                priority: Priority::Routine,
                payload: set(&[7]),
            },
            now: NOW,
        })
        .expect("écriture locale");
    let id = inserted(&written);
    let tick = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: mx_core::Millis(NOW.0),
        })
        .expect("Tick");
    let frames = sends(&tick);
    assert!(
        !frames.is_empty(),
        "l'écriture locale d'un nœud feuille part"
    );
    let observer = Observer {
        keys: vec![key(LEAF_SEED)],
        names: vec![name(ENTITY)],
        store: engine.store(),
    };
    let sent: Vec<Operation> = frames
        .iter()
        .flat_map(|frame| read_sent_all(frame, &observer))
        .map(|entry| entry.op().clone())
        .collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(mx_crypto::op_id(&sent[0]), id);
    assert_eq!(sent[0].author(), key(LEAF_SEED));

    let prefixes = ParentsRequest::new(vec![id.prefix()], Vec::new()).expect("demande valide");
    assert!(
        !ask(&mut engine, &prefixes).is_empty(),
        "une demande de parents pour sa propre opération est servie"
    );
    let names = ParentsRequest::new(Vec::new(), vec![name_short_id(&name(ENTITY))])
        .expect("demande valide");
    assert!(
        !ask(&mut engine, &names).is_empty(),
        "une demande de nom pour sa propre opération est servie"
    );
}

#[test]
fn a_leaf_receives_and_merges_another_authors_state() {
    let mut engine = plain(LEAF_SEED, config_with_leaf(true));
    open_link(&mut engine, LINK);
    let enrolment = enrolment_op(&key(AUTHOR_SEED), 1_000);
    let fed = deliver(&mut engine, &enrolment, ADMIN_SEED, LINK, NOW);
    let _ = inserted(&fed);
    let state = state_at(AUTHOR_SEED, ENTITY, REFERENCE_HLC, Vec::new(), vec![42]);
    let output = deliver(&mut engine, &state, AUTHOR_SEED, LINK, NOW);
    let _ = inserted(&output);
    let update = output
        .actions
        .iter()
        .find_map(|action| match action {
            Action::Publish(update) => Some(update.clone()),
            _ => None,
        })
        .expect("état fusionné publié");
    assert_eq!(update.entity, name(ENTITY));
    assert_eq!(update.value, vec![42]);
}

#[test]
fn a_leaf_does_not_relay_another_authors_registry_operations_at_linkup() {
    let leaf = released_operations(true);
    assert_eq!(
        leaf.len(),
        1,
        "seule l'écriture locale part, pas l'opération _mx d'autrui"
    );
    assert_eq!(leaf[0].author(), key(LEAF_SEED));
    assert_eq!(leaf[0].payload(), set(&[7]));

    let full = released_operations(false);
    assert_eq!(
        full.len(),
        2,
        "témoin : un nœud complet synchronise le registre puis son écriture"
    );
}
