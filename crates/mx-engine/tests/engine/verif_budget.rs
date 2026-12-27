//! Seau des vérifications : débit en temps monotone, part par lien, échéance du prochain jeton.

use std::cell::Cell;
use std::rc::Rc;

use mx_core::{Millis, NodeId, Operation, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    encode_envelope_frame, AdmissionConfig, Engine, EngineConfig, Event, FrameBudget, HostTime,
    Ingestion, LinkId, Output, VerifBurst, VerifsPerSecond,
};
use mx_ports::{AllowAll, Frame, Signer};
use mx_store_mem::MemStore;
use proptest::prelude::*;

use crate::support::{
    obs_at, open_link, registry_enrolling, sealed, signer, stored, verif_budget, FlakyStore,
    REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

/// Instant de départ, temps Unix et monotone.
const T0: u64 = REFERENCE_HLC >> 16;
const A: LinkId = LinkId(1);
const B: LinkId = LinkId(2);
const C: LinkId = LinkId(3);

fn engine_of(config: EngineConfig, links: &[LinkId]) -> TestEngine {
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    for &link in links {
        open_link(&mut engine, link);
    }
    engine
}

/// Rafale de `burst` et `per_second` vérifications par seconde.
fn engine(burst: u32, per_second: u32, links: &[LinkId]) -> TestEngine {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.admission.verif_budget = verif_budget(burst, per_second);
    engine_of(config, links)
}

fn class_0(links: &[LinkId]) -> TestEngine {
    engine_of(EngineConfig::class_0(), links)
}

fn obs(offset: u64) -> Operation {
    let entity = format!("/t1/c42/obs/track/t{offset}");
    obs_at(REFERENCE_SEED, &entity, REFERENCE_HLC + offset, vec![1])
}

fn frame(offset: u64) -> Frame {
    encode_envelope_frame(&sealed(&obs(offset), REFERENCE_SEED), 400).expect("tient")
}

/// Trame à la signature fausse : une vérification, rien de stocké.
fn forged() -> Frame {
    let mut frame = frame(0);
    let last = frame.bytes.len() - 1;
    frame.bytes[last] ^= 1;
    frame
}

fn at(unix: u64, monotonic: u64) -> HostTime {
    HostTime::new(UnixMillis(unix), Millis(monotonic))
}

fn now(millis: u64) -> HostTime {
    at(T0 + millis, T0 + millis)
}

/// Ouvre un lien à l'instant `millis`, sans attendre l'empreinte du voisin.
fn link_up(engine: &mut TestEngine, link: LinkId, millis: u64) {
    engine
        .handle(Event::LinkUp {
            link,
            now: now(millis),
        })
        .expect("ouverture");
}

fn deliver_at(engine: &mut TestEngine, from: LinkId, frame: Frame, now: HostTime) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from,
            frame,
            now,
        })
        .expect("réception")
}

fn deliver(engine: &mut TestEngine, from: LinkId, frame: Frame, millis: u64) -> Output {
    deliver_at(engine, from, frame, now(millis))
}

fn tick(engine: &mut TestEngine, millis: u64) -> Output {
    engine
        .handle(Event::Tick { now: now(millis) })
        .expect("tic")
}

fn verifs(engine: &TestEngine) -> u64 {
    engine.metrics().energy().verify_strict
}

fn waiting(engine: &TestEngine) -> u64 {
    engine.metrics().levels().deferred_frames
}

fn due(engine: &TestEngine) -> Option<u64> {
    engine.next_deadline().map(|at| at.0 - T0)
}

fn inserted(output: &Output) -> bool {
    matches!(output.ingestions.as_slice(), [Ingestion::Inserted(_)])
}

fn deferred(output: &Output) -> bool {
    matches!(output.ingestions.as_slice(), [Ingestion::Deferred])
}

