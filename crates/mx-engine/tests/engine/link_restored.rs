//! Retour d'un lien : l'échange reprend sans rien jeter de ce qui attend.

use core::num::NonZeroUsize;
use std::collections::VecDeque;

use mx_core::{Hlc, Millis, NodeId, Priority, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, encode_envelope_frame, Action, Engine, EngineConfig, EngineError, Event,
    FrameBody, FrameBudget, HostTime, LinkId, Output, ReleasedBytes,
};
use mx_ports::{AllowAll, Frame, LocalWrite, Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    name, obs_at, registry_enrolling, sealed, signer, verif_budget, ADMIN_SEED, REFERENCE_HLC,
};

pub(crate) type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

pub(crate) const PEER_SEED: [u8; 32] = [0x22; 32];
pub(crate) const T0: u64 = REFERENCE_HLC >> 16;
pub(crate) const LINK: LinkId = LinkId(1);

pub(crate) fn engine(config: EngineConfig) -> TestEngine {
    Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[
            signer([0x09; 32]).public_key(),
            signer(PEER_SEED).public_key(),
        ]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

pub(crate) fn peer() -> NodeId {
    NodeId(signer(PEER_SEED).public_key().0)
}

/// Instant de l'hôte : `unix` ms après le départ, `monotonic` ms depuis son démarrage. Les deux
/// origines diffèrent, comme chez un hôte : une échéance comptée sur le temps Unix se voit.
pub(crate) fn clock(unix: u64, monotonic: u64) -> HostTime {
    HostTime::new(UnixMillis(T0 + unix), Millis(monotonic))
}

pub(crate) fn after(ms: u64) -> HostTime {
    clock(ms, ms)
}

pub(crate) fn send(engine: &mut TestEngine, event: Event) -> Output {
    engine.handle(event).expect("événement")
}

pub(crate) fn link_up(engine: &mut TestEngine, ms: u64) -> Output {
    let now = after(ms);
    send(engine, Event::LinkUp { link: LINK, now })
}

pub(crate) fn restore(engine: &mut TestEngine, ms: u64) -> Output {
    let now = after(ms);
    send(engine, Event::LinkRestored { link: LINK, now })
}

pub(crate) fn tick(engine: &mut TestEngine, ms: u64) -> Output {
    let now = after(ms);
    send(engine, Event::Tick { now })
}

pub(crate) fn receive(engine: &mut TestEngine, frame: Frame, ms: u64) -> Output {
    let now = after(ms);
    send(
        engine,
        Event::FrameReceived {
            from: LINK,
            peer: peer(),
            frame,
            now,
        },
    )
}

pub(crate) fn write(engine: &mut TestEngine, entity: &str, priority: Priority, ms: u64) -> Output {
    let write = LocalWrite {
        entity: name(entity),
        priority,
        payload: vec![7; 40],
    };
    let now = after(ms);
    send(engine, Event::LocalWrite { write, now })
}

pub(crate) fn frames(output: &Output) -> Vec<Frame> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame.clone()),
            _ => None,
        })
        .collect()
}

/// Nature de chaque trame émise : `empreinte`, `sync` ou `données`.
pub(crate) fn kinds(output: &Output) -> Vec<&'static str> {
    frames(output)
        .iter()
        .map(|frame| match decode_frame(frame).expect("trame") {
            FrameBody::RegistryFingerprint(_) => "empreinte",
            FrameBody::Sync(_) => "sync",
            _ => "données",
        })
        .collect()
}

fn without_reconciliation() -> EngineConfig {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    config
}

/// Ouvre le lien à `T0` et lui rend son empreinte comme celle du voisin.
pub(crate) fn open(engine: &mut TestEngine) -> Output {
    let fingerprint = frames(&link_up(engine, 0)).remove(0);
    receive(engine, fingerprint, 0)
}

/// Lien ouvert et libéré à `T0`, première session de réconciliation partie et restée sans réponse.
fn established(config: EngineConfig) -> TestEngine {
    let mut engine = engine(config);
    let output = open(&mut engine);
    assert_eq!(kinds(&output), ["sync"]);
    engine
}

#[test]
fn what_the_bootstrap_holds_still_leaves_after_the_link_is_restored() {
    let mut engine = engine(without_reconciliation());
    link_up(&mut engine, 0);
    let held = write(&mut engine, "/t1/c42/obs/track/a", Priority::Routine, 10);
    assert_eq!(kinds(&held), Vec::<&str>::new());

    let restored = restore(&mut engine, 20);
    assert_eq!(kinds(&restored), ["empreinte"]);

    let reply = frames(&restored).remove(0);
    let mut sent = kinds(&receive(&mut engine, reply, 30));
    sent.extend(kinds(&tick(&mut engine, 200)));
    assert_eq!(sent, ["données"]);
}

