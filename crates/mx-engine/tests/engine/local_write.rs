use mx_core::{DataClass, Hlc, HlcError, Priority, UnixMillis};
use mx_engine::{
    Action, Engine, EngineConfig, EngineError, Event, FrameBudget, FrameError, Ingestion, LinkId,
};
use mx_ports::AllowAll;
use mx_ports::{EntityUpdate, LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::hex::block;
use crate::support::{
    host, name, open_link, read_sent, registry_enrolling, signer, stored, Observer, Sent,
    REFERENCE_NAME, REFERENCE_SEED,
};

const NOW: UnixMillis = UnixMillis(1_767_225_600_000);

fn engine() -> Engine<MemStore, mx_crypto::Ed25519Signer, AllowAll> {
    Engine::with_access(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[]),
        EngineConfig::default(),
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
        now: host(now),
    })?;
    let tick = engine.handle(Event::Tick { now: host(now) })?;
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
        now: host(NOW),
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
    engine.confirm_wall_clock(host(NOW));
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
    let output = engine.handle(Event::Tick { now: host(NOW) }).expect("Tick");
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
    let mut config = EngineConfig::default();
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
    assert_eq!(EngineConfig::default().frame_budget, FrameBudget(200));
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
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let output = engine
        .handle(Event::LocalWrite {
            write: obs_write(vec![0x22; 32]),
            now: host(NOW),
        })
        .expect("LocalWrite ne doit pas revérifier localement sa propre signature Ed25519");
    assert_eq!(output.ingestions.len(), 1);
    assert!(matches!(output.ingestions[0], Ingestion::Inserted(_)));
}

#[test]
fn a_flash_local_write_sends_immediately_without_tick() {
    let mut engine = engine();
    link_up(&mut engine, 1);
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(REFERENCE_NAME),
                priority: Priority::Flash,
                payload: vec![0x11; 16],
            },
            now: host(NOW),
        })
        .expect("écriture Flash");
    assert!(
        output
            .actions
            .iter()
            .any(|action| matches!(action, Action::Send { to: LinkId(1), .. })),
        "Flash doit émettre Action::Send dans la même sortie sans Tick : {:?}",
        output.actions
    );
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn an_immediate_local_write_sends_immediately_without_tick() {
    let mut engine = engine();
    link_up(&mut engine, 1);
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(REFERENCE_NAME),
                priority: Priority::Immediate,
                payload: vec![0x22; 16],
            },
            now: host(NOW),
        })
        .expect("écriture Immediate");
    assert!(
        output
            .actions
            .iter()
            .any(|action| matches!(action, Action::Send { to: LinkId(1), .. })),
        "Immediate doit émettre Action::Send dans la même sortie sans Tick : {:?}",
        output.actions
    );
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn a_routine_local_write_arms_next_deadline_and_coalesces_two_obs_at_tick() {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    link_up(&mut engine, 1);

    let first = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name("/t1/c42/obs/track/aaaa"),
                priority: Priority::Routine,
                payload: vec![0x01; 16],
            },
            now: host(NOW),
        })
        .expect("première écriture Routine");
    assert!(
        !first
            .actions
            .iter()
            .any(|action| matches!(action, Action::Send { .. })),
        "Routine ne doit pas émettre immédiatement : {:?}",
        first.actions
    );
    assert_eq!(
        engine.next_deadline(),
        Some(UnixMillis(NOW.0 + 100)),
        "Routine doit armer next_deadline à now + 100 ms"
    );

    let second = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name("/t1/c42/obs/track/bbbb"),
                priority: Priority::Routine,
                payload: vec![0x02; 16],
            },
            now: host(UnixMillis(NOW.0 + 40)),
        })
        .expect("seconde écriture Routine");
    assert!(
        !second
            .actions
            .iter()
            .any(|action| matches!(action, Action::Send { .. })),
        "seconde Routine ne doit pas émettre immédiatement"
    );
    assert_eq!(
        engine.next_deadline(),
        Some(UnixMillis(NOW.0 + 100)),
        "la seconde écriture dans la fenêtre ne doit pas repousser l'échéance initiale"
    );

    let tick = engine
        .handle(Event::Tick {
            now: host(UnixMillis(NOW.0 + 100)),
        })
        .expect("Tick");
    let frames: Vec<_> = tick
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send {
                to: LinkId(1),
                frame,
            } => Some(frame),
            _ => None,
        })
        .collect();
    assert_eq!(
        frames.len(),
        1,
        "les deux obs Routine dans la fenêtre doivent partir en une seule trame composite"
    );
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn routine_flush_delay_defaults_to_100ms_and_supports_zero_or_custom_values() {
    assert_eq!(
        EngineConfig::default().routine_flush_delay,
        mx_core::Millis(100)
    );
    assert_eq!(
        EngineConfig::class_0().routine_flush_delay,
        mx_core::Millis(100)
    );

    for delay in [0_u64, 250] {
        let mut config = EngineConfig::default();
        config.routine_flush_delay = mx_core::Millis(delay);
        let mut engine = Engine::with_access(
            MemStore::new(),
            signer(REFERENCE_SEED),
            registry_enrolling(&[]),
            config,
            mx_custody::StaticPolicy::unsecured(),
            AllowAll,
        );
        link_up(&mut engine, 1);
        let output = engine
            .handle(Event::LocalWrite {
                write: obs_write(vec![0x33; 16]),
                now: host(NOW),
            })
            .expect("écriture Routine");
        assert!(!output
            .actions
            .iter()
            .any(|action| matches!(action, Action::Send { .. })));
        assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + delay)));
    }
}