#[test]
fn a_host_chaining_immediate_ticks_never_exceeds_the_rate_over_a_simulated_minute() {
    let mut engine = class_0(&[A]);
    let forged = forged();
    for millis in (0..=60_000).step_by(10) {
        deliver(&mut engine, A, forged.clone(), millis);
        for _ in 0..3 {
            tick(&mut engine, millis);
        }
        // Rafale de 3, puis 33 par seconde.
        assert!(verifs(&engine) <= 3 + 33 * millis / 1_000, "à {millis} ms");
    }
    assert!(verifs(&engine) >= 33 * 60, "le débit est bien atteint");
}

#[test]
fn a_flooded_link_does_not_delay_a_flash_of_another_link() {
    let mut engine = class_0(&[A, B]);
    let forged = forged();
    for round in 0..20 {
        let millis = round * 500;
        for _ in 0..40 {
            deliver(&mut engine, A, forged.clone(), millis);
        }
        tick(&mut engine, millis);
        assert!(waiting(&engine) > 0, "le lien inondé est à sec");

        let flash = flash_frame(1 + round);
        assert!(
            inserted(&deliver(&mut engine, B, flash, millis)),
            "tour {round}"
        );
    }
}

fn flash_frame(offset: u64) -> Frame {
    let entity = format!("/t1/c42/obs/alarm/a{offset}");
    let op = Operation::new(
        entity.parse().expect("nom"),
        Vec::new(),
        mx_core::Hlc::from_raw(REFERENCE_HLC + offset),
        signer(REFERENCE_SEED).public_key(),
        mx_core::Priority::Flash,
        vec![1],
    )
    .expect("obs sans parent");
    encode_envelope_frame(&sealed(&op, REFERENCE_SEED), 400).expect("tient")
}

#[test]
fn a_link_past_its_share_waits_for_its_own_next_token_only() {
    // Rafale de 4 à deux : 2 chacun, 10 jetons par seconde à partager.
    let mut engine = engine(4, 10, &[A, B]);
    for offset in 1..=2 {
        assert!(inserted(&deliver(&mut engine, A, frame(offset), 0)));
        assert!(inserted(&deliver(&mut engine, B, frame(10 + offset), 0)));
    }
    assert!(deferred(&deliver(&mut engine, A, frame(3), 0)));
    assert!(deferred(&deliver(&mut engine, B, frame(13), 0)));

    // Les deux à sec : un jeton chacun au bout de 200 ms.
    assert_eq!(due(&engine), Some(200));
}

#[test]
fn an_empty_bucket_announces_the_next_token_neither_now_nor_late() {
    let mut engine = engine(1, 10, &[A]);
    assert!(inserted(&deliver(&mut engine, A, frame(1), 0)));
    assert!(deferred(&deliver(&mut engine, A, frame(2), 0)));
    assert_eq!(due(&engine), Some(100));

    assert!(tick(&mut engine, 0).ingestions.is_empty());
    assert_eq!(due(&engine), Some(100));
    assert!(tick(&mut engine, 99).ingestions.is_empty());
    assert_eq!(due(&engine), Some(100));

    assert!(inserted(&tick(&mut engine, 100)));
    assert_eq!(due(&engine), None);
}

#[test]
fn a_full_neighbour_share_leaves_the_whole_rate_to_the_waiting_link() {
    let mut engine = engine(2, 10, &[A, B]);
    assert!(inserted(&deliver(&mut engine, A, frame(1), 0)));
    assert!(deferred(&deliver(&mut engine, A, frame(2), 0)));

    // La part de B est pleine : son débit va à A.
    assert_eq!(due(&engine), Some(100));
    for offset in 2..=11 {
        let millis = 100 * (offset - 1);
        assert!(inserted(&tick(&mut engine, millis)), "à {millis} ms");
        assert!(deferred(&deliver(
            &mut engine,
            A,
            frame(offset + 1),
            millis
        )));
    }
}

