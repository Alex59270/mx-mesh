use mx_core::{Hlc, OpId, Operation, Priority, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineConfig, Event, FrameBudget, Ingestion, LinkId,
    Output, Refusal,
};
use mx_ports::AllowAll;
use mx_ports::{EntityUpdate, Frame, LocalWrite, Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    host, name, open_link, registry_enrolling, sealed, set, signer, stored, REFERENCE_HLC,
    REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const STATE: &str = "/t1/c42/state/track/7f3a";
const SET: &str = "/t1/c42/state/set-tags/7f3a";
const MAP: &str = "/t1/c42/state/map-attrs/7f3a";
const OBS: &str = "/t1/c42/obs/track/7f3a";
const SEED_A: [u8; 32] = [0x0a; 32];
const SEED_B: [u8; 32] = [0x0b; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const LINK: LinkId = LinkId(1);

fn node(seed: [u8; 32]) -> TestEngine {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    let keys = [
        signer(SEED_A).public_key(),
        signer(SEED_B).public_key(),
        signer(REFERENCE_SEED).public_key(),
    ];
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(seed),
        registry_enrolling(&keys),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link(&mut engine, LINK);
    engine
}

fn write(engine: &mut TestEngine, payload: Vec<u8>) -> Output {
    write_to(engine, STATE, payload)
}

fn write_to(engine: &mut TestEngine, entity: &str, payload: Vec<u8>) -> Output {
    let mut output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority: Priority::Routine,
                payload,
            },
            now: host(NOW),
        })
        .expect("écriture");
    let tick = engine.handle(Event::Tick { now: host(NOW) }).expect("Tick");
    output.actions.extend(tick.actions);
    output.ingestions.extend(tick.ingestions);
    output
}

fn deliver(engine: &mut TestEngine, frames: &[Frame]) -> Vec<Output> {
    frames
        .iter()
        .map(|frame| {
            engine
                .handle(Event::FrameReceived {
                    peer: mx_core::NodeId([0; 32]),
                    from: LINK,
                    frame: frame.clone(),
                    now: host(NOW),
                })
                .expect("réception")
        })
        .collect()
}

fn sent(output: &Output) -> Vec<Frame> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame.clone()),
            _ => None,
        })
        .collect()
}

fn published(outputs: &[&Output]) -> Vec<EntityUpdate> {
    outputs
        .iter()
        .flat_map(|output| output.actions.iter())
        .filter_map(|action| match action {
            Action::Publish(update) => Some(update.clone()),
            _ => None,
        })
        .collect()
}

fn values(output: &Output) -> Vec<Vec<u8>> {
    published(&[output])
        .into_iter()
        .map(|update| update.value)
        .collect()
}

fn receive_op(engine: &mut TestEngine, op: &Operation) -> Output {
    let frame = encode_envelope_frame(&sealed(op, REFERENCE_SEED), 400).expect("tient");
    deliver(engine, &[frame]).remove(0)
}

fn reference(entity: &str, hlc: u64, parents: Vec<OpId>, payload: Vec<u8>) -> Operation {
    Operation::new(
        name(entity),
        parents,
        Hlc::from_raw(REFERENCE_HLC + hlc),
        signer(REFERENCE_SEED).public_key(),
        Priority::Routine,
        payload,
    )
    .expect("au plus 3 parents")
}

fn inserted_id(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("une insertion attendue, obtenu {other:?}"),
    }
}

#[test]
fn two_nodes_that_wrote_the_same_entity_during_a_cut_publish_the_same_value_after_reconnection() {
    let (mut a, mut b) = (node(SEED_A), node(SEED_B));
    let wrote_a = write(&mut a, set(b"from a"));
    let wrote_b = write(&mut b, set(b"from b"));
    let at_b = deliver(&mut b, &sent(&wrote_a));
    let at_a = deliver(&mut a, &sent(&wrote_b));
    let seen_by_a = published(&[&wrote_a, &at_a[0]]);
    let seen_by_b = published(&[&wrote_b, &at_b[0]]);
    assert_eq!(seen_by_a.last(), seen_by_b.last());
    assert!(seen_by_a.last().is_some());
}

#[test]
fn a_descendant_with_a_smaller_hlc_is_published_over_its_ancestor() {
    let mut engine = node(SEED_A);
    let ancestor = reference(STATE, 500, Vec::new(), set(b"ancestor"));
    let first = receive_op(&mut engine, &ancestor);
    let child = reference(STATE, 1, vec![inserted_id(&first)], set(b"descendant"));
    let output = receive_op(&mut engine, &child);
    assert_eq!(
        output.actions,
        vec![Action::Publish(EntityUpdate {
            entity: name(STATE),
            hlc: Hlc::from_raw(REFERENCE_HLC + 1),
            value: b"descendant".to_vec(),
        })]
    );
}

