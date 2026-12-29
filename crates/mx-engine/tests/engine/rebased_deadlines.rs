//! Une correction de l'horloge (`confirm_wall_clock`, sortie du *holdover*) déplace le temps
//! physique d'un coup : chaque échéance déjà armée doit être servie au même temps monotone que
//! sur un nœud sans correction.

use mx_core::{Millis, NodeId, OpId, Operation, UnixMillis};
use mx_crypto::{compress, op_id};
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_envelope_frame, encode_parents_request_frame,
    encode_sync_frame, Action, Engine, EngineConfig, Event, FrameBody, FrameBudget, LinkId, Output,
    ParentsRequest, DEFAULT_CLOCK_JUMP_TOLERANCE,
};
use mx_ports::{AllowAll, Frame, Reconciler, Signer};
use mx_store_mem::MemStore;
use mx_sync::RangeReconciler;
use proptest::prelude::*;

use crate::skewed_host::{SimEngine, SkewedHost};
use crate::support::{
    obs_at, open_link, open_link_at, open_restarted_link, refilled_each_ms, registry_enrolling,
    sealed, signer, state_at, REFERENCE_HLC, REFERENCE_SEED,
};

const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const STATE: &str = "/t1/c42/state/track/7f3a";
const OBS: &str = "/t1/c42/obs/track/7f3a";
const FIRST: LinkId = LinkId(1);
const PEER_SEED: [u8; 32] = [0x22; 32];
const HOUR: i64 = 3_600_000;
const STEP: u64 = 250;
const HORIZON: u64 = 60_000;

/// Un nœud et son hôte, avec une échéance armée ; `fired` dit si la sortie d'un `Tick` la sert.
struct Armed {
    engine: SimEngine,
    host: SkewedHost,
    fired: fn(&SimEngine, &Output) -> bool,
}

type Arm = fn() -> Armed;

fn engine_with(configure: impl FnOnce(&mut EngineConfig)) -> SimEngine {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    configure(&mut config);
    Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn deliver(engine: &mut SimEngine, from: LinkId, frame: Frame, host: &SkewedHost) -> Output {
    engine
        .handle(Event::FrameReceived {
            from,
            peer: NodeId([0; 32]),
            frame,
            now: host.now(),
        })
        .expect("réception")
}

fn sends_to(output: &Output, link: LinkId) -> bool {
    output
        .actions
        .iter()
        .any(|action| matches!(action, Action::Send { to, .. } if *to == link))
}

fn form_0(op: &Operation) -> Frame {
    encode_envelope_frame(&sealed(op, REFERENCE_SEED), 1_000).expect("tient")
}

fn form_3(op: &Operation) -> Frame {
    let unit = compress(&sealed(op, REFERENCE_SEED)).expect("compressible");
    encode_compressed_frame(&unit, 1_000).expect("tient")
}

fn child_of(parent: OpId) -> Operation {
    state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 1,
        vec![parent],
        vec![1],
    )
}

fn awaiting_parents() -> Armed {
    let mut engine = engine_with(|_| {});
    open_link(&mut engine, FIRST);
    let host = SkewedHost::starting_at(NOW.0);
    deliver(
        &mut engine,
        FIRST,
        form_0(&child_of(OpId([0x11; 32]))),
        &host,
    );
    Armed {
        engine,
        host,
        fired: |_, output| sends_to(output, FIRST),
    }
}

fn awaiting_references() -> Armed {
    let mut engine = engine_with(|_| {});
    open_link(&mut engine, FIRST);
    let host = SkewedHost::starting_at(NOW.0);
    deliver(
        &mut engine,
        FIRST,
        form_3(&child_of(OpId([0x11; 32]))),
        &host,
    );
    Armed {
        engine,
        host,
        fired: |_, output| sends_to(output, FIRST),
    }
}

fn deferred_frames() -> Armed {
    let mut engine = engine_with(|config| {
        config.admission.verif_budget = refilled_each_ms(1);
    });
    let host = SkewedHost::starting_at(NOW.0);
    for offset in 0..4_u8 {
        let op = obs_at(
            REFERENCE_SEED,
            OBS,
            REFERENCE_HLC + u64::from(offset),
            vec![offset],
        );
        deliver(&mut engine, FIRST, form_0(&op), &host);
    }
    Armed {
        engine,
        host,
        fired: |_, output| !output.ingestions.is_empty(),
    }
}

