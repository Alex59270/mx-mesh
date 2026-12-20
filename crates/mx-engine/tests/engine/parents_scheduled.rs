use std::num::NonZeroUsize;

use mx_core::{EntityName, Hlc, OpId, Operation, ParentPrefix, Priority, UnixMillis, VerifiedOp};
use mx_crypto::{compress, op_id, open, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_envelope_frame, encode_parents_request_frame,
    Action, Engine, EngineConfig, Event, FailoverAfter, FrameBody, Ingestion, LinkId, Output,
    ParentsRequest, RetryLimit,
};
use mx_ports::{Frame, Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    name, read_sent_all, registry_enrolling, sealed, set, signer, Observer, REFERENCE_HLC,
    REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer>;

const STATE: &str = "/t1/c42/state/track/7f3a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const FIRST: LinkId = LinkId(1);
const SECOND: LinkId = LinkId(2);
const THIRD: LinkId = LinkId(3);

fn state_op(
    entity: &str,
    hlc: u64,
    parents: Vec<OpId>,
    priority: Priority,
    payload: Vec<u8>,
) -> Operation {
    Operation::new(
        name(entity),
        parents,
        Hlc::from_raw(hlc),
        signer(REFERENCE_SEED).public_key(),
        priority,
        set(&payload),
    )
    .expect("opération conforme")
}

fn form_0(op: &Operation) -> Frame {
    encode_envelope_frame(&sealed(op, REFERENCE_SEED), 1_000).expect("tient")
}

fn form_3(op: &Operation) -> Frame {
    let unit = compress(&sealed(op, REFERENCE_SEED)).expect("compressible");
    encode_compressed_frame(&unit, 1_000).expect("tient")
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

fn request_frame(parents: &[OpId]) -> Frame {
    let prefixes = parents.iter().map(OpId::prefix).collect();
    let request = ParentsRequest::new(prefixes, Vec::new()).expect("une à huit références");
    encode_parents_request_frame(&request, 200).expect("tient")
}

fn deliver(engine: &mut TestEngine, from: LinkId, frame: Frame, now: UnixMillis) -> Output {
    engine
        .handle(Event::FrameReceived {
            from,
            peer: mx_core::NodeId([0; 32]),
            frame,
            now,
        })
        .expect("réception")
}

fn tick(engine: &mut TestEngine, now: UnixMillis) -> Output {
    engine.handle(Event::Tick { now }).expect("tic")
}

fn sends_to(output: &Output, link: LinkId) -> Vec<Frame> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { to, frame } if *to == link => Some(frame.clone()),
            _ => None,
        })
        .collect()
}

fn request_sequences(frames: &[Frame]) -> Vec<Vec<ParentPrefix>> {
    let mut out = Vec::new();
    for frame in frames {
        match decode_frame(frame).expect("trame valide") {
            FrameBody::ParentsRequest(request) => out.push(request.prefixes().to_vec()),
            FrameBody::Composite(items) => {
                for item in items {
                    let FrameBody::ParentsRequest(request) = item else {
                        panic!("demande de parents attendue, obtenu {item:?}");
                    };
                    out.push(request.prefixes().to_vec());
                }
            }
            other => panic!("demande de parents attendue, obtenu {other:?}"),
        }
    }
    out
}

fn engine_with_links(configure: impl FnOnce(&mut EngineConfig), links: &[LinkId]) -> TestEngine {
    let mut config = EngineConfig::default();
    configure(&mut config);
    let mut engine = Engine::new(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
    );
    for &link in links {
        engine
            .handle(Event::LinkUp {
                link,
                now: UnixMillis(0),
            })
            .expect("LinkUp");
    }
    engine
}

fn neighbour_holding(ops: &[Operation], config: EngineConfig) -> TestEngine {
    let mut store = MemStore::new();
    for op in ops {
        let verified: VerifiedOp = open(sealed(op, REFERENCE_SEED)).expect("signature valide");
        store.insert(verified).expect("insertion");
    }
    let mut engine = Engine::new(
        store,
        signer([0x0a; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
    );
    for link in [FIRST, SECOND] {
        engine
            .handle(Event::LinkUp {
                link,
                now: UnixMillis(0),
            })
            .expect("LinkUp");
    }
    engine
}

fn observer<'a>(engine: &'a TestEngine, ops: &[Operation]) -> Observer<'a> {
    let mut names: Vec<EntityName> = Vec::new();
    for op in ops {
        if !names.contains(op.id()) {
            names.push(op.id().clone());
        }
    }
    Observer {
        keys: vec![signer(REFERENCE_SEED).public_key()],
        names,
        store: engine.store(),
    }
}