#[test]
fn a_concurrent_write_that_loses_does_not_change_the_published_value() {
    let mut engine = node(SEED_A);
    receive_op(
        &mut engine,
        &reference(STATE, 20, Vec::new(), set(b"winner")),
    );
    let output = receive_op(
        &mut engine,
        &reference(STATE, 10, Vec::new(), set(b"loser")),
    );
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert!(published(&[&output]).is_empty());
}

#[test]
fn a_merge_of_heads_without_content_changes_neither_the_state_nor_the_publication() {
    let mut engine = node(SEED_A);
    let low = inserted_id(&receive_op(
        &mut engine,
        &reference(STATE, 10, Vec::new(), set(b"low")),
    ));
    let high = inserted_id(&receive_op(
        &mut engine,
        &reference(STATE, 20, Vec::new(), set(b"high")),
    ));
    let mut parents = vec![low, high];
    parents.sort();
    let output = receive_op(&mut engine, &reference(STATE, 30, parents, Vec::new()));
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert!(published(&[&output]).is_empty());
}

#[test]
fn a_malformed_mutation_is_refused_with_its_reason_and_nothing_is_stored() {
    let mut engine = node(SEED_A);
    let output = receive_op(&mut engine, &reference(STATE, 0, Vec::new(), vec![0x05]));
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::Mutation(_))]
    ));
    assert!(output.actions.is_empty());
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn a_local_write_with_a_malformed_mutation_is_refused_and_nothing_is_stored() {
    let mut engine = node(SEED_A);
    let result = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: name(STATE),
            priority: Priority::Routine,
            payload: vec![0x05],
        },
        now: host(NOW),
    });
    assert!(matches!(result, Err(mx_engine::EngineError::Mutation(_))));
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn the_value_of_an_obs_is_the_latest_observation_in_both_arrival_orders() {
    for order in [[0, 1], [1, 0]] {
        let mut engine = node(SEED_A);
        let ops = [
            reference(OBS, 10, Vec::new(), b"old".to_vec()),
            reference(OBS, 20, Vec::new(), b"new".to_vec()),
        ];
        let outputs: Vec<Output> = order
            .iter()
            .map(|&i| receive_op(&mut engine, &ops[i]))
            .collect();
        let refs: Vec<&Output> = outputs.iter().collect();
        let last = published(&refs).pop().expect("publication");
        assert_eq!(last.value, b"new".to_vec());
    }
}