#[test]
fn a_new_frame_waits_behind_those_of_its_link_but_not_behind_other_links() {
    let mut engine = engine(2, 10, &[A, B]);
    assert!(inserted(&deliver(&mut engine, A, frame(1), 0)));
    assert!(deferred(&deliver(&mut engine, A, frame(2), 0)));
    assert!(inserted(&deliver(&mut engine, B, frame(10), 0)));

    // A a de nouveau un jeton, sa trame plus ancienne passe d'abord.
    assert!(deferred(&deliver(&mut engine, A, frame(3), 500)));
    assert_eq!(due(&engine), Some(500), "un jeton est là : tout de suite");
    let first = tick(&mut engine, 500);
    assert!(inserted(&first));
    assert_eq!(stored(engine.store()), 3);
}

#[test]
fn a_tick_skips_a_dry_link_and_keeps_its_frames_in_order() {
    // Rafale de 3 à deux : 1,5 chacun, un centième de jeton par milliseconde.
    let mut engine = engine(3, 10, &[A, B]);
    assert!(inserted(&deliver(&mut engine, B, frame(10), 0)));
    assert!(inserted(&deliver(&mut engine, A, frame(1), 40)));
    assert!(deferred(&deliver(&mut engine, A, frame(2), 40)));
    assert!(deferred(&deliver(&mut engine, B, frame(11), 40)));
    assert_eq!(due(&engine), Some(60));

    let output = tick(&mut engine, 60);

    assert!(inserted(&output), "la trame de B, derrière celle de A");
    assert_eq!(waiting(&engine), 1);
}

#[test]
fn a_second_link_takes_half_the_share_of_the_first_without_creating_a_token() {
    let mut engine = engine(4, 10, &[A]);
    assert!(inserted(&deliver(&mut engine, A, frame(1), 0)));
    open_link(&mut engine, B);

    // Des 3 jetons restants, A garde 2 et B en reçoit 1.
    assert!(inserted(&deliver(&mut engine, B, frame(10), 0)));
    assert!(deferred(&deliver(&mut engine, B, frame(11), 0)));
    assert!(inserted(&deliver(&mut engine, A, frame(2), 0)));
    assert!(inserted(&deliver(&mut engine, A, frame(3), 0)));
    assert!(deferred(&deliver(&mut engine, A, frame(4), 0)));
    assert_eq!(verifs(&engine), 4);
}

#[test]
fn closing_and_reopening_a_link_creates_no_token() {
    let mut engine = engine(2, 10, &[A]);
    for offset in 1..=2 {
        assert!(inserted(&deliver(&mut engine, A, frame(offset), 0)));
    }
    for offset in 3..8 {
        engine
            .handle(Event::LinkDown { link: A })
            .expect("fermeture");
        open_link(&mut engine, A);
        assert!(deferred(&deliver(&mut engine, A, frame(offset), 0)));
    }
    assert_eq!(verifs(&engine), 2);
}

#[test]
fn frames_of_a_closed_link_are_still_verified_and_then_leave_its_share() {
    let mut engine = engine(2, 10, &[A, B]);
    assert!(inserted(&deliver(&mut engine, A, frame(1), 0)));
    assert!(deferred(&deliver(&mut engine, A, frame(2), 0)));
    engine
        .handle(Event::LinkDown { link: A })
        .expect("fermeture");

    assert!(inserted(&tick(&mut engine, 200)));
    tick(&mut engine, 2_000);

    // La part du lien fermé est revenue : B a toute la rafale.
    assert!(inserted(&deliver(&mut engine, B, frame(10), 2_000)));
    assert!(inserted(&deliver(&mut engine, B, frame(11), 2_000)));
}

#[test]
fn the_share_of_closed_links_leaves_once_none_of_their_frames_wait() {
    // Rafale de 4, 10 jetons par seconde ; C n'est pas ouvert.
    let mut engine = engine(4, 10, &[A]);
    for offset in 1..=4 {
        assert!(inserted(&deliver(&mut engine, A, frame(offset), 0)));
    }
    for offset in 5..=8 {
        assert!(deferred(&deliver(&mut engine, A, frame(offset), 0)));
    }
    // C prend la moitié de la rafale, en dépense un jeton et ne laisse rien en file.
    assert!(inserted(&deliver(&mut engine, C, frame(10), 1_000)));

    tick(&mut engine, 1_000);

    // Le jeton que C n'a pas pris revient à A : trois de ses quatre trames passent.
    assert_eq!(waiting(&engine), 1);
    assert_eq!(due(&engine), Some(1_100));
}