#[test]
fn what_waits_for_credit_still_leaves_and_no_credit_is_given_back() {
    let mut config = without_reconciliation();
    config.link_credit_frames = NonZeroUsize::new(1);
    config.frame_budget = FrameBudget(200);
    let mut engine = engine(config);
    let fingerprint = frames(&link_up(&mut engine, 0)).remove(0);
    receive(&mut engine, fingerprint.clone(), 0);
    let blocked = write(&mut engine, "/t1/c42/obs/track/a", Priority::Flash, 10);
    assert_eq!(kinds(&blocked), Vec::<&str>::new());

    assert_eq!(kinds(&restore(&mut engine, 20)), ["empreinte"]);
    assert_eq!(kinds(&tick(&mut engine, 30)), Vec::<&str>::new());

    let now = after(40);
    let bytes = ReleasedBytes(fingerprint.bytes.len() * 2);
    let ready = send(
        &mut engine,
        Event::LinkReady {
            link: LINK,
            bytes,
            now,
        },
    );
    assert_eq!(kinds(&ready), ["données"]);
}

#[test]
fn a_link_never_opened_or_closed_ignores_the_restoration() {
    let mut engine = engine(EngineConfig::default());
    assert_eq!(restore(&mut engine, 0), Output::default());
    link_up(&mut engine, 10);
    send(&mut engine, Event::LinkDown { link: LINK });
    assert_eq!(restore(&mut engine, 5_000), Output::default());
}

#[test]
fn a_session_left_without_reply_gives_way_to_a_new_one_at_once() {
    let mut engine = established(EngineConfig::default());
    assert_eq!(kinds(&tick(&mut engine, 1_000)), Vec::<&str>::new());
    assert_eq!(kinds(&restore(&mut engine, 2_000)), ["empreinte", "sync"]);
}

#[test]
fn a_request_still_queued_is_not_doubled() {
    let mut config = EngineConfig::default();
    config.link_credit_frames = NonZeroUsize::new(1);
    config.frame_budget = FrameBudget(200);
    let mut engine = engine(config);
    let fingerprint = frames(&link_up(&mut engine, 0)).remove(0);
    // La requête de réconciliation reste en file : l'empreinte a pris du crédit.
    assert_eq!(
        kinds(&receive(&mut engine, fingerprint, 0)),
        Vec::<&str>::new()
    );
    assert_eq!(kinds(&restore(&mut engine, 2_000)), ["empreinte"]);

    let now = after(2_010);
    let ready = send(
        &mut engine,
        Event::LinkReady {
            link: LINK,
            bytes: ReleasedBytes(400),
            now,
        },
    );
    assert_eq!(kinds(&ready), ["sync"]);
}

/// Lien établi, relancé à `T0 + 100`, puis redemandé à `T0 + 300`.
fn asked_twice() -> TestEngine {
    let mut engine = established(EngineConfig::default());
    assert_eq!(kinds(&restore(&mut engine, 100)), ["empreinte", "sync"]);
    assert_eq!(restore(&mut engine, 300), Output::default());
    engine
}

pub(crate) fn deadline(engine: &TestEngine) -> Option<u64> {
    engine.next_deadline().map(|at| at.0 - T0)
}

#[test]
fn a_request_come_too_soon_is_done_once_at_the_end_of_the_second() {
    let mut engine = asked_twice();
    restore(&mut engine, 700);
    assert_eq!(deadline(&engine), Some(1_100));
    assert_eq!(kinds(&tick(&mut engine, 1_099)), Vec::<&str>::new());
    assert_eq!(kinds(&tick(&mut engine, 1_100)), ["empreinte", "sync"]);
    assert_eq!(kinds(&tick(&mut engine, 2_100)), Vec::<&str>::new());
}

#[test]
fn a_request_after_the_second_is_done_at_once_and_owes_nothing_more() {
    let mut engine = asked_twice();
    assert_eq!(kinds(&restore(&mut engine, 1_100)), ["empreinte", "sync"]);
    assert_eq!(kinds(&tick(&mut engine, 2_100)), Vec::<&str>::new());
}

