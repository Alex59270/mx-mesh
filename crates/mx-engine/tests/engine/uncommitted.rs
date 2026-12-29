//! Ce que le moteur dit attendre la validation du journal ([`Engine::uncommitted`]).

use std::cell::Cell;
use std::rc::Rc;

use mx_core::{Hlc, Operation, Priority, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, encode_envelope_frame, Action, Engine, EngineConfig, Event, FrameBody, LinkId,
    Output, Uncommitted,
};
use mx_ports::{AllowAll, LocalWrite, Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    host, name, open_link, registry_enrolling, sealed, set, signer, verified, FlakyStore,
    REFERENCE_HLC, REFERENCE_SEED,
};

const OBS: &str = "/t1/c42/obs/track/a";
const STATE: &str = "/t1/c42/state/track/a";
const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn engine_on<S: Store>(store: S) -> Engine<S, Ed25519Signer, AllowAll> {
    Engine::with_access(
        store,
        signer(RECEIVER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn operation(entity: &str, priority: Priority, rank: u64, payload: Vec<u8>) -> Operation {
    Operation::new(
        name(entity),
        Vec::new(),
        Hlc::from_raw(REFERENCE_HLC + rank),
        signer(REFERENCE_SEED).public_key(),
        priority,
        payload,
    )
    .expect("opération")
}

fn receive<S: Store>(engine: &mut Engine<S, Ed25519Signer, AllowAll>, op: &Operation) -> Output {
    let frame = encode_envelope_frame(&sealed(op, REFERENCE_SEED), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

fn write<S: Store>(
    engine: &mut Engine<S, Ed25519Signer, AllowAll>,
    entity: &str,
    priority: Priority,
    payload: Vec<u8>,
) {
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority,
                payload,
            },
            now: host(NOW),
        })
        .expect("écriture");
}

fn cases() -> [(&'static str, Priority, Vec<u8>, Uncommitted); 4] {
    [
        (OBS, Priority::Routine, vec![1], Uncommitted::Obs),
        (OBS, Priority::Immediate, vec![1], Uncommitted::Obs),
        (OBS, Priority::Flash, vec![1], Uncommitted::FlashObs),
        (STATE, Priority::Routine, set(b"v"), Uncommitted::State),
    ]
}

#[test]
fn what_a_local_write_leaves_uncommitted_follows_its_class_and_priority() {
    for (entity, priority, payload, expected) in cases() {
        let mut engine = engine_on(MemStore::new());
        assert_eq!(engine.uncommitted(), Uncommitted::Nothing);
        write(&mut engine, entity, priority, payload);
        assert_eq!(engine.uncommitted(), expected, "{entity} {priority:?}");
        engine.commit().expect("validation");
        assert_eq!(engine.uncommitted(), Uncommitted::Nothing);
    }
}

#[test]
fn what_a_received_operation_leaves_uncommitted_follows_its_class_and_priority() {
    for (entity, priority, payload, expected) in cases() {
        let mut engine = engine_on(MemStore::new());
        let op = operation(entity, priority, 1, payload);
        receive(&mut engine, &op);
        assert_eq!(engine.uncommitted(), expected, "{entity} {priority:?}");
        engine.commit().expect("validation");
        // Reçue une seconde fois, elle n'écrit rien.
        receive(&mut engine, &op);
        assert_eq!(engine.uncommitted(), Uncommitted::Nothing);
    }
}

/// Une `obs`, une `obs` `Flash` puis un `state` : de la moins pressée à la plus pressée.
fn rising_urgency() -> [Operation; 3] {
    [
        operation(OBS, Priority::Routine, 1, vec![1]),
        operation("/t1/c42/obs/track/b", Priority::Flash, 2, vec![1]),
        operation(STATE, Priority::Routine, 3, set(b"v")),
    ]
}

#[test]
fn a_more_urgent_change_raises_what_is_left_uncommitted() {
    let ops = rising_urgency();
    let mut engine = engine_on(MemStore::new());
    for (op, expected) in
        ops.iter()
            .zip([Uncommitted::Obs, Uncommitted::FlashObs, Uncommitted::State])
    {
        receive(&mut engine, op);
        assert_eq!(engine.uncommitted(), expected);
    }
}

#[test]
fn a_less_urgent_change_does_not_lower_what_is_left_uncommitted() {
    let ops = rising_urgency();
    let mut engine = engine_on(MemStore::new());
    for op in ops.iter().rev() {
        receive(&mut engine, op);
        assert_eq!(engine.uncommitted(), Uncommitted::State);
    }
}

/// Une `obs` que le journal écarte, plus ancienne que celle qu'il tient, ne laisse rien à valider.
#[test]
fn an_obs_the_journal_discards_leaves_nothing_to_commit() {
    let mut store = MemStore::new();
    let ahead = operation(OBS, Priority::Routine, 1 << 40, vec![1]);
    store
        .insert(verified(&ahead, REFERENCE_SEED))
        .expect("insertion");
    let mut engine = engine_on(store);
    write(&mut engine, OBS, Priority::Flash, vec![2]);
    assert_eq!(engine.uncommitted(), Uncommitted::Nothing);
}

/// Un accusé de garde ne sort qu'avec le `state` qu'il accuse, encore à valider : un hôte qui
/// valide avant d'envoyer n'accuse rien qui puisse être perdu.
#[test]
fn a_custody_ack_leaves_with_its_state_still_to_commit() {
    let own = signer(RECEIVER_SEED).public_key();
    let policy = mx_custody::StaticPolicy::with_factor(
        own,
        [own, signer(REFERENCE_SEED).public_key()],
        mx_custody::GuardFactor::new(1),
    )
    .expect("politique");
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        EngineConfig::default(),
        policy,
        AllowAll,
    );
    open_link(&mut engine, LinkId(7));
    let frame = encode_envelope_frame(
        &sealed(
            &operation(STATE, Priority::Flash, 1, set(b"v")),
            REFERENCE_SEED,
        ),
        400,
    )
    .expect("tient");
    let output = engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame,
            now: host(NOW),
        })
        .expect("réception");

    let acknowledged = output.actions.iter().any(|action| {
        matches!(action, Action::Send { frame, .. }
            if matches!(decode_frame(frame), Ok(FrameBody::CustodyAck(_))))
    });
    assert!(acknowledged, "{:?}", output.actions);
    assert_eq!(engine.uncommitted(), Uncommitted::State);
}

#[test]
fn a_commit_that_fails_leaves_the_changes_uncommitted() {
    let fail = Rc::new(Cell::new(false));
    let mut engine = engine_on(FlakyStore::new(Rc::clone(&fail)));
    write(&mut engine, STATE, Priority::Routine, set(b"v"));
    fail.set(true);
    assert!(engine.commit().is_err());
    assert_eq!(engine.uncommitted(), Uncommitted::State);
}
