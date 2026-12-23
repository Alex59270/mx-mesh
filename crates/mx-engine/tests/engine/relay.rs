use mx_core::{OpId, Operation, PublicKey, UnixMillis};
use mx_crypto::{name_short_id, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_parents_request_frame, Action, Engine,
    EngineConfig, Event, FrameBody, Ingestion, LinkId, ParentsRequest,
};
use mx_ports::AllowAll;
use mx_ports::{Frame, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    enrolment_op, name, open_link, read_sent_all, registry_enrolling, revocation_op, sealed,
    signer, state_at, stored_ops, Observer, ADMIN_SEED, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const AUTHOR_SEED: [u8; 32] = [0x0b; 32];
const ENTITY: &str = "/t1/c42/state/relay/a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const FROM: LinkId = LinkId(7);
const HORIZON: u64 = REFERENCE_HLC + 10;

fn author() -> PublicKey {
    signer(AUTHOR_SEED).public_key()
}

fn receive(engine: &mut TestEngine, op: &Operation, seed: [u8; 32]) -> Vec<Ingestion> {
    let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame,
            now: NOW,
        })
        .expect("réception")
        .ingestions
}

fn inserted(ingestions: &[Ingestion]) -> OpId {
    let [Ingestion::Inserted(id)] = ingestions else {
        panic!("insertion attendue, obtenu {ingestions:?}");
    };
    *id
}

struct Scene {
    engine: TestEngine,
    before: Operation,
    before_id: OpId,
    after_id: OpId,
}

/// Un auteur écrit une opération avant l'horizon et une après ; le nœud apprend ensuite des
/// révocations de cet auteur aux horizons donnés.
fn scene(horizons: &[u64]) -> Scene {
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link(&mut engine, FROM);
    let enrolment = enrolment_op(&author(), 1_000);
    let enrolment_id = inserted(&receive(&mut engine, &enrolment, ADMIN_SEED));
    let before = state_at(AUTHOR_SEED, ENTITY, REFERENCE_HLC, Vec::new(), vec![1; 60]);
    let before_id = inserted(&receive(&mut engine, &before, AUTHOR_SEED));
    let after = state_at(AUTHOR_SEED, ENTITY, HORIZON + 5, vec![before_id], vec![2]);
    let after_id = inserted(&receive(&mut engine, &after, AUTHOR_SEED));
    let mut parent = enrolment_id;
    for (index, horizon) in horizons.iter().enumerate() {
        let hlc = 2_000 + u64::try_from(index).expect("petit");
        let revocation = revocation_op(&author(), *horizon, hlc, vec![parent]);
        parent = inserted(&receive(&mut engine, &revocation, ADMIN_SEED));
    }
    Scene {
        engine,
        before,
        before_id,
        after_id,
    }
}

fn ask(engine: &mut TestEngine, request: &ParentsRequest) -> Vec<Frame> {
    let frame = encode_parents_request_frame(request, 200).expect("tient");
    let output = engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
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
            .expect("tic");
        actions.extend(tick.actions);
        turns += 1;
        assert!(turns < 8, "les réponses attendues ne se vident pas");
    }
    actions
        .into_iter()
        .map(|action| match action {
            Action::Send { to, frame } => {
                assert_eq!(to, FROM);
                frame
            }
            other => panic!("réponse attendue, obtenu {other:?}"),
        })
        .collect()
}

fn served(engine: &TestEngine, frames: &[Frame]) -> Vec<Operation> {
    let observer = Observer {
        keys: vec![
            author(),
            signer(REFERENCE_SEED).public_key(),
            signer(ADMIN_SEED).public_key(),
        ],
        names: vec![name(ENTITY)],
        store: engine.store(),
    };
    frames
        .iter()
        .flat_map(|frame| read_sent_all(frame, &observer))
        .map(|sent| sent.op().clone())
        .collect()
}

fn by_prefixes(ids: &[&OpId]) -> ParentsRequest {
    let prefixes = ids.iter().map(|id| id.prefix()).collect();
    ParentsRequest::new(prefixes, Vec::new()).expect("demande valide")
}

fn by_name() -> ParentsRequest {
    ParentsRequest::new(Vec::new(), vec![name_short_id(&name(ENTITY))]).expect("demande valide")
}

#[test]
fn a_parents_request_is_not_answered_with_an_op_past_the_revocation_horizon() {
    let mut scene = scene(&[HORIZON]);
    let request = by_prefixes(&[&scene.before_id, &scene.after_id]);
    let frames = ask(&mut scene.engine, &request);
    assert_eq!(served(&scene.engine, &frames), vec![scene.before]);
}

#[test]
fn a_name_request_is_answered_with_a_hint_while_an_op_before_the_revocation_horizon_is_served() {
    let mut scene = scene(&[HORIZON]);
    let frames = ask(&mut scene.engine, &by_name());
    let [frame] = frames.as_slice() else {
        panic!("un indice attendu, obtenu {frames:?}");
    };
    assert!(matches!(decode_frame(frame), Ok(FrameBody::NameHint(_))));
}

#[test]
fn a_name_request_gets_no_hint_when_every_op_of_the_entity_is_past_the_revocation_horizon() {
    let mut scene = scene(&[REFERENCE_HLC - 1]);
    assert!(ask(&mut scene.engine, &by_name()).is_empty());
}

#[test]
fn with_several_revocations_of_the_same_key_the_smallest_horizon_filters() {
    let mut scene = scene(&[HORIZON + 100, HORIZON, HORIZON + 50]);
    let request = by_prefixes(&[&scene.before_id, &scene.after_id]);
    let frames = ask(&mut scene.engine, &request);
    assert_eq!(served(&scene.engine, &frames), vec![scene.before]);
}

#[test]
fn a_total_cut_serves_nothing_from_the_author() {
    let mut scene = scene(&[0]);
    let request = by_prefixes(&[&scene.before_id, &scene.after_id]);
    assert!(ask(&mut scene.engine, &request).is_empty());
    assert!(ask(&mut scene.engine, &by_name()).is_empty());
}

#[test]
fn without_revocation_both_ops_are_served() {
    let mut scene = scene(&[]);
    let request = by_prefixes(&[&scene.before_id, &scene.after_id]);
    assert_eq!(ask(&mut scene.engine, &request).len(), 2);
}

#[test]
fn a_revocation_op_is_still_served_after_its_target_is_cut_off() {
    let mut scene = scene(&[0]);
    let revocations = stored_ops(scene.engine.store())
        .iter()
        .filter(|op| op.op().author() == signer(ADMIN_SEED).public_key())
        .map(|op| op.id())
        .collect::<Vec<_>>();
    let ids = revocations.iter().collect::<Vec<_>>();
    let frames = ask(&mut scene.engine, &by_prefixes(&ids));
    assert_eq!(served(&scene.engine, &frames).len(), revocations.len());
}
