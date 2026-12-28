//! Compteurs du moteur (#392) : chaque test suit un échange connu et lit l'instantané.

use mx_core::{Millis, NodeId, OpId, Operation, ParentPrefix, Priority, UnixMillis};
use mx_crypto::{op_id, sign_custody_ack, Ed25519Signer};
use mx_custody::{GuardFactor, RetransmitConfig, RetransmitSeed, StaticPolicy};
use mx_engine::{
    decode_frame, encode_custody_ack_frame, encode_envelope_frame, Action, Engine, EngineConfig,
    Event, FrameBody, FrameBudget, Ingestion, LinkId, Output, Refusal,
};
use mx_metrics::{Category, Energy, LinkKey, RejectReason, Snapshot};
use mx_ports::{AllowAll, Frame, LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    host, name, obs_at, open_link, open_link_at, refilled_each_ms, registry_enrolling, sealed, set,
    signer, state_at, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const LOCAL: [u8; 32] = [0x09; 32];
const GUARDIAN: [u8; 32] = [0x11; 32];
const STRANGER: [u8; 32] = [0x77; 32];
const STATE: &str = "/t1/c42/state/track/7f3a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const DELAY: u64 = 100;
const LINK: LinkId = LinkId(1);

fn engine() -> TestEngine {
    engine_with(|_| {})
}

fn engine_with(configure: impl FnOnce(&mut EngineConfig)) -> TestEngine {
    let keys = [LOCAL, GUARDIAN, REFERENCE_SEED].map(|seed| signer(seed).public_key());
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.parents_retry_delay = Millis(DELAY);
    configure(&mut config);
    let policy = StaticPolicy::with_retransmit(
        signer(LOCAL).public_key(),
        [signer(GUARDIAN).public_key()],
        GuardFactor::new(1),
        RetransmitConfig::new(Millis(1_000), Millis(4_000), RetransmitSeed(7)),
    )
    .expect("politique de garde valide");
    Engine::with_access(
        MemStore::new(),
        signer(LOCAL),
        registry_enrolling(&keys),
        config,
        policy,
        AllowAll,
    )
}

fn snapshot(engine: &TestEngine) -> Snapshot {
    engine.metrics()
}

fn energy(engine: &TestEngine) -> Energy {
    snapshot(engine).energy()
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

fn tick(engine: &mut TestEngine, at: u64) -> Output {
    engine
        .handle(Event::Tick {
            now: host(UnixMillis(at)),
        })
        .expect("tic")
}

fn sent_len(output: &Output) -> u64 {
    output
        .actions
        .iter()
        .map(|action| match action {
            Action::Send { frame, .. } => frame.bytes.len() as u64,
            _ => 0,
        })
        .sum()
}

fn obs(offset: u64) -> Operation {
    obs_at(
        REFERENCE_SEED,
        &format!("/t1/c42/obs/track/t{offset}"),
        REFERENCE_HLC + offset,
        vec![0x22; 8],
    )
}

fn obs_frame(offset: u64) -> Frame {
    encode_envelope_frame(&sealed(&obs(offset), REFERENCE_SEED), 400).expect("tient")
}

fn state(offset: u64, parents: Vec<OpId>) -> Operation {
    state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + offset,
        parents,
        vec![offset.to_le_bytes()[0]],
    )
}

#[test]
fn the_link_up_fingerprint_is_counted_where_it_leaves() {
    let mut engine = engine();
    let output = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let snapshot = snapshot(&engine);
    assert_eq!(snapshot.energy().bytes_tx, sent_len(&output));
    assert_eq!(snapshot.energy().frames_tx, 1);
    let link = snapshot.link(LinkKey(1)).expect("lien ouvert");
    assert_eq!(
        link.bytes(Category::RegistryFingerprint),
        sent_len(&output) - 1
    );
    assert_eq!(link.bytes(Category::Framing), 1);
}

#[test]
fn a_local_obs_costs_one_signature_no_verification_and_its_bytes_at_the_send() {
    let mut engine = engine();
    open_link(&mut engine, LINK);
    let before = snapshot(&engine);
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name("/t1/c42/obs/track/7f3a"),
                priority: Priority::Routine,
                payload: vec![1; 16],
            },
            now: host(NOW),
        })
        .expect("écriture");
    let output = tick(&mut engine, NOW.0);
    let after = snapshot(&engine);
    assert!(sent_len(&output) > 0);
    assert_eq!(
        after.energy().bytes_tx - before.energy().bytes_tx,
        sent_len(&output)
    );
    assert_eq!(after.energy().ed25519_signs, 1);
    assert_eq!(after.energy().verify_strict, 0);
    let obs_bytes = after.node().bytes(Category::Obs) - before.node().bytes(Category::Obs);
    assert!(obs_bytes > 16);
    assert_eq!(after.node().bytes(Category::State), 0);
}