#[test]
fn the_share_of_closed_links_stays_while_one_of_their_frames_waits() {
    let mut engine = engine(4, 10, &[A]);
    for offset in 1..=2 {
        assert!(inserted(&deliver(&mut engine, C, frame(offset), 0)));
    }
    assert!(deferred(&deliver(&mut engine, C, frame(3), 0)));

    // La trame de C attend encore : A n'a que la moitié de la rafale.
    for offset in 11..=12 {
        assert!(inserted(&deliver(&mut engine, A, frame(offset), 1_000)));
    }
    assert!(deferred(&deliver(&mut engine, A, frame(13), 1_000)));
}

#[test]
fn with_more_links_than_the_burst_each_still_gets_a_token() {
    let mut engine = engine(1, 10, &[A, B, C]);
    tick(&mut engine, 1_000);
    for (offset, link) in [(1, A), (2, B), (3, C)] {
        assert!(inserted(&deliver(&mut engine, link, frame(offset), 1_000)));
    }
}

#[test]
fn a_wall_clock_jump_neither_fills_nor_empties_the_bucket() {
    for jump in [3_600_000_i64, -3_600_000] {
        let mut engine = engine(1, 10, &[A]);
        assert!(inserted(&deliver(&mut engine, A, frame(1), 0)));
        assert!(deferred(&deliver(&mut engine, A, frame(2), 0)));
        let wall = |mono: u64| {
            at(
                (T0 + mono).checked_add_signed(jump).expect("borné"),
                T0 + mono,
            )
        };
        let tick = |engine: &mut TestEngine, mono| {
            engine.handle(Event::Tick { now: wall(mono) }).expect("tic")
        };

        tick(&mut engine, 50);
        assert_eq!(verifs(&engine), 1, "saut {jump}");
        assert_eq!(engine.next_deadline(), Some(wall(100).unix), "saut {jump}");

        engine.confirm_wall_clock(wall(60));
        assert_eq!(engine.next_deadline(), Some(wall(100).unix), "saut {jump}");

        tick(&mut engine, 100);
        assert_eq!(verifs(&engine), 2, "saut {jump}");
    }
}

#[test]
fn a_very_long_sleep_refills_the_burst_and_no_more() {
    let mut engine = engine(3, 33, &[A]);
    for offset in 1..=3 {
        assert!(inserted(&deliver(&mut engine, A, frame(offset), 0)));
    }
    let later = 36_000_000;
    for offset in 4..=6 {
        assert!(inserted(&deliver(&mut engine, A, frame(offset), later)));
    }
    assert!(deferred(&deliver(&mut engine, A, frame(7), later)));
}

#[test]
fn an_event_that_receives_nothing_still_refills_and_dates_the_next_token() {
    let mut engine = engine(1, 10, &[A]);
    assert!(inserted(&deliver(&mut engine, A, frame(1), 0)));
    assert!(deferred(&deliver(&mut engine, A, frame(2), 0)));

    engine
        .handle(Event::LinkReady {
            link: A,
            bytes: mx_engine::ReleasedBytes(1),
            now: now(100),
        })
        .expect("crédit");

    assert_eq!(due(&engine), Some(100), "le jeton est là : tout de suite");
}

