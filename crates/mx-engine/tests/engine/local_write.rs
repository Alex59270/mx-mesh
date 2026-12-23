use mx_core::{DataClass, Hlc, HlcError, Priority, UnixMillis};
use mx_engine::{Action, Engine, EngineError, Event, FrameBudget, FrameError, Ingestion, LinkId};
use mx_ports::AllowAll;
use mx_ports::{EntityUpdate, LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::hex::block;
use crate::support::{
    name, open_link, read_sent, registry_enrolling, signer, stored, Observer, Sent, REFERENCE_NAME,
    REFERENCE_SEED,
};

const NOW: UnixMillis = UnixMillis(1_767_225_600_000);

fn engine() -> Engine<MemStore, mx_crypto::Ed25519Signer, AllowAll> {
    Engine::with_access(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[]),
        crate::support::quiet_config(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn obs_write(payload: Vec<u8>) -> LocalWrite {
    LocalWrite {
        entity: name(REFERENCE_NAME),
        priority: Priority::Routine,
        payload,
    }
}

fn write(
    engine: &mut Engine<MemStore, mx_crypto::Ed25519Signer, AllowAll>,
    now: UnixMillis,
) -> Result<mx_engine::Output, EngineError> {
    let mut output = engine.handle(Event::LocalWrite {
        write: obs_write(vec![0x22; 32]),
        now,
    })?;
    let tick = engine.handle(Event::Tick {
        now,
        monotonic: mx_core::Millis(now.0),
    })?;
    output.actions.extend(tick.actions);
    output.ingestions.extend(tick.ingestions);
    Ok(output)
}

fn link_up(engine: &mut Engine<MemStore, mx_crypto::Ed25519Signer, AllowAll>, link: u32) {
    open_link(engine, LinkId(link));
}

#[test]
fn a_local_obs_write_publishes_then_sends_the_compressed_frame_with_the_full_name_on_each_active_link(
) {
    let mut engine = engine();
    link_up(&mut engine, 2);
    link_up(&mut engine, 1);
    let output = write(&mut engine, NOW).expect("écriture");
    let [Action::Publish(update), Action::Send { to: first, frame }, Action::Send {
        to: second,
        frame: again,
    }] = output.actions.as_slice()
    else {
        panic!(
            "Publish puis deux Send attendus, obtenu {:?}",
            output.actions
        );
    };
    assert_eq!(
        update,
        &EntityUpdate {
            entity: name(REFERENCE_NAME),
            hlc: Hlc::from_raw(0x019b_76da_a800_0000),
            value: vec![0x22; 32],
        }
    );
    assert_eq!((*first, *second), (LinkId(1), LinkId(2)));
    assert_eq!(frame, again);
    let observer = Observer {
        keys: vec![signer(REFERENCE_SEED).public_key()],
        names: Vec::new(),
        store: engine.store(),
    };
    let sent = read_sent(frame, &observer);
    assert!(matches!(sent, Sent::CompressedFull(_)));
    assert_eq!(
        mx_crypto::op_id(sent.op()),
        mx_core::OpId(block("obs-op-id").try_into().expect("32 octets"))
    );
}

#[test]
fn a_local_write_reports_the_inserted_op_id_and_stores_the_op() {
    let mut engine = engine();
    let output = write(&mut engine, NOW).expect("écriture");
    let id = mx_core::OpId(block("obs-op-id").try_into().expect("32 octets"));
    assert_eq!(output.ingestions, vec![Ingestion::Inserted(id)]);
    assert_eq!(stored(engine.store()), 1);
    assert!(mx_ports::Store::get(engine.store(), &id)
        .expect("lecture")
        .is_some());
}

#[test]
fn a_local_write_without_active_link_only_publishes() {
    let mut engine = engine();
    let output = write(&mut engine, NOW).expect("écriture");
    assert!(matches!(output.actions.as_slice(), [Action::Publish(_)]));
}

#[test]
fn a_link_that_went_down_receives_nothing_and_a_link_that_went_up_again_does() {
    let mut engine = engine();
    link_up(&mut engine, 1);
    engine
        .handle(Event::LinkDown { link: LinkId(1) })
        .expect("LinkDown");
    let output = write(&mut engine, NOW).expect("écriture");
    assert!(matches!(output.actions.as_slice(), [Action::Publish(_)]));
    link_up(&mut engine, 1);
    let output = write(&mut engine, NOW).expect("écriture");
    assert!(matches!(
        output.actions.as_slice(),
        [Action::Publish(_), Action::Send { to: LinkId(1), .. }]
    ));
}

#[test]
fn successive_local_writes_get_strictly_increasing_hlcs_even_at_the_same_instant() {
    let mut engine = engine();
    let first = write(&mut engine, NOW).expect("première");
    let second = write(&mut engine, NOW).expect("seconde");
    let hlc = |output: &mx_engine::Output| match output.actions.as_slice() {
        [Action::Publish(update)] => update.hlc,
        other => panic!("un Publish attendu, obtenu {other:?}"),
    };
    assert_eq!(hlc(&first), Hlc::from_raw(0x019b_76da_a800_0000));
    assert_eq!(hlc(&second), Hlc::from_raw(0x019b_76da_a800_0001));
}

#[test]
fn an_order_write_is_refused() {
    let mut engine = engine();
    let result = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: name("/t1/c42/order/track/7f3a"),
            priority: Priority::Routine,
            payload: Vec::new(),
        },
        now: NOW,
    });
    assert_eq!(result, Err(EngineError::UnsupportedClass(DataClass::Order)));
}