#[test]
fn verifications_count_what_was_really_done() {
    let mut engine = engine();
    open_link(&mut engine, LINK);
    let frame = obs_frame(1);

    receive(&mut engine, LINK, frame.clone());
    assert_eq!(energy(&engine).verify_strict, 1);

    let duplicate = receive(&mut engine, LINK, frame);
    assert!(matches!(
        duplicate.ingestions.as_slice(),
        [Ingestion::AlreadyPresent(_)]
    ));
    assert_eq!(energy(&engine).verify_strict, 2, "le doublon est vérifié");

    let mut forged = sealed(&obs(2), REFERENCE_SEED);
    if let mx_core::Envelope::Unit { signature, .. } = &mut forged {
        signature.0[0] ^= 1;
    }
    let forged = encode_envelope_frame(&forged, 400).expect("tient");
    let output = receive(&mut engine, LINK, forged);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::Unverified(_))]
    ));
    assert_eq!(energy(&engine).verify_strict, 3);
    assert_eq!(snapshot(&engine).rejected(RejectReason::Signature), 1);

    let garbage = Frame {
        bytes: vec![0xff, 1],
    };
    receive(&mut engine, LINK, garbage);
    assert_eq!(energy(&engine).verify_strict, 3, "rejet avant vérification");
    assert_eq!(snapshot(&engine).rejected(RejectReason::Frame), 1);

    let unknown = state_at(STRANGER, STATE, REFERENCE_HLC + 9, Vec::new(), vec![1]);
    let unit = mx_crypto::compress(&sealed(&unknown, STRANGER)).expect("compressible");
    let unit = mx_engine::encode_compressed_frame(&unit, 400).expect("tient");
    let output = receive(&mut engine, LINK, unit);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::AwaitingReferences { .. }]
    ));
    assert_eq!(
        energy(&engine).verify_strict,
        3,
        "auteur inconnu : rien à vérifier"
    );
    assert_eq!(snapshot(&engine).levels().awaiting_references, 1);
}

#[test]
fn a_custody_ack_is_verified_once_per_authorized_guardian_and_not_for_a_stranger() {
    let mut engine = engine();
    let ack = |seed: [u8; 32]| {
        let ack = sign_custody_ack(
            mx_core::Hlc::from_raw(REFERENCE_HLC),
            vec![ParentPrefix([1; 16])],
            &signer(seed),
        )
        .expect("accusé");
        encode_custody_ack_frame(&ack, 400).expect("tient")
    };
    receive(&mut engine, LINK, ack(GUARDIAN));
    assert_eq!(energy(&engine).verify_strict, 1);
    receive(&mut engine, LINK, ack(STRANGER));
    assert_eq!(energy(&engine).verify_strict, 1, "gardien non autorisé");
}

#[test]
fn a_guardian_signs_its_ack_and_sends_it_in_its_own_category() {
    let mut guardian = {
        let keys = [LOCAL, GUARDIAN, REFERENCE_SEED].map(|seed| signer(seed).public_key());
        Engine::with_access(
            MemStore::new(),
            signer(GUARDIAN),
            registry_enrolling(&keys),
            EngineConfig::default(),
            StaticPolicy::with_factor(
                signer(LOCAL).public_key(),
                [signer(GUARDIAN).public_key()],
                GuardFactor::new(1),
            )
            .expect("politique"),
            AllowAll,
        )
    };
    open_link_at(
        &mut guardian,
        LINK,
        NodeId(signer(LOCAL).public_key().0),
        NOW,
    );
    let written = state_at(LOCAL, STATE, REFERENCE_HLC, Vec::new(), vec![1]);
    let frame = encode_envelope_frame(&sealed(&written, LOCAL), 400).expect("tient");
    guardian
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(signer(LOCAL).public_key().0),
            frame,
            now: host(NOW),
        })
        .expect("réception");
    let output = tick(&mut guardian, NOW.0 + 1_000);
    let snapshot = guardian.metrics();
    assert_eq!(snapshot.energy().ed25519_signs, 1);
    assert_eq!(snapshot.node().items(Category::CustodyAck), 1);
    assert!(snapshot.node().bytes(Category::CustodyAck) > 0);
    assert!(sent_len(&output) > 0);
}