fn waiting_answers() -> Armed {
    let ops: Vec<Operation> = (0..4_u8)
        .map(|index| {
            state_at(
                REFERENCE_SEED,
                STATE,
                REFERENCE_HLC + u64::from(index) + 1,
                Vec::new(),
                vec![index; 60],
            )
        })
        .collect();
    let mut engine = {
        let mut store = MemStore::new();
        for op in &ops {
            let verified = mx_crypto::open(sealed(op, REFERENCE_SEED)).expect("signature");
            mx_ports::Store::insert(&mut store, verified).expect("insertion");
        }
        let mut config = EngineConfig::default();
        config.reconcile = false;
        Engine::with_access(
            store,
            signer([0x0a; 32]),
            registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
            config,
            mx_custody::StaticPolicy::unsecured(),
            AllowAll,
        )
    };
    open_restarted_link(&mut engine, FIRST, 1);
    let host = SkewedHost::starting_at(NOW.0);
    for op in &ops {
        let request = ParentsRequest::new(vec![op_id(op).prefix()], Vec::new()).expect("une");
        let frame = encode_parents_request_frame(&request, 200).expect("tient");
        deliver(&mut engine, FIRST, frame, &host);
    }
    Armed {
        engine,
        host,
        fired: |_, output| sends_to(output, FIRST),
    }
}

fn bootstrap_retry() -> Armed {
    let mut engine = {
        let mut config = EngineConfig::default();
        config.reconcile = false;
        config.frame_budget = FrameBudget(400);
        config.parents_retry_delay = Millis(1_000);
        Engine::with_access(
            MemStore::new(),
            signer(REFERENCE_SEED),
            registry_enrolling(&[]),
            config,
            mx_custody::StaticPolicy::unsecured(),
            AllowAll,
        )
    };
    let mut host = SkewedHost::starting_at(NOW.0);
    engine
        .handle(Event::LinkUp {
            link: FIRST,
            now: host.now(),
        })
        .expect("LinkUp");
    host.tick(&mut engine);
    Armed {
        engine,
        host,
        fired: |_, output| sends_to(output, FIRST),
    }
}

fn name_inactivity() -> Armed {
    let mut engine = engine_with(|config| config.entity_inactivity = Millis(1_000));
    let host = SkewedHost::starting_at(NOW.0);
    let op = obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC, vec![0x22; 16]);
    deliver(&mut engine, FIRST, form_3(&op), &host);
    Armed {
        engine,
        host,
        fired: |engine, _| engine.deactivated() > 0,
    }
}

