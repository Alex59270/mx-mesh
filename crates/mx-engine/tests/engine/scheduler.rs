use mx_core::{Priority, UnixMillis};
use mx_crypto::{compress, compress_short, name_short_id, op_id, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_envelope_frame, Action, Engine, Event, FrameBody,
    FrameBudget, Ingestion, LinkId, Output,
};
use mx_ports::AllowAll;
use mx_ports::{Frame, LocalWrite, Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    name, obs_at, open_link, read_sent_all, registry_enrolling, sealed, set, signer, Observer,
    REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const WRITER_SEED: [u8; 32] = [0x09; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const LINK: LinkId = LinkId(1);
const STATE: &str = "/t1/c42/state/track/cccc";

fn node() -> TestEngine {
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(WRITER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        crate::support::quiet_config(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link(&mut engine, LINK);
    engine
}

fn obs_write(entity: &str, priority: Priority, payload: u8) -> LocalWrite {
    LocalWrite {
        entity: name(entity),
        priority,
        payload: vec![payload; 32],
    }
}

fn state_write(priority: Priority, payload: u8) -> LocalWrite {
    LocalWrite {
        entity: name(STATE),
        priority,
        payload: set(&[payload]),
    }
}

fn sent_operations(engine: &TestEngine, output: &Output) -> Vec<(Priority, Vec<u8>)> {
    let observer = Observer {
        keys: vec![signer(WRITER_SEED).public_key()],
        names: vec![
            name("/t1/c42/obs/track/aaaa"),
            name("/t1/c42/obs/track/bbbb"),
            name(STATE),
        ],
        store: engine.store(),
    };
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame),
            _ => None,
        })
        .flat_map(|frame| read_sent_all(frame, &observer))
        .map(|sent| (sent.op().priority(), sent.op().payload().to_vec()))
        .collect()
}

#[test]
fn two_local_writes_of_different_priority_are_sent_in_priority_order() {
    let mut engine = node();
    let mut actions = Vec::new();
    let routine = engine
        .handle(Event::LocalWrite {
            write: obs_write("/t1/c42/obs/track/aaaa", Priority::Routine, 1),
            now: NOW,
        })
        .expect("écriture Routine");
    actions.extend(routine.actions);
    let flash = engine
        .handle(Event::LocalWrite {
            write: obs_write("/t1/c42/obs/track/bbbb", Priority::Flash, 2),
            now: NOW,
        })
        .expect("écriture Flash");
    actions.extend(flash.actions);
    let tick = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: mx_core::Millis(NOW.0),
        })
        .expect("Tick");
    actions.extend(tick.actions);
    let output = Output {
        actions,
        ingestions: Vec::new(),
    };
    let sent = sent_operations(&engine, &output);
    let priorities: Vec<Priority> = sent.iter().map(|(priority, _)| *priority).collect();
    assert_eq!(priorities, vec![Priority::Flash, Priority::Routine]);
    assert_eq!(sent[0].1[0], 2);
    assert_eq!(sent[1].1[0], 1);
}

#[test]
fn a_flash_state_write_promotes_its_queued_parent_before_itself() {
    let mut engine = node();
    let mut actions = Vec::new();
    let parent = engine
        .handle(Event::LocalWrite {
            write: state_write(Priority::Routine, 1),
            now: NOW,
        })
        .expect("écriture Routine");
    actions.extend(parent.actions);
    let child = engine
        .handle(Event::LocalWrite {
            write: state_write(Priority::Flash, 2),
            now: NOW,
        })
        .expect("écriture Flash");
    actions.extend(child.actions);
    let tick = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: mx_core::Millis(NOW.0),
        })
        .expect("Tick");
    actions.extend(tick.actions);
    let output = Output {
        actions,
        ingestions: Vec::new(),
    };
    let sent = sent_operations(&engine, &output);
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent.iter()
            .map(|(priority, _)| *priority)
            .collect::<Vec<_>>(),
        vec![Priority::Routine, Priority::Flash],
        "le parent promu passe avant son enfant, sa priorité sur le fil ne change pas"
    );
    assert_eq!(sent[0].1, set(&[1]));
    assert_eq!(sent[1].1, set(&[2]));
}

fn composite(items: &[Frame]) -> Frame {
    let mut bytes = vec![0x02];
    for item in items {
        let (&tag, body) = item.bytes.split_first().expect("élément non vide");
        let len = u16::try_from(body.len()).expect("corps court");
        bytes.push(tag);
        bytes.extend_from_slice(&len.to_be_bytes());
        bytes.extend_from_slice(body);
    }
    Frame { bytes }
}