#[test]
fn a_routine_write_without_open_link_or_only_bootstrapping_link_does_not_arm_routine_deadline() {
    let mut engine = engine();
    engine
        .handle(Event::LocalWrite {
            write: obs_write(vec![0x44; 16]),
            now: host(NOW),
        })
        .expect("écriture sans lien");
    assert_eq!(engine.next_deadline(), None);

    // Lien en amorçage `_mx` (pas encore d'empreinte reçue) : pas d'échéance Routine.
    engine
        .handle(Event::LinkUp {
            link: LinkId(1),
            now: host(NOW),
        })
        .expect("LinkUp");
    engine.handle(Event::Tick { now: host(NOW) }).expect("Tick");
    let before = engine.next_deadline();
    assert_eq!(before, Some(UnixMillis(NOW.0 + 1_000)));
    engine
        .handle(Event::LocalWrite {
            write: obs_write(vec![0x55; 16]),
            now: host(NOW),
        })
        .expect("écriture pendant amorçage");
    assert_eq!(engine.next_deadline(), before);
}

#[test]
fn link_down_and_flash_clear_an_armed_routine_flush_deadline() {
    let mut engine = engine();
    link_up(&mut engine, 1);
    engine
        .handle(Event::LocalWrite {
            write: obs_write(vec![0x66; 16]),
            now: host(NOW),
        })
        .expect("Routine");
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 100)));
    engine
        .handle(Event::LinkDown { link: LinkId(1) })
        .expect("LinkDown");
    assert_eq!(engine.next_deadline(), None);

    link_up(&mut engine, 1);
    engine
        .handle(Event::LocalWrite {
            write: obs_write(vec![0x77; 16]),
            now: host(NOW),
        })
        .expect("Routine");
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 100)));
    let flash = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name("/t1/c42/obs/track/bbbb"),
                priority: Priority::Flash,
                payload: vec![0x88; 16],
            },
            now: host(NOW),
        })
        .expect("Flash");
    assert!(flash
        .actions
        .iter()
        .any(|action| matches!(action, Action::Send { to: LinkId(1), .. })));
    assert_eq!(engine.next_deadline(), None);
}
