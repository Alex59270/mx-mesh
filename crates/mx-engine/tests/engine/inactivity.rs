use mx_ports::AllowAll;
use std::num::NonZeroUsize;

use mx_core::{Millis, OpId, Operation, Priority, Signature, UnixMillis};
use mx_crypto::{
    author_fingerprint, compress, compress_short, name_short_id, op_id, Ed25519Signer,
};
use mx_engine::{
    encode_compressed_frame, encode_envelope_frame, Engine, EngineConfig, Event, HostTime,
    Ingestion, LinkId, MissingData, Output, DEFAULT_ENTITY_INACTIVITY,
};
use mx_ports::{Frame, LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    host, name, obs_at, registry_enrolling, sealed, signer, state_at, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const LINK: LinkId = LinkId(7);
const ENTITY_A: &str = "/t1/c42/obs/track/a";
const ENTITY_B: &str = "/t1/c42/obs/track/b";
const ENTITY_C: &str = "/t1/c42/obs/track/c";
const STATE_A: &str = "/t1/c42/state/track/a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const INACTIVITY: u64 = 1_000;

fn engine_with(configure: impl FnOnce(&mut EngineConfig)) -> TestEngine {
    let mut config = EngineConfig::default();
    config.entity_inactivity = Millis(INACTIVITY);
    configure(&mut config);
    Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn obs(entity: &str, offset: u64) -> Operation {
    obs_at(
        REFERENCE_SEED,
        entity,
        REFERENCE_HLC + offset,
        vec![0x22; 16],
    )
}

fn full_frame(op: &Operation) -> Frame {
    let unit = compress(&sealed(op, REFERENCE_SEED)).expect("compressible");
    encode_compressed_frame(&unit, 200).expect("tient")
}

fn short_frame(op: &Operation) -> Frame {
    let unit = compress_short(&sealed(op, REFERENCE_SEED)).expect("compressible");
    encode_compressed_frame(&unit, 200).expect("tient")
}

fn form_0(op: &Operation) -> Frame {
    encode_envelope_frame(&sealed(op, REFERENCE_SEED), 200).expect("tient")
}

fn deliver(engine: &mut TestEngine, frame: Frame, at: u64) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LINK,
            frame,
            now: host(UnixMillis(at)),
        })
        .expect("réception")
}

fn write(engine: &mut TestEngine, entity: &str, at: u64) -> Output {
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority: Priority::Routine,
                payload: vec![1, 2, 3],
            },
            now: host(UnixMillis(at)),
        })
        .expect("écriture locale")
}

fn tick(engine: &mut TestEngine, at: u64) -> Output {
    engine
        .handle(Event::Tick {
            now: HostTime::new(UnixMillis(at), Millis(at)),
        })
        .expect("tic")
}

#[test]
fn the_default_entity_inactivity_is_five_minutes() {
    assert_eq!(DEFAULT_ENTITY_INACTIVITY, Millis(300_000));
    assert_eq!(
        EngineConfig::default().entity_inactivity,
        DEFAULT_ENTITY_INACTIVITY
    );
}

#[test]
fn a_received_entity_is_deactivated_on_the_first_tick_after_the_inactivity_duration() {
    let mut engine = engine_with(|_| {});
    let start = NOW.0;
    deliver(&mut engine, full_frame(&obs(ENTITY_A, 0)), start);
    assert_eq!(engine.deactivated(), 0);

    tick(&mut engine, start + INACTIVITY - 1);
    assert_eq!(engine.deactivated(), 0);

    tick(&mut engine, start + INACTIVITY);
    assert_eq!(engine.deactivated(), 1);

    tick(&mut engine, start + 2 * INACTIVITY);
    assert_eq!(engine.deactivated(), 1);
}

#[test]
fn a_local_write_entity_is_deactivated_on_the_first_tick_after_the_inactivity_duration() {
    let mut engine = engine_with(|_| {});
    let start = NOW.0;
    write(&mut engine, ENTITY_A, start);
    assert_eq!(engine.deactivated(), 0);

    tick(&mut engine, start + INACTIVITY - 1);
    assert_eq!(engine.deactivated(), 0);

    tick(&mut engine, start + INACTIVITY + 50);
    assert_eq!(engine.deactivated(), 1);
}