#[test]
fn an_unresolved_element_of_a_composite_frame_is_kept_alone_and_admitted_once_resolved() {
    let unknown_name = "/t1/c42/obs/track/unkn";
    let other_name = "/t1/c42/obs/track/other";
    let mut config = crate::support::quiet_config();
    config.frame_budget = FrameBudget(400);
    let mut receiver = Engine::with_access(
        MemStore::new(),
        signer([0x0b; 32]),
        registry_enrolling(&[signer(WRITER_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link(&mut receiver, LINK);

    let other = obs_at(WRITER_SEED, other_name, REFERENCE_HLC, vec![9]);
    let other_unit = compress(&sealed(&other, WRITER_SEED)).expect("compressible");
    let other_frame = encode_compressed_frame(&other_unit, 400).expect("tient");
    let first = obs_at(WRITER_SEED, unknown_name, REFERENCE_HLC, vec![1]);
    let first_frame = encode_envelope_frame(&sealed(&first, WRITER_SEED), 400).expect("tient");
    let second = obs_at(WRITER_SEED, unknown_name, REFERENCE_HLC + 1, vec![2]);
    let second_unit = compress_short(&sealed(&second, WRITER_SEED)).expect("compressible");
    let second_frame = encode_compressed_frame(&second_unit, 400).expect("tient");

    let output = receiver
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LINK,
            frame: composite(&[other_frame, second_frame]),
            now: NOW,
        })
        .expect("réception composite");
    assert!(matches!(
        output.ingestions.first(),
        Some(Ingestion::Inserted(_))
    ));
    let missing_name = name_short_id(&name(unknown_name));
    assert!(matches!(
        output.ingestions.get(1),
        Some(Ingestion::AwaitingReferences { missing, .. })
            if missing.names == vec![missing_name]
    ));
    let second_id = op_id(&second);
    assert!(Store::get(receiver.store(), &second_id)
        .expect("lecture")
        .is_none());

    let resolved = receiver
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LINK,
            frame: first_frame,
            now: NOW,
        })
        .expect("résolution");
    assert!(resolved
        .ingestions
        .iter()
        .any(|ingestion| matches!(ingestion, Ingestion::Inserted(id) if *id == second_id)));
    assert!(Store::get(receiver.store(), &second_id)
        .expect("lecture")
        .is_some());
    assert!(resolved.actions.iter().any(|action| matches!(
        action,
        Action::Publish(update) if update.entity == name(unknown_name) && update.value == vec![2]
    )));
}

#[test]
fn a_composite_frame_with_two_operations_is_received_and_published_in_order() {
    let mut config = crate::support::quiet_config();
    config.frame_budget = FrameBudget(400);
    let mut sender = Engine::with_access(
        MemStore::new(),
        signer(WRITER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link(&mut sender, LINK);
    let first = obs_write("/t1/c42/obs/track/aaaa", Priority::Routine, 1);
    let second = obs_write("/t1/c42/obs/track/bbbb", Priority::Routine, 2);
    sender
        .handle(Event::LocalWrite {
            write: first,
            now: NOW,
        })
        .expect("première écriture");
    sender
        .handle(Event::LocalWrite {
            write: second,
            now: NOW,
        })
        .expect("seconde écriture");
    let tick = sender
        .handle(Event::Tick {
            now: NOW,
            monotonic: mx_core::Millis(NOW.0),
        })
        .expect("Tick");
    let frames: Vec<_> = tick
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame.clone()),
            _ => None,
        })
        .collect();
    let [frame] = frames.as_slice() else {
        panic!(
            "une seule trame composite attendue, obtenu {}",
            frames.len()
        );
    };
    let Ok(FrameBody::Composite(items)) = decode_frame(frame) else {
        panic!("trame composite attendue");
    };
    assert_eq!(items.len(), 2);

    let mut receiver = Engine::with_access(
        MemStore::new(),
        signer([0x0b; 32]),
        registry_enrolling(&[signer(WRITER_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let output = receiver
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LINK,
            frame: frame.clone(),
            now: NOW,
        })
        .expect("réception composite");
    assert_eq!(output.ingestions.len(), 2);
    assert!(output
        .ingestions
        .iter()
        .all(|ingestion| matches!(ingestion, Ingestion::Inserted(_))));
    let published: Vec<_> = output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Publish(update) => Some(update.entity.as_str().to_owned()),
            _ => None,
        })
        .collect();
    assert_eq!(
        published,
        vec![
            "/t1/c42/obs/track/aaaa".to_owned(),
            "/t1/c42/obs/track/bbbb".to_owned()
        ]
    );
}