fn next_reconciliation() -> Armed {
    let mut config = EngineConfig::default();
    config.sync_period = Millis(5_000);
    let mut engine: SimEngine = Engine::with_access(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[
            signer(REFERENCE_SEED).public_key(),
            signer(PEER_SEED).public_key(),
        ]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link_at(
        &mut engine,
        FIRST,
        NodeId(signer(PEER_SEED).public_key().0),
        NOW,
    );
    let mut host = SkewedHost::starting_at(NOW.0);
    host.tick(&mut engine);
    Armed {
        engine,
        host,
        fired: |_, output| sync_sent(output),
    }
}

fn sync_sent(output: &Output) -> bool {
    output.actions.iter().any(|action| match action {
        Action::Send { frame, .. } => matches!(
            decode_frame(frame),
            Ok(FrameBody::Sync(_) | FrameBody::Composite(_))
        ),
        _ => false,
    })
}

fn resent_request() -> Armed {
    let mut config = EngineConfig::default();
    config.sync_period = Millis(u64::MAX);
    let mut engine: SimEngine = Engine::with_access(
        MemStore::new(),
        signer(REFERENCE_SEED),
        registry_enrolling(&[
            signer(REFERENCE_SEED).public_key(),
            signer(PEER_SEED).public_key(),
        ]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let me = NodeId(signer(REFERENCE_SEED).public_key().0);
    let peer = NodeId(signer(PEER_SEED).public_key().0);
    let opened = open_link_at(&mut engine, FIRST, peer, NOW);
    let first = opened
        .actions
        .iter()
        .find_map(|action| match action {
            Action::Send { frame, .. } => match decode_frame(frame) {
                Ok(FrameBody::Sync(message)) => Some(message),
                _ => None,
            },
            _ => None,
        })
        .expect("une ouverture de réconciliation");
    let reply = RangeReconciler::default()
        .handle(&MemStore::new(), &me, &first, 400)
        .expect("réponse")
        .reply
        .expect("un répondeur répond toujours");
    let host = SkewedHost::starting_at(NOW.0);
    engine
        .handle(Event::FrameReceived {
            from: FIRST,
            peer,
            frame: encode_sync_frame(&reply, 400).expect("tient"),
            now: host.now(),
        })
        .expect("réponse du pair");
    Armed {
        engine,
        host,
        fired: |_, output| sync_sent(output),
    }
}

/// Ce que l'hôte voit après la correction : le temps monotone écoulé jusqu'au premier `Tick` qui
/// sert l'échéance, et le temps qu'`next_deadline` lui annonce, ramené à zéro s'il est échu.
#[derive(Debug, PartialEq, Eq)]
struct Served {
    after_ms: Option<u64>,
    announced: Option<u64>,
}

/// Arme l'échéance, fait sauter l'horloge murale de `delta`, la fait constater (`Tick`) ou non,
/// puis la confirme, et laisse l'hôte appeler `Tick` toutes les `STEP` ms de monotone.
fn served(arm: Arm, delta: i64, tick_after_jump: bool) -> Served {
    let Armed {
        mut engine,
        mut host,
        fired,
    } = arm();
    host.tick(&mut engine);
    host.jump(delta);
    if tick_after_jump {
        host.tick(&mut engine);
    }
    engine.confirm_wall_clock(host.now());
    let announced = engine
        .next_deadline()
        .map(|at| at.0.saturating_sub(host.wall().0));
    let start = host.mono();
    let mut after_ms = None;
    while host.mono() - start < HORIZON {
        host.advance(STEP);
        let output = host.tick(&mut engine);
        if fired(&engine, &output) {
            after_ms = Some(host.mono() - start);
            break;
        }
    }
    Served {
        after_ms,
        announced,
    }
}

const ARMS: [(&str, Arm); 8] = [
    ("relances de parents", awaiting_parents),
    ("relances de références", awaiting_references),
    ("trames différées", deferred_frames),
    ("réponses en attente", waiting_answers),
    ("amorçage du lien", bootstrap_retry),
    ("inactivité des noms", name_inactivity),
    ("prochaine réconciliation", next_reconciliation),
    ("renvoi d'une requête de réconciliation", resent_request),
];

#[test]
fn every_armed_deadline_is_served_at_the_same_monotonic_time_after_a_confirmed_correction() {
    for (label, arm) in ARMS {
        let reference = served(arm, 0, false);
        assert!(
            reference.after_ms.is_some(),
            "{label} : l'échéance de référence doit être servie ({reference:?})"
        );
        for delta in [-3 * HOUR, 3 * HOUR] {
            for tick_after_jump in [false, true] {
                assert_eq!(
                    served(arm, delta, tick_after_jump),
                    reference,
                    "{label}, correction de {delta} ms, constatée par un Tick : {tick_after_jump}"
                );
            }
        }
    }
}

proptest! {
    #[test]
    fn the_correction_never_moves_the_time_an_armed_retry_is_served(
        delta in prop_oneof![-86_400_000_i64..=-1, 1_i64..=86_400_000],
        tick_after_jump in any::<bool>(),
        which in 0..ARMS.len(),
    ) {
        prop_assume!(!tick_after_jump || delta.unsigned_abs() > DEFAULT_CLOCK_JUMP_TOLERANCE.0);
        let (_, arm) = ARMS[which];
        prop_assert_eq!(served(arm, delta, tick_after_jump), served(arm, 0, false));
    }
}

/// Ouvre `link` à l'instant de l'hôte et échange une empreinte de registre identique.
fn open_link_by(engine: &mut SimEngine, link: LinkId, host: &SkewedHost) {
    let output = engine
        .handle(Event::LinkUp {
            link,
            now: host.now(),
        })
        .expect("LinkUp");
    let Some(Action::Send { frame, .. }) = output
        .actions
        .iter()
        .find(|action| matches!(action, Action::Send { .. }))
    else {
        panic!("une empreinte attendue au LinkUp : {:?}", output.actions);
    };
    engine
        .handle(Event::FrameReceived {
            from: link,
            peer: NodeId([0; 32]),
            frame: frame.clone(),
            now: host.now(),
        })
        .expect("empreinte identique du voisin");
}

/// Temps monotone écoulé jusqu'à la première relance de parents armée au démarrage. Avec
/// `rtc_reset`, l'horloge murale démarre à 1970 sous le plancher (le nœud date en temps dérivé),
/// puis revient à l'heure juste, plus `late` ms, avant que le nœud ne sorte seul du *holdover*.
fn first_retry_after_boot(rtc_reset: bool, late: u64) -> Option<u64> {
    let mut engine = engine_with(|config| {
        config.clock_guard.build_epoch = NOW;
        config.parents_retry_delay = Millis(60_000);
    });
    let mut host = SkewedHost::starting_at(if rtc_reset { 1_000 } else { NOW.0 });
    open_link_by(&mut engine, FIRST, &host);
    deliver(
        &mut engine,
        FIRST,
        form_0(&child_of(OpId([0x11; 32]))),
        &host,
    );
    assert_eq!(engine.in_holdover(), rtc_reset);
    let start = host.mono();
    host.tick(&mut engine);
    if rtc_reset {
        let correction = i64::try_from(NOW.0 - 1_000 + late).expect("tient");
        host.jump(correction);
    }
    while host.mono() - start < 3 * HORIZON {
        host.advance(STEP);
        let output = host.tick(&mut engine);
        if sends_to(&output, FIRST) {
            assert!(!engine.in_holdover(), "le nœud est sorti du holdover");
            return Some(host.mono() - start);
        }
    }
    None
}

#[test]
fn a_retry_armed_in_a_boot_holdover_is_served_at_the_same_monotonic_time_once_it_leaves_by_itself()
{
    let reference = first_retry_after_boot(false, 0).expect("sans remise à zéro");
    for late in [0, 3_600_000, 10_800_000] {
        assert_eq!(
            first_retry_after_boot(true, late),
            Some(reference),
            "{late}"
        );
    }
}

proptest! {
    #[test]
    fn the_exit_gap_of_a_boot_holdover_never_moves_the_retry(late in 0_u64..86_400_000) {
        prop_assert_eq!(first_retry_after_boot(true, late), first_retry_after_boot(false, 0));
    }
}

#[test]
fn a_jump_within_the_tolerance_seen_by_a_tick_is_taken_for_elapsed_time() {
    let beyond = i64::try_from(DEFAULT_CLOCK_JUMP_TOLERANCE.0).expect("petit") + 1;
    for (label, arm) in ARMS.iter().copied().filter(|(label, _)| {
        [
            "amorçage du lien",
            "relances de parents",
            "inactivité des noms",
        ]
        .contains(label)
    }) {
        let reference = served(arm, 0, false);
        let early = served(arm, 250, true);
        assert_eq!(
            early.after_ms.map(|after| after + 250),
            reference.after_ms,
            "{label} : le saut toléré est du temps écoulé, l'échéance arrive plus tôt de 250 ms"
        );
        assert_eq!(
            served(arm, 250, false),
            reference,
            "{label} : sans Tick, corrigé"
        );
        assert_eq!(
            served(arm, beyond, true),
            reference,
            "{label} : au-delà, corrigé"
        );
    }
}

#[test]
fn a_routine_flush_deadline_is_shifted_by_confirm_wall_clock() {
    let run = |delta: i64| {
        let mut engine = engine_with(|_| {});
        let mut host = SkewedHost::starting_at(NOW.0);
        open_link_by(&mut engine, FIRST, &host);
        engine
            .handle(Event::LocalWrite {
                write: mx_ports::LocalWrite {
                    entity: OBS.parse().expect("nom"),
                    priority: mx_core::Priority::Routine,
                    payload: vec![0x55; 16],
                },
                now: host.now(),
            })
            .expect("écriture Routine");
        host.jump(delta);
        engine.confirm_wall_clock(host.now());
        engine
            .next_deadline()
            .map(|at| at.0.saturating_sub(host.wall().0))
    };

    let reference = run(0);
    assert_eq!(reference, Some(100));
    for delta in [-3 * HOUR, 3 * HOUR] {
        assert_eq!(
            run(delta),
            reference,
            "confirm_wall_clock avec décalage {delta} ms doit conserver le délai restant"
        );
    }
}