#[test]
fn a_received_or_written_op_before_the_deadline_pushes_back_deactivation() {
    let mut engine = engine_with(|_| {});
    let start = NOW.0;
    deliver(&mut engine, full_frame(&obs(ENTITY_A, 0)), start);
    deliver(&mut engine, full_frame(&obs(ENTITY_A, 1)), start + 600);

    tick(&mut engine, start + INACTIVITY);
    assert_eq!(engine.deactivated(), 0);

    write(&mut engine, ENTITY_A, start + 1_200);
    tick(&mut engine, start + 1_600);
    assert_eq!(engine.deactivated(), 0);

    tick(&mut engine, start + 1_200 + INACTIVITY - 1);
    assert_eq!(engine.deactivated(), 0);

    tick(&mut engine, start + 1_200 + INACTIVITY);
    assert_eq!(engine.deactivated(), 1);
}

#[test]
fn an_already_present_op_refreshes_activity_and_pushes_back_deactivation() {
    let mut engine = engine_with(|_| {});
    let start = NOW.0;
    let op = obs(ENTITY_A, 0);
    let first = deliver(&mut engine, full_frame(&op), start);
    assert_eq!(first.ingestions, vec![Ingestion::Inserted(op_id(&op))]);

    let duplicate = deliver(&mut engine, full_frame(&op), start + 600);
    assert_eq!(
        duplicate.ingestions,
        vec![Ingestion::AlreadyPresent(op_id(&op))]
    );

    tick(&mut engine, start + INACTIVITY);
    assert_eq!(engine.deactivated(), 0);

    tick(&mut engine, start + 600 + INACTIVITY);
    assert_eq!(engine.deactivated(), 1);
}

#[test]
fn an_op_arriving_after_deactivation_reactivates_the_entity() {
    let mut engine = engine_with(|_| {});
    let start = NOW.0;
    deliver(&mut engine, full_frame(&obs(ENTITY_A, 0)), start);
    tick(&mut engine, start + INACTIVITY);
    assert_eq!(engine.deactivated(), 1);

    deliver(&mut engine, full_frame(&obs(ENTITY_A, 1)), start + 1_500);
    tick(&mut engine, start + 1_500 + INACTIVITY - 1);
    assert_eq!(engine.deactivated(), 1);
    tick(&mut engine, start + 1_500 + INACTIVITY);
    assert_eq!(engine.deactivated(), 2);

    write(&mut engine, ENTITY_A, start + 3_000);
    tick(&mut engine, start + 3_000 + INACTIVITY);
    assert_eq!(engine.deactivated(), 3);
}

#[test]
fn deactivation_calls_name_dictionary_deactivate_and_evicts_inactive_before_older_active() {
    let mut engine = engine_with(|config| {
        config.name_dictionary_capacity = NonZeroUsize::new(2).expect("non nul");
    });
    let start = NOW.0;
    // B entre en premier dans le dictionnaire (stamp plus ancien) mais avec une date plus
    // récente ; A entre ensuite (stamp plus récent) avec une date plus ancienne.
    deliver(&mut engine, full_frame(&obs(ENTITY_B, 0)), start + 500);
    deliver(&mut engine, full_frame(&obs(ENTITY_A, 1)), start);

    // À start + INACTIVITY, seule A est inactive ; B reste active.
    tick(&mut engine, start + INACTIVITY);
    assert_eq!(engine.deactivated(), 1);

    // C fait déborder le dictionnaire : grâce à `NameDictionary::deactivate(&A)`, A (inactive,
    // pourtant plus récente en stamp) est évincée avant B (active, plus ancienne en stamp).
    deliver(
        &mut engine,
        full_frame(&obs(ENTITY_C, 2)),
        start + INACTIVITY,
    );

    let b_short = obs(ENTITY_B, 3);
    let b_out = deliver(&mut engine, short_frame(&b_short), start + INACTIVITY);
    assert_eq!(
        b_out.ingestions,
        vec![Ingestion::Inserted(op_id(&b_short))],
        "B active doit rester dans le dictionnaire"
    );

    let a_short = obs(ENTITY_A, 4);
    let a_out = deliver(&mut engine, short_frame(&a_short), start + INACTIVITY);
    assert!(
        matches!(
            a_out.ingestions.as_slice(),
            [Ingestion::AwaitingReferences {
                missing: MissingData { names, .. },
                ..
            }] if names == &[name_short_id(&name(ENTITY_A))]
        ),
        "A inactive doit avoir été évincée, obtenu {:?}",
        a_out.ingestions
    );
}

