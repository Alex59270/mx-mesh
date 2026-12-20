use mx_core::{Priority, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, Action, Engine, EngineConfig, Event, FrameBody, FrameBudget, Ingestion, LinkId,
    Output,
};
use mx_ports::{LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{name, read_sent_all, registry_enrolling, signer, Observer, REFERENCE_HLC};

type TestEngine = Engine<MemStore, Ed25519Signer>;

const WRITER_SEED: [u8; 32] = [0x09; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const LINK: LinkId = LinkId(1);
const STATE: &str = "/t1/c42/state/track/cccc";

fn node() -> TestEngine {
    let mut engine = Engine::new(
        MemStore::new(),
        signer(WRITER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        EngineConfig::default(),
    );
    engine.handle(Event::LinkUp { link: LINK }).expect("LinkUp");
    engine
}

use crate::support::REFERENCE_SEED;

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
        payload: crate::support::set(&[payload]),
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
    let tick = engine.handle(Event::Tick { now: NOW }).expect("Tick");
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
    let tick = engine.handle(Event::Tick { now: NOW }).expect("Tick");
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
    assert_eq!(sent[0].1, crate::support::set(&[1]));
    assert_eq!(sent[1].1, crate::support::set(&[2]));
}

#[test]
fn a_composite_frame_with_two_operations_is_received_and_published_in_order() {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    let mut sender = Engine::new(
        MemStore::new(),
        signer(WRITER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
    );
    sender.handle(Event::LinkUp { link: LINK }).expect("LinkUp");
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
    let tick = sender.handle(Event::Tick { now: NOW }).expect("Tick");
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

    let mut receiver = Engine::new(
        MemStore::new(),
        signer([0x0b; 32]),
        registry_enrolling(&[signer(WRITER_SEED).public_key()]),
        config,
    );
    let output = receiver
        .handle(Event::FrameReceived {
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