#[test]
fn a_flooding_neighbour_is_capped_at_one_frame_budget_of_answers_per_link_and_others_are_served() {
    let ops: Vec<Operation> = (0..5_u8)
        .map(|index| {
            state_op(
                STATE,
                REFERENCE_HLC + u64::from(index) + 1,
                Vec::new(),
                Priority::Routine,
                vec![index; 60],
            )
        })
        .collect();
    let mut neighbour = neighbour_holding(&ops, EngineConfig::default());

    let mut frames_to_first = Vec::new();
    for op in &ops[..4] {
        let output = deliver(&mut neighbour, FIRST, request_frame(&[op_id(op)]), NOW);
        assert!(output.ingestions.is_empty());
        frames_to_first.extend(sends_to(&output, FIRST));
    }
    let sent_bytes: usize = frames_to_first.iter().map(|frame| frame.bytes.len()).sum();
    assert!(sent_bytes > 0, "aucune réponse au voisin qui demande");
    assert!(
        sent_bytes <= 200,
        "{sent_bytes} o envoyés sur un lien pour un budget de trame de 200 o"
    );

    let output = deliver(
        &mut neighbour,
        SECOND,
        request_frame(&[op_id(&ops[4])]),
        NOW,
    );
    let frames_to_second = sends_to(&output, SECOND);
    assert!(!frames_to_second.is_empty(), "l'autre lien doit être servi");
    assert!(frames_to_second
        .iter()
        .all(|frame| frame.bytes.len() <= 200));

    let decode = |frames: &[Frame], engine: &TestEngine| -> Vec<OpId> {
        let observer = observer(engine, &ops);
        frames
            .iter()
            .flat_map(|frame| read_sent_all(frame, &observer))
            .map(|sent| op_id(sent.op()))
            .collect()
    };
    let mut served = decode(&frames_to_first, &neighbour);
    let mut turns = 0;
    while neighbour.next_deadline() == Some(NOW) {
        let output = tick(&mut neighbour, NOW);
        let frames = sends_to(&output, FIRST);
        assert!(frames.iter().all(|frame| frame.bytes.len() <= 200));
        served.extend(decode(&frames, &neighbour));
        turns += 1;
        assert!(turns < 8, "les réponses en attente ne se vident pas");
    }
    served.sort();
    let mut expected: Vec<OpId> = ops[..4].iter().map(op_id).collect();
    expected.sort();
    assert_eq!(served, expected);
    assert_eq!(decode(&frames_to_second, &neighbour), vec![op_id(&ops[4])]);
}

#[test]
fn a_flooding_link_never_exceeds_the_answers_capacity() {
    let ops: Vec<Operation> = (0..5_u8)
        .map(|index| {
            state_op(
                STATE,
                REFERENCE_HLC + u64::from(index) + 1,
                Vec::new(),
                Priority::Routine,
                vec![index; 60],
            )
        })
        .collect();
    let mut config = EngineConfig::default();
    config.parents_answer_capacity = NonZeroUsize::new(2).expect("capacité non nulle");
    let mut neighbour = neighbour_holding(&ops, config);
    let requests: Vec<Frame> = ops.iter().map(|op| request_frame(&[op_id(op)])).collect();
    let output = deliver(&mut neighbour, FIRST, composite(&requests), NOW);
    assert_eq!(neighbour.answers_dropped(), 3);

    let decode = |frames: &[Frame], engine: &TestEngine| -> Vec<OpId> {
        let observer = observer(engine, &ops);
        frames
            .iter()
            .flat_map(|frame| read_sent_all(frame, &observer))
            .map(|sent| op_id(sent.op()))
            .collect()
    };
    let mut served = decode(&sends_to(&output, FIRST), &neighbour);
    let mut turns = 0;
    while neighbour.next_deadline() == Some(NOW) {
        let output = tick(&mut neighbour, NOW);
        served.extend(decode(&sends_to(&output, FIRST), &neighbour));
        turns += 1;
        assert!(turns < 8, "les réponses retenues ne se vident pas");
    }
    assert_eq!(served, vec![op_id(&ops[0]), op_id(&ops[1])]);
}