#[test]
fn closing_the_link_forgets_the_postponed_request() {
    let mut engine = asked_twice();
    send(&mut engine, Event::LinkDown { link: LINK });
    assert_eq!(engine.next_deadline(), None);
    assert_eq!(tick(&mut engine, 1_100), Output::default());
}

#[test]
fn a_confirmed_wall_clock_moves_the_postponed_request_with_it() {
    let mut engine = asked_twice();
    tick_skewed(&mut engine, 60_000, 301);
    engine.confirm_wall_clock(clock(60_000, 301));
    assert_eq!(deadline(&engine), Some(60_799));
}

#[test]
fn a_confirmed_wall_clock_does_not_count_towards_the_second() {
    let mut engine = established(EngineConfig::default());
    restore(&mut engine, 100);
    engine.confirm_wall_clock(clock(60_000, 200));
    let now = clock(60_100, 300);
    let early = send(&mut engine, Event::LinkRestored { link: LINK, now });
    assert_eq!(early, Output::default());
    assert_eq!(deadline(&engine), Some(60_900));
}

/// Tick dont l'horloge murale et l'horloge monotone ne sont pas d'accord.
pub(crate) fn tick_skewed(engine: &mut TestEngine, unix: u64, monotonic: u64) -> Output {
    let now = clock(unix, monotonic);
    send(engine, Event::Tick { now })
}

#[test]
fn a_wall_clock_jump_neither_hastens_nor_delays_the_postponed_request() {
    let mut engine = asked_twice();
    assert!(frames(&tick_skewed(&mut engine, 60_000, 301)).is_empty());
    // Les 799 ms de monotone qui restent, comptées depuis l'heure murale lue.
    assert_eq!(deadline(&engine), Some(60_799));
    let back = tick_skewed(&mut engine, 302, 1_100);
    assert_eq!(kinds(&back), ["empreinte", "sync"]);
}

#[test]
fn a_bootstrap_still_waiting_gets_all_its_retries_again() {
    let mut config = without_reconciliation();
    config.parents_retry_limit = mx_engine::RetryLimit(1);
    config.parents_retry_delay = Millis(1_000);
    let mut engine = engine(config);
    link_up(&mut engine, 0);
    write(&mut engine, "/t1/c42/obs/track/a", Priority::Routine, 1);
    assert_eq!(kinds(&tick(&mut engine, 1_000)), ["empreinte"]);

    // Sans le retour, ce `Tick` épuiserait les relances et libérerait ce qui est retenu.
    restore(&mut engine, 1_500);
    assert_eq!(kinds(&tick(&mut engine, 2_000)), Vec::<&str>::new());
    assert_eq!(kinds(&tick(&mut engine, 2_500)), ["empreinte"]);
    assert_eq!(kinds(&tick(&mut engine, 3_500)), ["données"]);
}

#[test]
fn restoring_during_the_bootstrap_leaves_the_node_free_to_answer() {
    let mut engine = engine(without_reconciliation());
    let fingerprint = frames(&link_up(&mut engine, 0)).remove(0);
    restore(&mut engine, 10);
    receive(&mut engine, fingerprint.clone(), 20);
    assert_eq!(kinds(&receive(&mut engine, fingerprint, 30)), ["empreinte"]);
}

#[test]
fn a_restoration_gives_back_no_verification() {
    let mut config = without_reconciliation();
    config.frame_budget = FrameBudget(400);
    config.admission.verif_budget = verif_budget(1, 1);
    let mut engine = engine(config);
    open(&mut engine);
    for n in 0..2 {
        let op = obs_at(
            PEER_SEED,
            &format!("/t1/c42/obs/track/p{n}"),
            REFERENCE_HLC + n,
            vec![1],
        );
        let frame = encode_envelope_frame(&sealed(&op, PEER_SEED), 400).expect("tient");
        receive(&mut engine, frame, 0);
    }
    assert_eq!(engine.metrics().levels().deferred_frames, 1);
    let output = restore(&mut engine, 10);
    assert!(output.ingestions.is_empty(), "{output:?}");
    tick(&mut engine, 20);
    assert_eq!(engine.metrics().levels().deferred_frames, 1);
}

/// Deux nœuds sur un lien sans latence : A, administrateur, et B.
struct Pair {
    nodes: [TestEngine; 2],
    queue: VecDeque<(usize, Frame)>,
}