fn engine_over(store: MemStore) -> TestEngine {
    let keys = [signer(REFERENCE_SEED).public_key()];
    Engine::with_access(
        store,
        signer(SEED_A),
        registry_enrolling(&keys),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn journal_with(ops: &[&Operation]) -> MemStore {
    let mut store = MemStore::new();
    for op in ops {
        store
            .insert(mx_crypto::open(sealed(op, REFERENCE_SEED)).expect("signature valide"))
            .expect("insertion");
    }
    store
}

#[test]
fn an_engine_started_on_an_existing_journal_merges_with_the_state_already_stored() {
    let stored_root = reference(STATE, 20, Vec::new(), set(b"stored"));
    let stored_root_id = mx_crypto::op_id(&stored_root);
    let stored_child = reference(STATE, 30, vec![stored_root_id], set(b"newer"));
    let mut engine = engine_over(journal_with(&[&stored_root, &stored_child]));
    let loser = receive_op(
        &mut engine,
        &reference(STATE, 10, Vec::new(), set(b"loser")),
    );
    // La seule publication est la republication de la valeur du journal.
    assert_eq!(values(&loser), [b"newer".to_vec()]);
    let winner = receive_op(
        &mut engine,
        &reference(STATE, 40, Vec::new(), set(b"winner")),
    );
    assert_eq!(
        published(&[&winner])
            .last()
            .map(|update| update.value.clone()),
        Some(b"winner".to_vec())
    );
    let covered = receive_op(
        &mut engine,
        &reference(STATE, 5, vec![stored_root_id], set(b"sibling")),
    );
    assert!(published(&[&covered]).is_empty());
}

#[test]
fn an_engine_started_on_an_existing_journal_keeps_the_latest_obs_as_the_value() {
    let stored = reference(OBS, 20, Vec::new(), b"stored".to_vec());
    let mut engine = engine_over(journal_with(&[&stored]));
    let older = receive_op(
        &mut engine,
        &reference(OBS, 10, Vec::new(), b"older".to_vec()),
    );
    // La seule publication est la republication de la valeur du journal.
    assert_eq!(values(&older), [b"stored".to_vec()]);
    let newer = receive_op(
        &mut engine,
        &reference(OBS, 30, Vec::new(), b"newer".to_vec()),
    );
    assert_eq!(
        published(&[&newer])
            .last()
            .map(|update| update.value.clone()),
        Some(b"newer".to_vec())
    );
}

#[test]
fn a_write_overwrites_the_heads_it_reaches_only_through_a_content_free_merge() {
    let mut engine = node(SEED_A);
    let loud = inserted_id(&receive_op(
        &mut engine,
        &reference(STATE, 90, Vec::new(), set(b"loud")),
    ));
    let other = inserted_id(&receive_op(
        &mut engine,
        &reference(STATE, 20, Vec::new(), set(b"other")),
    ));
    let mut heads = vec![loud, other];
    heads.sort();
    let merge = inserted_id(&receive_op(
        &mut engine,
        &reference(STATE, 30, heads, Vec::new()),
    ));
    let output = receive_op(
        &mut engine,
        &reference(STATE, 5, vec![merge], set(b"after")),
    );
    assert_eq!(
        published(&[&output])
            .last()
            .map(|update| update.value.clone()),
        Some(b"after".to_vec())
    );
}

fn mutation(mutation: &mx_crdt::Mutation) -> Vec<u8> {
    mutation.encode().expect("encodable")
}

#[test]
fn an_add_made_during_a_cut_survives_a_concurrent_remove_on_both_nodes_after_reconnection() {
    let (mut a, mut b) = (node(SEED_A), node(SEED_B));
    let first = write_to(
        &mut a,
        SET,
        mutation(&mx_crdt::Mutation::Add(b"x".to_vec())),
    );
    deliver(&mut b, &sent(&first));
    let removed = write_to(
        &mut a,
        SET,
        mutation(&mx_crdt::Mutation::Remove(b"x".to_vec())),
    );
    let added = write_to(
        &mut b,
        SET,
        mutation(&mx_crdt::Mutation::Add(b"x".to_vec())),
    );
    assert_eq!(
        published(&[&removed])
            .last()
            .map(|update| update.value.clone()),
        Some(vec![0x80])
    );
    let at_b = deliver(&mut b, &sent(&removed));
    let at_a = deliver(&mut a, &sent(&added));
    let seen_by_a = published(&[&removed, &at_a[0]]);
    let seen_by_b = published(&[&added, &at_b[0]]);
    let alive = Some(vec![0x81, 0x41, b'x']);
    assert_eq!(seen_by_a.last().map(|update| update.value.clone()), alive);
    assert_eq!(seen_by_b.last().map(|update| update.value.clone()), alive);
    assert_eq!(seen_by_a.last(), seen_by_b.last());
}

#[test]
fn a_mutation_of_another_type_than_the_name_is_refused_for_a_local_write_and_a_received_op() {
    let mut engine = node(SEED_A);
    let add = mutation(&mx_crdt::Mutation::Add(b"x".to_vec()));
    let result = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: name(STATE),
            priority: Priority::Routine,
            payload: add,
        },
        now: host(NOW),
    });
    assert!(matches!(result, Err(mx_engine::EngineError::Mutation(_))));
    let output = receive_op(&mut engine, &reference(SET, 1, Vec::new(), set(b"x")));
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::Mutation(_))]
    ));
}

#[test]
fn an_add_received_again_after_a_remove_covered_it_is_not_integrated_twice() {
    let mut engine = node(SEED_A);
    let add = reference(
        SET,
        1,
        Vec::new(),
        mutation(&mx_crdt::Mutation::Add(b"x".to_vec())),
    );
    let first = receive_op(&mut engine, &add);
    let removal = reference(
        SET,
        2,
        vec![inserted_id(&first)],
        mutation(&mx_crdt::Mutation::Remove(b"x".to_vec())),
    );
    receive_op(&mut engine, &removal);
    let again = receive_op(&mut engine, &add);
    assert!(matches!(
        again.ingestions.as_slice(),
        [Ingestion::AlreadyPresent(_)]
    ));
    assert!(published(&[&again]).is_empty());
}

#[test]
fn two_nodes_that_touch_different_keys_of_a_map_during_a_cut_publish_the_same_map_after_reconnection(
) {
    let put = |key: &[u8], value: &[u8]| {
        mutation(&mx_crdt::Mutation::Put {
            key: key.to_vec(),
            value: value.to_vec(),
        })
    };
    let (mut a, mut b) = (node(SEED_A), node(SEED_B));
    let at_a = write_to(&mut a, MAP, put(b"j", b"v"));
    let at_b = write_to(&mut b, MAP, put(b"k", b"w"));
    let received_by_b = deliver(&mut b, &sent(&at_a));
    let received_by_a = deliver(&mut a, &sent(&at_b));
    let both = Some(vec![
        0x82, 0x82, 0x41, b'j', 0x41, b'v', 0x82, 0x41, b'k', 0x41, b'w',
    ]);
    let seen_by_a = published(&[&at_a, &received_by_a[0]]);
    let seen_by_b = published(&[&at_b, &received_by_b[0]]);
    assert_eq!(seen_by_a.last().map(|update| update.value.clone()), both);
    assert_eq!(seen_by_a.last(), seen_by_b.last());
}