#[test]
fn an_entity_evicted_while_active_is_not_counted_as_deactivated_on_tick() {
    let mut engine = engine_with(|config| {
        config.name_dictionary_capacity = NonZeroUsize::MIN;
    });
    let start = NOW.0;
    deliver(&mut engine, full_frame(&obs(ENTITY_A, 0)), start);
    deliver(&mut engine, full_frame(&obs(ENTITY_B, 1)), start + 500);

    tick(&mut engine, start + INACTIVITY);
    assert_eq!(engine.deactivated(), 0);

    tick(&mut engine, start + 500 + INACTIVITY);
    assert_eq!(engine.deactivated(), 1);
}

#[test]
fn active_eviction_removes_the_oldest_learned_entity_and_keeps_capacity_entries() {
    let mut engine = engine_with(|config| {
        config.name_dictionary_capacity = NonZeroUsize::new(2).expect("non nul");
    });
    let start = NOW.0;
    deliver(&mut engine, full_frame(&obs(ENTITY_A, 0)), start);
    deliver(&mut engine, full_frame(&obs(ENTITY_B, 1)), start + 100);
    // Rafraîchit A : B devient la plus ancienne au sens du dernier apprentissage.
    deliver(&mut engine, full_frame(&obs(ENTITY_A, 2)), start + 200);
    // C fait déborder la capacité 2 : B est évincée, A et C restent suivies.
    deliver(&mut engine, full_frame(&obs(ENTITY_C, 3)), start + 300);

    tick(&mut engine, start + 100 + INACTIVITY);
    assert_eq!(engine.deactivated(), 0);

    tick(&mut engine, start + 200 + INACTIVITY);
    assert_eq!(engine.deactivated(), 1);

    tick(&mut engine, start + 300 + INACTIVITY);
    assert_eq!(engine.deactivated(), 2);
}

#[test]
fn filling_the_dictionary_to_exact_capacity_keeps_every_entity_tracked() {
    let mut engine = engine_with(|config| {
        config.name_dictionary_capacity = NonZeroUsize::new(2).expect("non nul");
    });
    let start = NOW.0;
    deliver(&mut engine, full_frame(&obs(ENTITY_A, 0)), start);
    deliver(&mut engine, full_frame(&obs(ENTITY_B, 1)), start + 100);

    tick(&mut engine, start + 100 + INACTIVITY);
    assert_eq!(engine.deactivated(), 2);
}

#[test]
fn a_refused_or_waiting_frame_does_not_push_back_deactivation() {
    let mut engine = engine_with(|_| {});
    let start = NOW.0;
    let root = state_at(REFERENCE_SEED, STATE_A, REFERENCE_HLC, Vec::new(), vec![1]);
    deliver(&mut engine, form_0(&root), start);

    let forged = mx_core::CompressedUnit::new(
        &state_at(
            REFERENCE_SEED,
            STATE_A,
            REFERENCE_HLC + 1,
            Vec::new(),
            vec![2],
        ),
        mx_core::NameRef::Full(name(STATE_A)),
        author_fingerprint(&signer(REFERENCE_SEED).public_key()),
        Signature([0x5a; 64]),
    );
    let refused = deliver(
        &mut engine,
        encode_compressed_frame(&forged, 200).expect("tient"),
        start + 600,
    );
    assert!(matches!(
        refused.ingestions.as_slice(),
        [Ingestion::Refused(_)]
    ));

    let waiting_op = state_at(
        REFERENCE_SEED,
        STATE_A,
        REFERENCE_HLC + 2,
        vec![OpId([0xaa; 32])],
        vec![3],
    );
    let waiting = deliver(&mut engine, form_0(&waiting_op), start + 700);
    assert!(matches!(
        waiting.ingestions.as_slice(),
        [Ingestion::AwaitingParents { .. }]
    ));

    tick(&mut engine, start + INACTIVITY);
    assert_eq!(engine.deactivated(), 1);
}

#[test]
fn next_deadline_does_not_include_entity_inactivity() {
    let mut engine = engine_with(|_| {});
    deliver(&mut engine, full_frame(&obs(ENTITY_A, 0)), NOW.0);
    assert_eq!(engine.next_deadline(), None);
}