#[test]
fn a_physical_time_out_of_range_fails_without_consuming_the_clock() {
    let mut engine = engine();
    let result = write(&mut engine, UnixMillis(u64::MAX));
    assert_eq!(
        result,
        Err(EngineError::Clock(HlcError::PhysicalTimeOutOfRange(
            UnixMillis(u64::MAX)
        )))
    );
    let output = write(&mut engine, NOW).expect("écriture");
    assert!(matches!(
        output.actions.as_slice(),
        [Action::Publish(update)] if update.hlc == Hlc::from_raw(0x019b_76da_a800_0000)
    ));
}

#[test]
fn a_tick_with_an_empty_queue_has_no_effect() {
    let mut engine = engine();
    link_up(&mut engine, 1);
    let output = engine
        .handle(Event::Tick {
            now: NOW,
            monotonic: mx_core::Millis(NOW.0),
        })
        .expect("Tick");
    assert!(output.actions.is_empty());
    assert!(output.ingestions.is_empty());
}

#[test]
fn a_frame_beyond_the_frame_budget_is_refused_before_anything_is_stored() {
    let compressed = mx_crypto::compress(&crate::support::sealed(
        &crate::support::reference_obs(),
        REFERENCE_SEED,
    ))
    .expect("compressible");
    let short = mx_crypto::compress_short(&crate::support::sealed(
        &crate::support::reference_obs(),
        REFERENCE_SEED,
    ))
    .expect("compressible");
    let len = compressed.encode().len() + 1;
    let narrowest = short.encode().len() + 1;
    assert!(narrowest < len);
    let mut config = crate::support::quiet_config();
    config.frame_budget = FrameBudget(narrowest - 1);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let result = write(&mut engine, NOW);
    assert_eq!(
        result,
        Err(EngineError::Frame(FrameError::TooLarge {
            len,
            budget: narrowest - 1
        }))
    );
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn the_default_frame_budget_is_two_hundred_bytes() {
    assert_eq!(
        crate::support::quiet_config().frame_budget,
        FrameBudget(200)
    );
}

#[test]
fn local_write_does_not_self_verify_ed25519_signature() {
    struct StubSigner(mx_core::PublicKey);
    impl Signer for StubSigner {
        fn public_key(&self) -> mx_core::PublicKey {
            self.0
        }
        fn sign(&self, _message: &[u8]) -> mx_core::Signature {
            mx_core::Signature([0x42; 64])
        }
    }

    let key = signer(REFERENCE_SEED).public_key();
    let mut engine = Engine::with_access(
        MemStore::new(),
        StubSigner(key),
        registry_enrolling(&[]),
        crate::support::quiet_config(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let output = engine
        .handle(Event::LocalWrite {
            write: obs_write(vec![0x22; 32]),
            now: NOW,
        })
        .expect("LocalWrite ne doit pas revérifier localement sa propre signature Ed25519");
    assert_eq!(output.ingestions.len(), 1);
    assert!(matches!(output.ingestions[0], Ingestion::Inserted(_)));
}