#[test]
fn a_flash_operation_asks_its_missing_parent_in_flash() {
    let routine_parent = OpId([0xbb; 32]);
    let flash_parent = OpId([0xaa; 32]);
    let routine = state_op(
        STATE,
        REFERENCE_HLC + 1,
        vec![routine_parent],
        Priority::Routine,
        vec![1],
    );
    let flash = state_op(
        STATE,
        REFERENCE_HLC + 2,
        vec![flash_parent],
        Priority::Flash,
        vec![2],
    );
    let mut engine = engine_with_links(|_| {}, &[FIRST]);
    let output = deliver(
        &mut engine,
        FIRST,
        composite(&[form_0(&routine), form_0(&flash)]),
        NOW,
    );
    assert_eq!(output.ingestions.len(), 2);
    assert!(output
        .ingestions
        .iter()
        .all(|ingestion| matches!(ingestion, Ingestion::AwaitingParents { .. })));
    let requests = request_sequences(&sends_to(&output, FIRST));
    assert_eq!(
        requests,
        vec![vec![flash_parent.prefix()], vec![routine_parent.prefix()]],
        "la demande du parent de la Flash passe avant celle de la Routine"
    );
}

#[test]
fn a_compressed_flash_operation_asks_its_missing_parent_in_flash() {
    let routine_parent = OpId([0xbb; 32]);
    let flash_parent = OpId([0xaa; 32]);
    let routine = state_op(
        STATE,
        REFERENCE_HLC + 1,
        vec![routine_parent],
        Priority::Routine,
        vec![1],
    );
    let flash = state_op(
        STATE,
        REFERENCE_HLC + 2,
        vec![flash_parent],
        Priority::Flash,
        vec![2],
    );
    let mut engine = engine_with_links(|_| {}, &[FIRST]);
    let output = deliver(
        &mut engine,
        FIRST,
        composite(&[form_0(&routine), form_3(&flash)]),
        NOW,
    );
    assert_eq!(output.ingestions.len(), 2);
    assert!(matches!(
        output.ingestions.as_slice(),
        [
            Ingestion::AwaitingParents { .. },
            Ingestion::AwaitingReferences { .. }
        ]
    ));
    let requests = request_sequences(&sends_to(&output, FIRST));
    assert_eq!(
        requests,
        vec![vec![flash_parent.prefix()], vec![routine_parent.prefix()]],
        "la priorité de la forme compressée porte la demande du parent de la Flash"
    );
}

#[test]
fn a_neighbour_receives_three_unanswered_requests_before_failover_to_another_open_link() {
    let parent = OpId([0x11; 32]);
    let child = state_op(
        STATE,
        REFERENCE_HLC + 1,
        vec![parent],
        Priority::Routine,
        vec![1],
    );
    let mut engine = engine_with_links(|_| {}, &[FIRST, SECOND]);
    let output = deliver(&mut engine, FIRST, form_0(&child), NOW);
    let mut sends_to_first = sends_to(&output, FIRST).len();
    assert_eq!(
        request_sequences(&sends_to(&output, FIRST)),
        vec![vec![parent.prefix()]]
    );
    assert!(sends_to(&output, SECOND).is_empty());

    for attempt in 1..=2 {
        let due = engine.next_deadline().expect("échéance").0;
        let output = tick(&mut engine, UnixMillis(due));
        sends_to_first += sends_to(&output, FIRST).len();
        assert_eq!(
            request_sequences(&sends_to(&output, FIRST)),
            vec![vec![parent.prefix()]],
            "échec {attempt} : encore sur le premier voisin"
        );
        assert!(sends_to(&output, SECOND).is_empty());
    }
    assert_eq!(
        sends_to_first, 3,
        "le premier voisin reçoit trois envois sans réponse avant la bascule"
    );

    let due = engine.next_deadline().expect("échéance").0;
    let output = tick(&mut engine, UnixMillis(due));
    assert!(sends_to(&output, FIRST).is_empty());
    assert_eq!(
        request_sequences(&sends_to(&output, SECOND)),
        vec![vec![parent.prefix()]],
        "après trois échecs, la demande bascule vers l'autre voisin ouvert"
    );
}

#[test]
fn without_another_open_neighbour_the_request_stays_on_the_first() {
    let parent = OpId([0x11; 32]);
    let child = state_op(
        STATE,
        REFERENCE_HLC + 1,
        vec![parent],
        Priority::Routine,
        vec![1],
    );
    let mut engine = engine_with_links(|_| {}, &[FIRST]);
    deliver(&mut engine, FIRST, form_0(&child), NOW);
    for attempt in 1..=5 {
        let due = engine.next_deadline().expect("échéance").0;
        let output = tick(&mut engine, UnixMillis(due));
        assert_eq!(
            request_sequences(&sends_to(&output, FIRST)),
            vec![vec![parent.prefix()]],
            "relance {attempt} sur le premier voisin"
        );
    }
}