impl Pair {
    fn new(leaf: bool) -> Self {
        let keys = [
            signer(PEER_SEED).public_key(),
            signer([0x31; 32]).public_key(),
        ];
        let nodes = [(ADMIN_SEED, false), (PEER_SEED, leaf)].map(|(seed, leaf)| {
            let mut config = EngineConfig::default();
            config.link_credit_frames = None;
            config.leaf = leaf;
            Engine::with_access(
                MemStore::new(),
                signer(seed),
                registry_enrolling(&keys),
                config,
                mx_custody::StaticPolicy::unsecured(),
                AllowAll,
            )
        });
        Self {
            nodes,
            queue: VecDeque::new(),
        }
    }

    /// Donne l'événement au nœud `side` et met ses trames en route vers l'autre.
    fn handle(&mut self, side: usize, event: Event) {
        let output = send(&mut self.nodes[side], event);
        let sent = frames(&output).into_iter().map(|frame| (1 - side, frame));
        self.queue.extend(sent);
    }

    /// Remet les trames en route à `ms`, ou les perd si le lien est coupé.
    fn deliver(&mut self, ms: u64, cut: bool) {
        // Borne : au-delà, les deux nœuds se répondent sans fin.
        for _ in 0..1_000 {
            let Some((side, frame)) = self.queue.pop_front() else {
                return;
            };
            if !cut {
                let peer = NodeId(signer([ADMIN_SEED, PEER_SEED][1 - side]).public_key().0);
                let now = after(ms);
                let from = LINK;
                self.handle(
                    side,
                    Event::FrameReceived {
                        from,
                        peer,
                        frame,
                        now,
                    },
                );
            }
        }
        panic!("les trames tournent encore");
    }
}

/// A révoque une clé une seconde après le début d'une coupure de 5 s, puis lui seul signale le
/// retour : vrai si B tient la révocation au même instant.
fn revocation_crosses_at_the_restoration(cut_at: u64, leaf: bool) -> bool {
    let mut pair = Pair::new(leaf);
    for side in [0, 1] {
        let now = after(0);
        pair.handle(side, Event::LinkUp { link: LINK, now });
    }
    pair.deliver(0, false);
    // Dix opérations `_mx` déjà partagées, comme sur un théâtre en service.
    for n in 0..10_u8 {
        let (entity, payload) =
            mx_registry::enrolment("t1", &signer([0x50 + n; 32]).public_key()).expect("enrôlement");
        let write = LocalWrite {
            entity,
            priority: Priority::Flash,
            payload,
        };
        let now = after(0);
        pair.handle(0, Event::LocalWrite { write, now });
        pair.deliver(0, false);
    }
    let target = signer([0x31; 32]).public_key();
    let (entity, payload) =
        mx_registry::revocation("t1", &target, Hlc::from_raw(5_000)).expect("révocation");
    let back = cut_at + 5_000;
    for ms in (10..back).step_by(10) {
        let cut = ms >= cut_at && ms < back;
        for side in [0, 1] {
            let now = after(ms);
            pair.handle(side, Event::Tick { now });
        }
        if ms == cut_at + 1_000 {
            let write = LocalWrite {
                entity: entity.clone(),
                priority: Priority::Flash,
                payload: payload.clone(),
            };
            let now = after(ms);
            pair.handle(0, Event::LocalWrite { write, now });
        }
        pair.deliver(ms, cut);
    }
    let held = |pair: &Pair| {
        !pair.nodes[1]
            .store()
            .heads(&entity)
            .expect("têtes")
            .is_empty()
    };
    assert!(!held(&pair), "perdue avec la coupure");

    let now = after(back);
    pair.handle(0, Event::LinkRestored { link: LINK, now });
    pair.deliver(back, false);
    held(&pair)
}

#[test]
fn a_revocation_written_during_a_cut_crosses_as_soon_as_one_side_reports_the_return() {
    for (cut_at, leaf) in [
        (40_000, false),
        (100_000, false),
        (40_000, true),
        (100_000, true),
    ] {
        assert!(
            revocation_crosses_at_the_restoration(cut_at, leaf),
            "coupure à {cut_at} ms, B leaf : {leaf}"
        );
    }
}

#[test]
fn a_fingerprint_too_big_during_the_bootstrap_fails_at_the_next_resend_not_at_the_restoration() {
    let mut engine = engine(EngineConfig::default());
    link_up(&mut engine, 0);
    engine.set_link_frame_budget(LINK, FrameBudget(1));
    assert_eq!(restore(&mut engine, 2_000), Output::default());
    assert_eq!(tick(&mut engine, 2_100), Output::default());
    let now = after(30_000);
    let error = engine.handle(Event::Tick { now }).expect_err("relance");
    assert!(matches!(error, EngineError::Frame(_)), "{error:?}");
}