#[test]
fn custody_reemissions_and_parent_retries_are_counted_apart() {
    let mut engine = engine();
    open_link_at(
        &mut engine,
        LINK,
        NodeId(signer(GUARDIAN).public_key().0),
        NOW,
    );
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE),
                priority: Priority::Routine,
                payload: set(&[1]),
            },
            now: host(NOW),
        })
        .expect("écriture");
    tick(&mut engine, NOW.0);
    assert_eq!(snapshot(&engine).custody_retransmits(), 0);
    tick(&mut engine, NOW.0 + 2_000);
    assert_eq!(snapshot(&engine).custody_retransmits(), 1);
    assert_eq!(snapshot(&engine).parent_retries(), 0);

    let parent = state(1, Vec::new());
    let child = state(2, vec![op_id(&parent)]);
    let child_frame = encode_envelope_frame(&sealed(&child, REFERENCE_SEED), 400).expect("tient");
    let waiting = receive(&mut engine, LINK, child_frame);
    assert!(matches!(
        waiting.ingestions.as_slice(),
        [Ingestion::AwaitingParents { .. }]
    ));
    assert_eq!(snapshot(&engine).levels().awaiting_parents, 1);
    let mut requests = 0;
    for step in 1..=3 {
        let output = tick(&mut engine, NOW.0 + 2_000 + step * DELAY * 4);
        requests += output
            .actions
            .iter()
            .filter(|action| {
                matches!(action, Action::Send { frame, .. }
                    if matches!(decode_frame(frame), Ok(FrameBody::ParentsRequest(_))))
            })
            .count() as u64;
    }
    assert!(requests > 0);
    assert_eq!(snapshot(&engine).parent_retries(), requests);
}

#[test]
fn closing_a_link_drops_its_counters_and_keeps_the_node_totals() {
    let mut engine = engine();
    open_link(&mut engine, LINK);
    let bytes = energy(&engine).bytes_tx;
    assert!(bytes > 0);
    assert!(snapshot(&engine).link(LinkKey(1)).is_some());
    engine
        .handle(Event::LinkDown { link: LINK })
        .expect("LinkDown");
    assert!(snapshot(&engine).link(LinkKey(1)).is_none());
    assert_eq!(energy(&engine).bytes_tx, bytes);
}

#[test]
fn hostile_neighbours_on_unopened_links_do_not_grow_the_per_link_state() {
    let mut engine = engine();
    open_link(&mut engine, LINK);
    for link in 100..400 {
        receive(&mut engine, LinkId(link), obs_frame(u64::from(link)));
        engine
            .handle(Event::FrameReceived {
                from: LinkId(link),
                peer: NodeId([1; 32]),
                frame: Frame { bytes: vec![0xff] },
                now: host(NOW),
            })
            .expect("réception");
    }
    assert_eq!(snapshot(&engine).links().len(), 1);
    assert_eq!(snapshot(&engine).rejected(RejectReason::Frame), 300);
}

#[test]
fn a_write_that_merges_heads_signs_the_merge_operations_too() {
    let mut engine = engine();
    open_link(&mut engine, LINK);
    for offset in 1..=4 {
        let root = state_at(
            REFERENCE_SEED,
            STATE,
            REFERENCE_HLC + offset,
            Vec::new(),
            vec![offset.to_le_bytes()[0]],
        );
        let frame = encode_envelope_frame(&sealed(&root, REFERENCE_SEED), 400).expect("tient");
        let output = receive(&mut engine, LINK, frame);
        assert!(matches!(
            output.ingestions.as_slice(),
            [Ingestion::Inserted(_)]
        ));
    }
    assert_eq!(energy(&engine).ed25519_signs, 0);
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(STATE),
                priority: Priority::Routine,
                payload: set(&[9]),
            },
            now: host(NOW),
        })
        .expect("écriture");
    assert_eq!(
        energy(&engine).ed25519_signs,
        2,
        "une fusion puis l'écriture"
    );
}

#[test]
fn waiting_levels_count_every_parked_operation_and_deferred_frame() {
    let mut engine = engine();
    open_link(&mut engine, LINK);
    let parent = state(1, Vec::new());
    for offset in [2, 3] {
        let child = state(offset, vec![op_id(&parent)]);
        let frame = encode_envelope_frame(&sealed(&child, REFERENCE_SEED), 400).expect("tient");
        receive(&mut engine, LINK, frame);
    }
    assert_eq!(snapshot(&engine).levels().awaiting_parents, 2);

    let mut limited = engine_with(|config| {
        config.admission.verif_budget = refilled_each_ms(1);
    });
    open_link(&mut limited, LINK);
    for offset in 1..=3 {
        receive(&mut limited, LINK, obs_frame(offset));
    }
    assert_eq!(snapshot(&limited).levels().deferred_frames, 2);
}