#[test]
fn without_any_open_link_no_retry_or_failure_is_counted_until_a_link_opens() {
    let parent = OpId([0x11; 32]);
    let child = state_op(
        STATE,
        REFERENCE_HLC + 1,
        vec![parent],
        Priority::Routine,
        vec![1],
    );
    let mut engine = engine_with_links(|config| config.parents_retry_limit = RetryLimit(1), &[]);
    let output = deliver(&mut engine, FIRST, form_0(&child), NOW);
    assert!(sends_to(&output, FIRST).is_empty());
    let due = engine.next_deadline().expect("échéance").0;
    let output = tick(&mut engine, UnixMillis(due));
    assert!(output.actions.is_empty());
    assert_eq!(engine.abandoned(), 0);
    engine
        .handle(Event::LinkUp {
            link: FIRST,
            now: UnixMillis(0),
        })
        .expect("LinkUp");
    let due = engine.next_deadline().expect("échéance").0;
    let output = tick(&mut engine, UnixMillis(due));
    assert_eq!(
        request_sequences(&sends_to(&output, FIRST)),
        vec![vec![parent.prefix()]],
        "aucune relance n'a été consommée sans lien ouvert"
    );
    assert_eq!(engine.abandoned(), 0);
}

#[test]
fn after_three_more_failures_on_the_other_neighbour_the_request_returns_to_the_first() {
    let parent = OpId([0x11; 32]);
    let child = state_op(
        STATE,
        REFERENCE_HLC + 1,
        vec![parent],
        Priority::Routine,
        vec![1],
    );
    let mut engine = engine_with_links(|_| {}, &[FIRST, SECOND]);
    deliver(&mut engine, FIRST, form_0(&child), NOW);
    for _ in 0..3 {
        let due = engine.next_deadline().expect("échéance").0;
        tick(&mut engine, UnixMillis(due));
    }
    for attempt in 1..=2 {
        let due = engine.next_deadline().expect("échéance").0;
        let output = tick(&mut engine, UnixMillis(due));
        assert_eq!(
            request_sequences(&sends_to(&output, SECOND)),
            vec![vec![parent.prefix()]],
            "échec {attempt} sur le second voisin"
        );
        assert!(sends_to(&output, FIRST).is_empty());
    }
    let due = engine.next_deadline().expect("échéance").0;
    let output = tick(&mut engine, UnixMillis(due));
    assert!(sends_to(&output, SECOND).is_empty());
    assert_eq!(
        request_sequences(&sends_to(&output, FIRST)),
        vec![vec![parent.prefix()]],
        "après trois échecs sur le second voisin, la demande revient au premier"
    );
}

#[test]
fn the_failover_threshold_is_configurable_and_a_closed_current_link_switches_once() {
    assert_eq!(
        EngineConfig::default().parents_failover_after,
        FailoverAfter(3)
    );
    assert_eq!(
        EngineConfig::class_0().parents_failover_after,
        FailoverAfter(3)
    );
    let parent = OpId([0x11; 32]);
    let child = state_op(
        STATE,
        REFERENCE_HLC + 1,
        vec![parent],
        Priority::Routine,
        vec![1],
    );
    let mut engine = engine_with_links(
        |config| config.parents_failover_after = FailoverAfter(1),
        &[FIRST, SECOND, THIRD],
    );
    deliver(&mut engine, FIRST, form_0(&child), NOW);
    engine
        .handle(Event::LinkDown { link: FIRST })
        .expect("LinkDown");
    let due = engine.next_deadline().expect("échéance").0;
    let output = tick(&mut engine, UnixMillis(due));
    assert_eq!(
        request_sequences(&sends_to(&output, SECOND)),
        vec![vec![parent.prefix()]],
        "le lien courant fermé bascule une seule fois vers le voisin suivant"
    );
    assert!(sends_to(&output, THIRD).is_empty());

    let mut engine = engine_with_links(
        |config| config.parents_failover_after = FailoverAfter(1),
        &[FIRST, SECOND],
    );
    deliver(&mut engine, FIRST, form_0(&child), NOW);
    let due = engine.next_deadline().expect("échéance").0;
    let output = tick(&mut engine, UnixMillis(due));
    assert!(sends_to(&output, FIRST).is_empty());
    assert_eq!(
        request_sequences(&sends_to(&output, SECOND)),
        vec![vec![parent.prefix()]],
        "seuil à un échec : la première relance bascule"
    );
}
