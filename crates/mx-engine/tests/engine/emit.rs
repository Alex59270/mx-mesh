use mx_core::{OpId, Operation, Priority, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineConfig, Event, FrameError, LinkId, Output,
    DEFAULT_FRAME_BUDGET,
};
use mx_ports::AllowAll;
use mx_ports::{Frame, LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    name, open_link, read_sent, registry_enrolling, sealed, set, signer, state_at, Observer, Sent,
    REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const WRITER_SEED: [u8; 32] = [0x09; 32];
const STATE: &str = "/t1/c42/state/track/7f3a";
const OBS: &str = "/t1/c42/obs/track/7f3a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn node() -> TestEngine {
    Engine::with_access(
        MemStore::new(),
        signer(WRITER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn write(engine: &mut TestEngine, entity: &str, payload: Vec<u8>) -> Output {
    let payload = if entity == STATE {
        set(&payload)
    } else {
        payload
    };
    let mut output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority: Priority::Routine,
                payload,
            },
            now: NOW,
        })
        .expect("écriture");
    let tick = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: mx_core::Millis(NOW.0),
        })
        .expect("Tick");
    output.actions.extend(tick.actions);
    output.ingestions.extend(tick.ingestions);
    output
}

fn sent_frame(output: &Output) -> &Frame {
    output
        .actions
        .iter()
        .find_map(|action| match action {
            Action::Send { frame, .. } => Some(frame),
            _ => None,
        })
        .expect("une trame émise")
}

fn observed(engine: &TestEngine, frame: &Frame) -> Sent {
    let observer = Observer {
        keys: vec![signer(WRITER_SEED).public_key()],
        names: vec![name(STATE), name(OBS)],
        store: engine.store(),
    };
    read_sent(frame, &observer)
}

fn linked() -> TestEngine {
    let mut engine = node();
    open_link(&mut engine, LinkId(1));
    engine
}

fn root(offset: u64) -> Operation {
    state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + offset,
        Vec::new(),
        vec![u8::try_from(offset).expect("petit"); 32],
    )
}

fn receive_form_0(engine: &mut TestEngine, op: &Operation) {
    let frame = encode_envelope_frame(&sealed(op, REFERENCE_SEED), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame,
            now: NOW,
        })
        .expect("réception");
}

#[test]
fn an_entity_keeps_its_full_name_on_every_write_while_the_full_name_fits_the_budget() {
    let mut engine = linked();
    for round in 1..=3 {
        let output = write(&mut engine, OBS, vec![round; 32]);
        assert!(
            matches!(
                observed(&engine, sent_frame(&output)),
                Sent::CompressedFull(_)
            ),
            "écriture {round}"
        );
    }
}

#[test]
fn a_write_whose_full_name_exceeds_the_budget_carries_the_short_id_from_the_first_one() {
    let mut engine = linked();
    for round in 1..=2 {
        let output = write(&mut engine, OBS, vec![round; 100]);
        let frame = sent_frame(&output);
        assert!(frame.bytes.len() <= DEFAULT_FRAME_BUDGET.0);
        assert!(
            matches!(observed(&engine, frame), Sent::CompressedShort(_)),
            "écriture {round}"
        );
    }
}

#[test]
fn another_entity_starts_again_with_its_full_name() {
    let mut engine = linked();
    write(&mut engine, OBS, vec![1; 32]);
    let other = write(&mut engine, STATE, vec![2; 32]);
    assert!(matches!(
        observed(&engine, sent_frame(&other)),
        Sent::CompressedFull(_)
    ));
}

#[test]
fn a_name_learned_from_a_reception_does_not_shorten_a_name_that_fits() {
    let mut engine = linked();
    receive_form_0(&mut engine, &root(0));
    let output = write(&mut engine, STATE, vec![2; 32]);
    assert!(matches!(
        observed(&engine, sent_frame(&output)),
        Sent::CompressedFull(_)
    ));
}

#[test]
fn a_name_from_a_refused_frame_does_not_make_the_next_write_short() {
    let mut engine = linked();
    let mut bytes = encode_envelope_frame(&sealed(&root(0), REFERENCE_SEED), 400)
        .expect("tient")
        .bytes;
    let last = bytes.len() - 1;
    bytes[last] ^= 0x01;
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame: Frame { bytes },
            now: NOW,
        })
        .expect("réception");
    let output = write(&mut engine, STATE, vec![2; 32]);
    assert!(matches!(
        observed(&engine, sent_frame(&output)),
        Sent::CompressedFull(_)
    ));
}

#[test]
fn a_state_write_with_two_or_three_parents_leaves_in_form_3_within_the_default_budget() {
    for (parents, len, short) in [(2_u64, 185_usize, false), (3, 185, true)] {
        let mut engine = linked();
        let heads: Vec<Operation> = (0..parents).map(root).collect();
        for head in &heads {
            receive_form_0(&mut engine, head);
        }
        let output = write(&mut engine, STATE, vec![9; 32]);
        let frame = sent_frame(&output);
        assert_eq!(frame.bytes.len(), len, "{parents} parents");
        assert!(frame.bytes.len() <= DEFAULT_FRAME_BUDGET.0);
        let sent = observed(&engine, frame);
        assert_eq!(
            matches!(sent, Sent::CompressedShort(_)),
            short,
            "{parents} parents"
        );
        let mut expected: Vec<OpId> = heads.iter().map(mx_crypto::op_id).collect();
        expected.sort();
        assert_eq!(sent.op().parents(), expected);
        let canonical = encode_envelope_frame(&sealed_by_writer(sent.op()), DEFAULT_FRAME_BUDGET.0);
        assert!(
            matches!(canonical, Err(FrameError::TooLarge { len, .. }) if len > 200),
            "la forme 0 ne tiendrait pas : {canonical:?}"
        );
    }
}

fn sealed_by_writer(op: &Operation) -> mx_core::Envelope {
    sealed(op, WRITER_SEED)
}