#[test]
fn a_failing_tick_leaves_a_deadline_at_the_next_token() {
    let fail = Rc::new(Cell::new(false));
    let mut config = EngineConfig::default();
    config.admission.verif_budget = verif_budget(1, 10);
    let mut engine = Engine::with_access(
        FlakyStore::new(Rc::clone(&fail)),
        signer([0x09; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link(&mut engine, A);
    for offset in 1..=3 {
        engine
            .handle(Event::FrameReceived {
                peer: NodeId([0; 32]),
                from: A,
                frame: frame(offset),
                now: now(0),
            })
            .expect("réception");
    }
    fail.set(true);
    assert!(engine.handle(Event::Tick { now: now(100) }).is_err());

    assert_eq!(engine.next_deadline(), Some(UnixMillis(T0 + 200)));
}

#[test]
fn without_a_budget_nothing_is_ever_deferred() {
    let mut config = EngineConfig::default();
    config.admission.verif_budget = None;
    let mut engine = engine_of(config, &[A]);
    for offset in 1..=300 {
        assert!(inserted(&deliver(&mut engine, A, frame(offset), 0)));
    }
}

#[test]
fn the_profiles_carry_the_burst_of_their_class_and_a_rate() {
    let of = |admission: AdmissionConfig| {
        let budget = admission.verif_budget.expect("borné");
        (
            budget.burst.get(),
            budget.per_second.get(),
            admission.max_resolution_tries.get(),
        )
    };
    assert_eq!(of(AdmissionConfig::class_0()), (3, 33, 4));
    assert_eq!(of(AdmissionConfig::class_1()), (32, 1_000, 16));
    assert_eq!(of(AdmissionConfig::class_2()), (256, 10_000, 16));
    assert_eq!(of(AdmissionConfig::class_3()), (16, 500, 16));
    assert_eq!(AdmissionConfig::default(), AdmissionConfig::class_2());
}

#[test]
fn a_burst_or_a_rate_of_zero_is_not_a_setting() {
    assert_eq!(VerifBurst::new(0), None);
    assert_eq!(VerifsPerSecond::new(0), None);
    assert_eq!(VerifBurst::new(7).map(VerifBurst::get), Some(7));
    assert_eq!(VerifsPerSecond::new(9).map(VerifsPerSecond::get), Some(9));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Quels que soient les liens qui s'ouvrent, se ferment et parlent, et les instants, le
    /// nombre de vérifications reste sous la réserve plus le débit.
    #[test]
    fn no_sequence_of_events_exceeds_the_reserve_plus_the_rate(
        burst in 1_u32..6,
        rate in 1_u32..200,
        steps in prop::collection::vec((0_u32..4, 0_u8..4, 0_u64..80), 1..80),
    ) {
        let mut engine = engine(burst, rate, &[A]);
        let forged = forged();
        let mut millis = 0;
        for (link, action, advance) in steps {
            millis += advance;
            let link = LinkId(link + 1);
            match action {
                0 => link_up(&mut engine, link, millis),
                1 => {
                    engine.handle(Event::LinkDown { link }).expect("fermeture");
                }
                2 => {
                    deliver(&mut engine, link, forged.clone(), millis);
                }
                _ => {
                    tick(&mut engine, millis);
                }
            }
            // Au plus un jeton de réserve par part : quatre liens et les liens fermés.
            let reserve = u64::from(burst.max(5));
            prop_assert!(verifs(&engine) <= reserve + u64::from(rate) * millis / 1_000);
        }
    }

    /// Le lien à sec est servi à l'instant annoncé, pas avant.
    #[test]
    fn the_announced_token_is_exact(
        burst in 1_u32..6,
        rate in 1_u32..300,
        spent in prop::collection::vec((1_u32..4, 0_u64..50), 1..30),
    ) {
        let mut engine = engine(burst, rate, &[A, B, C]);
        let forged = forged();
        let mut millis = 0;
        for (link, advance) in spent {
            millis += advance;
            deliver(&mut engine, LinkId(link), forged.clone(), millis);
        }
        tick(&mut engine, millis);
        prop_assume!(waiting(&engine) > 0);
        let announced = due(&engine).expect("un travail attend");
        prop_assert!(announced > millis);
        let before = verifs(&engine);
        tick(&mut engine, announced - 1);
        prop_assert_eq!(verifs(&engine), before);
        tick(&mut engine, announced);
        prop_assert!(verifs(&engine) > before);
    }
}
