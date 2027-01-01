//! Propagation de `_mx` sur des liens stables : relais à la réception et empreinte `05`
//! périodique.

use std::collections::VecDeque;
use std::num::NonZeroUsize;

use mx_core::{EntityName, Hlc, Millis, NodeId, OpId, Operation, Priority, UnixMillis};
use mx_crypto::{op_id, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_registry_fingerprint_frame, Action, Engine,
    EngineConfig, Event, FrameBody, FrameBudget, HostTime, Ingestion, LinkId, Output,
    ReleasedBytes,
};
use mx_ports::{AllowAll, Frame, LocalWrite, Outgoing, Scheduler, Signer};
use mx_registry::RegistryFingerprint;
use mx_sched::{LinkScheduler, TYPE_COMPOSITE, TYPE_NAME_HINT};
use mx_store_mem::MemStore;
use proptest::prelude::*;

use crate::support::{
    enrolment_op, host, open_link, read_sent_all, registry_enrolling, revocation_op, sealed,
    signer, Observer, ADMIN_SEED, REFERENCE_HLC,
};

type TestEngine<Q = LinkScheduler> = Engine<MemStore, Ed25519Signer, AllowAll, Q>;

const NODE_SEED: [u8; 32] = [0x09; 32];
const TARGET_SEED: [u8; 32] = [0x0b; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const FROM: LinkId = LinkId(1);
const OTHER: LinkId = LinkId(2);
const THIRD: LinkId = LinkId(3);
const PERIOD: u64 = 10_000;

fn engine_with(configure: impl FnOnce(&mut EngineConfig)) -> TestEngine {
    engine_signed_by(NODE_SEED, configure)
}

fn engine_signed_by(seed: [u8; 32], configure: impl FnOnce(&mut EngineConfig)) -> TestEngine {
    engine_scheduled_by(LinkScheduler::default(), seed, configure)
}

fn engine_scheduled_by<Q: Scheduler + Clone>(
    scheduler: Q,
    seed: [u8; 32],
    configure: impl FnOnce(&mut EngineConfig),
) -> TestEngine<Q> {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.reconcile = false;
    // Aucun `LinkReady` dans ces tests : un crédit s'épuiserait.
    config.link_credit_frames = None;
    config.sync_period = Millis(PERIOD);
    config.sync_period_max = Millis(8 * PERIOD);
    configure(&mut config);
    Engine::with_policies_and_access(
        MemStore::new(),
        signer(seed),
        registry_enrolling(&[]),
        config,
        scheduler,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn enrolment() -> Operation {
    enrolment_op(&signer(TARGET_SEED).public_key(), 1_000)
}

fn receive<Q: Scheduler + Clone>(
    engine: &mut TestEngine<Q>,
    from: LinkId,
    op: &Operation,
) -> Output {
    let frame = encode_envelope_frame(&sealed(op, ADMIN_SEED), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            from,
            peer: NodeId([0; 32]),
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

fn link_up<Q: Scheduler + Clone>(
    engine: &mut TestEngine<Q>,
    link: LinkId,
    at: UnixMillis,
) -> Frame {
    let output = engine
        .handle(Event::LinkUp {
            link,
            now: host(at),
        })
        .expect("LinkUp");
    let [Action::Send { frame, .. }] = output.actions.as_slice() else {
        panic!("empreinte attendue, obtenu {:?}", output.actions);
    };
    frame.clone()
}

fn hear<Q: Scheduler + Clone>(
    engine: &mut TestEngine<Q>,
    from: LinkId,
    frame: &Frame,
    at: UnixMillis,
) -> Output {
    engine
        .handle(Event::FrameReceived {
            from,
            peer: NodeId([0; 32]),
            frame: frame.clone(),
            now: host(at),
        })
        .expect("réception")
}

/// Une empreinte `05` qu'aucun registre de ces tests ne porte.
fn foreign_fingerprint(byte: u8) -> Frame {
    encode_registry_fingerprint_frame(&RegistryFingerprint::new([byte; 32]), 400).expect("tient")
}

fn at(offset: u64) -> UnixMillis {
    UnixMillis(NOW.0 + offset)
}

fn tick(engine: &mut TestEngine, offset: u64) -> Output {
    engine
        .handle(Event::Tick {
            now: host(at(offset)),
        })
        .expect("Tick")
}

/// Liens sur lesquels `output` porte une empreinte `05`.
fn fingerprints_to(output: &Output) -> Vec<LinkId> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { to, frame }
                if matches!(decode_frame(frame), Ok(FrameBody::RegistryFingerprint(_))) =>
            {
                Some(*to)
            }
            _ => None,
        })
        .collect()
}

/// Liens sur lesquels `output` porte l'opération `_mx` `op`.
fn carried_to<Q: Scheduler + Clone>(
    engine: &TestEngine<Q>,
    output: &Output,
    op: &Operation,
) -> Vec<LinkId> {
    // Les clés et les noms des observations que `observe` écrit, et de l'opération attendue.
    let mut names =
        vec![mx_registry::key_entity_name("t1", &signer(TARGET_SEED).public_key()).expect("nom")];
    names.extend((0..8).map(observed_entity));
    let observer = Observer {
        keys: vec![
            signer(ADMIN_SEED).public_key(),
            signer(NODE_SEED).public_key(),
        ],
        names,
        store: engine.store(),
    };
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { to, frame }
                if !matches!(
                    decode_frame(frame),
                    Ok(FrameBody::RegistryFingerprint(_) | FrameBody::ParentsRequest(_))
                ) =>
            {
                read_sent_all(frame, &observer)
                    .iter()
                    .any(|sent| op_id(sent.op()) == op_id(op))
                    .then_some(*to)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_new_registry_operation_is_relayed_to_every_other_open_link_in_the_same_output() {
    let mut engine = engine_with(|_| {});
    for link in [FROM, OTHER, THIRD] {
        open_link(&mut engine, link);
    }

    let output = receive(&mut engine, FROM, &enrolment());

    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert_eq!(
        carried_to(&engine, &output, &enrolment()),
        [OTHER, THIRD],
        "jamais vers le lien d'origine"
    );
}

#[test]
fn a_registry_operation_already_stored_is_not_relayed_again() {
    let mut engine = engine_with(|_| {});
    for link in [FROM, OTHER] {
        open_link(&mut engine, link);
    }
    receive(&mut engine, FROM, &enrolment());

    let again = receive(&mut engine, OTHER, &enrolment());

    assert!(matches!(
        again.ingestions.as_slice(),
        [Ingestion::AlreadyPresent(_)]
    ));
    assert!(carried_to(&engine, &again, &enrolment()).is_empty());
}

#[test]
fn a_leaf_relays_no_registry_operation() {
    let mut engine = engine_with(|config| config.leaf = true);
    for link in [FROM, OTHER] {
        open_link(&mut engine, link);
    }

    let output = receive(&mut engine, FROM, &enrolment());

    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert!(carried_to(&engine, &output, &enrolment()).is_empty());
}

#[test]
fn a_relayed_operation_waits_for_the_bootstrap_of_its_link_and_leaves_once() {
    let mut engine = engine_with(|_| {});
    open_link(&mut engine, FROM);
    link_up(&mut engine, OTHER, NOW);

    let relayed = receive(&mut engine, FROM, &enrolment());
    assert!(carried_to(&engine, &relayed, &enrolment()).is_empty());

    let released = hear(&mut engine, OTHER, &foreign_fingerprint(1), NOW);
    assert_eq!(carried_to(&engine, &released, &enrolment()), [OTHER]);
}

#[test]
fn a_link_too_narrow_for_the_relayed_operation_is_skipped_without_error() {
    let mut engine = engine_with(|_| {});
    for link in [FROM, OTHER, THIRD] {
        open_link(&mut engine, link);
    }
    engine.set_link_frame_budget(OTHER, FrameBudget(40));

    let output = receive(&mut engine, FROM, &enrolment());

    assert_eq!(carried_to(&engine, &output, &enrolment()), [THIRD]);
}

#[test]
fn every_open_link_gets_the_fingerprint_once_per_period_after_its_bootstrap() {
    let mut engine = engine_with(|_| {});
    open_link(&mut engine, FROM);
    open_link(&mut engine, OTHER);

    assert!(fingerprints_to(&tick(&mut engine, PERIOD - 1)).is_empty());
    assert_eq!(fingerprints_to(&tick(&mut engine, PERIOD)), [FROM, OTHER]);
    assert!(fingerprints_to(&tick(&mut engine, 2 * PERIOD - 1)).is_empty());
    assert_eq!(
        fingerprints_to(&tick(&mut engine, 2 * PERIOD)),
        [FROM, OTHER]
    );
}

#[test]
fn a_leaf_announces_its_fingerprint_too() {
    let mut engine = engine_with(|config| config.leaf = true);
    open_link(&mut engine, FROM);

    assert_eq!(fingerprints_to(&tick(&mut engine, PERIOD)), [FROM]);
}

#[test]
fn a_bootstrapping_link_gets_no_periodic_fingerprint() {
    let mut engine = engine_with(|config| config.parents_retry_delay = Millis(100 * PERIOD));
    link_up(&mut engine, FROM, NOW);
    tick(&mut engine, 0);

    assert!(fingerprints_to(&tick(&mut engine, 3 * PERIOD)).is_empty());
}

#[test]
fn the_periodic_fingerprint_arms_no_deadline() {
    let mut engine = engine_with(|_| {});
    open_link(&mut engine, FROM);

    assert_eq!(engine.next_deadline(), None);
    tick(&mut engine, PERIOD);
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn a_link_narrowed_below_the_fingerprint_is_skipped_without_error() {
    let mut engine = engine_with(|_| {});
    open_link(&mut engine, FROM);
    open_link(&mut engine, OTHER);
    open_link(&mut engine, THIRD);
    engine.set_link_frame_budget(FROM, FrameBudget(34));
    engine.set_link_frame_budget(OTHER, FrameBudget(35));

    assert_eq!(
        fingerprints_to(&tick(&mut engine, PERIOD)),
        [OTHER, THIRD],
        "35 o exactement portent l'empreinte, 34 non"
    );
}

/// L'empreinte que le nœud annonce, qu'un voisin de même registre enverrait.
fn own_fingerprint<Q: Scheduler + Clone>(engine: &mut TestEngine<Q>) -> Frame {
    let frame = link_up(engine, THIRD, NOW);
    // Resté en amorçage, ce lien enverrait `_mx` après ses relances.
    engine
        .handle(Event::LinkDown { link: THIRD })
        .expect("LinkDown");
    frame
}

/// Un nœud sur `FROM` et `OTHER`, qui tient une opération `_mx`, et son empreinte.
fn holding_an_operation(configure: impl FnOnce(&mut EngineConfig)) -> (TestEngine, Frame) {
    let mut engine = engine_with(configure);
    for link in [FROM, OTHER] {
        open_link(&mut engine, link);
    }
    receive(&mut engine, OTHER, &enrolment());
    let own = own_fingerprint(&mut engine);
    (engine, own)
}

/// Instants, en périodes et demi-périodes, où une empreinte différente reçue sur `FROM` fait
/// renvoyer `_mx`, quand elle arrive à chaque demi-période de `halves`.
fn resends_at(
    engine: &mut TestEngine,
    byte: u8,
    halves: std::ops::RangeInclusive<u64>,
) -> Vec<u64> {
    halves
        .filter(|half| {
            let output = hear(
                engine,
                FROM,
                &foreign_fingerprint(byte),
                at(half * PERIOD / 2),
            );
            !carried_to(engine, &output, &enrolment()).is_empty()
        })
        .map(|half| half / 2)
        .collect()
}

#[test]
fn an_equal_fingerprint_is_answered_once_per_link_and_per_period() {
    let (mut engine, own) = holding_an_operation(|_| {});

    assert_eq!(
        fingerprints_to(&hear(&mut engine, FROM, &own, at(0))),
        [FROM]
    );
    assert!(fingerprints_to(&hear(&mut engine, FROM, &own, at(0))).is_empty());
    assert!(fingerprints_to(&hear(&mut engine, FROM, &own, at(PERIOD - 1))).is_empty());
    assert_eq!(
        fingerprints_to(&hear(&mut engine, OTHER, &own, at(PERIOD - 1))),
        [OTHER],
        "chaque lien a sa réponse"
    );
    for period in 1..=12 {
        let reply = hear(&mut engine, FROM, &own, at(period * PERIOD));
        assert_eq!(fingerprints_to(&reply), [FROM], "période {period}");
        assert!(carried_to(&engine, &reply, &enrolment()).is_empty());
    }
}

#[test]
fn a_fingerprint_is_not_answered_in_the_period_of_an_announce() {
    let (mut engine, own) = holding_an_operation(|_| {});
    assert_eq!(fingerprints_to(&tick(&mut engine, PERIOD)), [FROM, OTHER]);

    let soon = hear(&mut engine, FROM, &own, at(2 * PERIOD - 1));
    assert!(fingerprints_to(&soon).is_empty());
    let later = hear(&mut engine, FROM, &own, at(2 * PERIOD));
    assert_eq!(fingerprints_to(&later), [FROM]);
}

#[test]
fn an_answer_stands_for_the_announce_of_its_period() {
    let (mut engine, own) = holding_an_operation(|_| {});
    let answer = hear(&mut engine, FROM, &own, at(PERIOD / 2));
    assert_eq!(fingerprints_to(&answer), [FROM]);

    let announced = tick(&mut engine, PERIOD);
    assert!(!fingerprints_to(&announced).contains(&FROM));
    let early = tick(&mut engine, 3 * PERIOD / 2 - 1);
    assert!(!fingerprints_to(&early).contains(&FROM));
    let due = tick(&mut engine, 3 * PERIOD / 2);
    assert!(fingerprints_to(&due).contains(&FROM));
}

#[test]
fn an_answer_that_the_link_could_not_carry_does_not_count() {
    let (mut engine, own) = holding_an_operation(|_| {});
    engine.set_link_frame_budget(FROM, FrameBudget(34));
    hear(&mut engine, FROM, &own, at(0));
    engine.set_link_frame_budget(FROM, FrameBudget(35));

    assert_eq!(
        fingerprints_to(&hear(&mut engine, FROM, &own, at(1))),
        [FROM]
    );
}

#[test]
fn an_answer_is_allowed_again_when_the_clock_goes_back() {
    let (mut engine, own) = holding_an_operation(|_| {});
    hear(&mut engine, FROM, &own, at(PERIOD));

    let stepped_back = engine
        .handle(Event::FrameReceived {
            from: FROM,
            peer: NodeId([0; 32]),
            frame: own,
            now: HostTime::new(at(PERIOD - 1), Millis(at(PERIOD + 1).0)),
        })
        .expect("réception");

    assert_eq!(fingerprints_to(&stepped_back), [FROM]);
}

#[test]
fn a_fingerprint_heard_on_a_link_narrowed_below_it_is_not_answered_and_is_no_error() {
    let (mut engine, own) = holding_an_operation(|_| {});
    engine.set_link_frame_budget(FROM, FrameBudget(34));

    assert!(fingerprints_to(&hear(&mut engine, FROM, &own, at(0))).is_empty());
}

#[test]
fn a_burst_of_different_fingerprints_is_answered_once_and_sends_the_registry_once() {
    let (mut engine, _) = holding_an_operation(|_| {});

    let outputs: Vec<Output> = (0..50)
        .map(|byte| hear(&mut engine, FROM, &foreign_fingerprint(byte), at(0)))
        .collect();

    let replies: Vec<LinkId> = outputs.iter().flat_map(fingerprints_to).collect();
    let resends: Vec<LinkId> = outputs
        .iter()
        .flat_map(|output| carried_to(&engine, output, &enrolment()))
        .collect();
    assert_eq!((replies, resends), (vec![FROM], vec![FROM]));
}

#[test]
fn a_lasting_gap_sends_the_registry_three_times_a_period_apart_then_spaces_up_to_the_maximum() {
    let (mut engine, _) = holding_an_operation(|_| {});

    assert_eq!(resends_at(&mut engine, 1, 0..=48), [0, 1, 2, 4, 8, 16, 24]);
}

#[test]
fn a_maximum_below_the_period_leaves_the_resends_one_period_apart() {
    let (mut engine, _) =
        holding_an_operation(|config| config.sync_period_max = Millis(PERIOD / 2));

    assert_eq!(resends_at(&mut engine, 1, 0..=8), [0, 1, 2, 3, 4]);
}

#[test]
fn an_equal_fingerprint_ends_the_spacing_but_never_allows_two_resends_in_a_period() {
    let (mut engine, own) = holding_an_operation(|_| {});
    assert_eq!(resends_at(&mut engine, 1, 0..=8), [0, 1, 2, 4]);

    hear(&mut engine, FROM, &own, at(4 * PERIOD));
    let too_soon = hear(
        &mut engine,
        FROM,
        &foreign_fingerprint(2),
        at(5 * PERIOD - 1),
    );
    assert!(carried_to(&engine, &too_soon, &enrolment()).is_empty());
    assert_eq!(resends_at(&mut engine, 2, 10..=18), [5, 6, 7, 9]);
}

#[test]
fn a_new_registry_operation_ends_the_spacing() {
    let (mut engine, _) = holding_an_operation(|_| {});
    assert_eq!(resends_at(&mut engine, 1, 0..=8), [0, 1, 2, 4]);

    let fresh = revocation_op(&signer(TARGET_SEED).public_key(), 5_000, 2_000, Vec::new());
    receive(&mut engine, OTHER, &fresh);

    assert_eq!(resends_at(&mut engine, 1, 10..=16), [5, 6, 7]);
}

#[test]
fn a_replayed_registry_operation_does_not_end_the_spacing() {
    let (mut engine, _) = holding_an_operation(|_| {});
    assert_eq!(resends_at(&mut engine, 1, 0..=8), [0, 1, 2, 4]);

    receive(&mut engine, OTHER, &enrolment());

    assert!(resends_at(&mut engine, 1, 10..=15).is_empty());
}

#[test]
fn a_leaf_answers_a_different_fingerprint_and_sends_the_registry() {
    let (mut engine, _) = holding_an_operation(|config| config.leaf = true);

    let output = hear(&mut engine, FROM, &foreign_fingerprint(1), at(0));

    assert_eq!(fingerprints_to(&output), [FROM]);
    assert_eq!(carried_to(&engine, &output, &enrolment()), [FROM]);
}

#[test]
fn a_lasting_divergence_spaces_a_leafs_sends_like_a_full_nodes() {
    for leaf in [false, true] {
        let (mut engine, _) = holding_an_operation(|config| config.leaf = leaf);

        assert_eq!(
            resends_at(&mut engine, 1, 0..=40),
            [0, 1, 2, 4, 8, 16],
            "feuille : {leaf}"
        );
    }
}

#[test]
fn a_local_registry_write_ends_the_spacing() {
    let mut engine = engine_signed_by(ADMIN_SEED, |_| {});
    open_link(&mut engine, FROM);
    receive(&mut engine, FROM, &enrolment());
    assert_eq!(resends_at(&mut engine, 1, 0..=8), [0, 1, 2, 4]);

    let (entity, payload) = mx_registry::revocation(
        "t1",
        &signer(TARGET_SEED).public_key(),
        Hlc::from_raw(5_000),
    )
    .expect("révocation");
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity,
                priority: Priority::Flash,
                payload,
            },
            now: host(at(4 * PERIOD)),
        })
        .expect("écriture _mx");

    assert_eq!(resends_at(&mut engine, 1, 10..=16), [5, 6, 7]);
}

#[test]
fn a_closed_link_gets_no_periodic_fingerprint() {
    let mut engine = engine_with(|_| {});
    open_link(&mut engine, FROM);
    open_link(&mut engine, OTHER);
    engine
        .handle(Event::LinkDown { link: FROM })
        .expect("LinkDown");

    assert_eq!(fingerprints_to(&tick(&mut engine, PERIOD)), [OTHER]);
}

#[test]
fn a_clock_correction_keeps_the_periods_in_monotonic_time() {
    const HOUR: u64 = 3_600_000;
    for wall in [NOW.0 - HOUR, NOW.0 + HOUR] {
        let (mut engine, _) = holding_an_operation(|_| {});
        hear(&mut engine, FROM, &foreign_fingerprint(1), at(0));
        // Le temps monotone continue, le temps Unix saute d'une heure.
        let corrected =
            |offset: u64| HostTime::new(UnixMillis(wall + offset), Millis(at(offset).0));
        engine.confirm_wall_clock(corrected(1));
        let mut hear_at = |offset: u64| {
            let output = engine
                .handle(Event::FrameReceived {
                    from: FROM,
                    peer: NodeId([0; 32]),
                    frame: foreign_fingerprint(1),
                    now: corrected(offset),
                })
                .expect("réception");
            (
                fingerprints_to(&output),
                carried_to(&engine, &output, &enrolment()),
            )
        };

        assert_eq!(hear_at(PERIOD - 1), (vec![], vec![]), "mur à {wall}");
        assert_eq!(hear_at(PERIOD), (vec![FROM], vec![FROM]), "mur à {wall}");

        let mut tick_at = |offset: u64| {
            let output = engine
                .handle(Event::Tick {
                    now: corrected(offset),
                })
                .expect("Tick");
            fingerprints_to(&output)
        };
        assert_eq!(tick_at(PERIOD), [OTHER], "mur à {wall}");
        assert!(tick_at(2 * PERIOD - 1).is_empty(), "mur à {wall}");
        assert_eq!(tick_at(2 * PERIOD), [FROM, OTHER], "mur à {wall}");
    }
}

#[test]
fn a_clock_correction_keeps_the_periodic_fingerprint_in_monotonic_time() {
    const HOUR: u64 = 3_600_000;
    for wall in [NOW.0 - HOUR, NOW.0 + HOUR] {
        let mut engine = engine_with(|_| {});
        open_link(&mut engine, FROM);
        let corrected =
            |offset: u64| HostTime::new(UnixMillis(wall + offset), Millis(at(offset).0));
        engine.confirm_wall_clock(corrected(1));
        let mut tick_at = |offset: u64| {
            let output = engine
                .handle(Event::Tick {
                    now: corrected(offset),
                })
                .expect("Tick");
            fingerprints_to(&output)
        };

        assert!(tick_at(PERIOD - 1).is_empty(), "mur à {wall}");
        assert_eq!(tick_at(PERIOD), [FROM], "mur à {wall}");
    }
}

#[test]
fn a_periodic_fingerprint_releases_a_neighbour_that_never_heard_the_link_up_one() {
    let mut engine = engine_with(|config| config.parents_retry_delay = Millis(100 * PERIOD));
    let mut neighbour = engine_with(|_| {});
    // Reçue avant l'ouverture du lien : rien n'est retenu pour lui.
    receive(&mut engine, OTHER, &enrolment());
    receive(&mut neighbour, OTHER, &enrolment());
    link_up(&mut engine, FROM, NOW);
    open_link(&mut neighbour, FROM);

    let announced = tick(&mut neighbour, PERIOD);
    let [Action::Send { frame, .. }] = announced.actions.as_slice() else {
        panic!("une empreinte attendue, obtenu {:?}", announced.actions);
    };
    let released = hear(&mut engine, FROM, frame, at(PERIOD));

    assert!(released.actions.is_empty(), "libéré sans envoi de _mx");
    let later = tick(&mut engine, 2 * PERIOD);
    assert_eq!(fingerprints_to(&later), [FROM], "hors amorçage");
}

proptest! {
    /// Les envois de `_mx` sont séparés d'une période au moins. Une `05` suit la précédente d'une
    /// période au moins, ou part avec un envoi accordé, une au plus par envoi. Une feuille parle
    /// et envoie aux mêmes instants.
    #[test]
    fn a_link_gets_one_registry_send_per_period_and_an_extra_fingerprint_only_with_a_send(
        events in proptest::collection::vec((0..2 * PERIOD, 0..3_u8), 1..60),
    ) {
        let mut nodes = [false, true].map(|leaf| holding_an_operation(|config| config.leaf = leaf));
        let mut now = 0;
        let mut spoken = [None, None];
        let mut sent = None;
        for (step, kind) in events {
            now += step;
            let [full, leaf] = nodes.each_mut().map(|(engine, own)| {
                let output = match kind {
                    0 => tick(engine, now),
                    1 => hear(engine, FROM, own, at(now)),
                    _ => hear(engine, FROM, &foreign_fingerprint(1), at(now)),
                };
                let fingerprints = fingerprints_to(&output);
                let fingerprints = fingerprints.iter().filter(|link| **link == FROM).count();
                let carried = carried_to(engine, &output, &enrolment()).contains(&FROM);
                (fingerprints, carried)
            });
            prop_assert!(full.0 <= 1, "deux `05` dans la même sortie");
            prop_assert_eq!(full.0, leaf.0, "la feuille parle aux mêmes instants");
            prop_assert_eq!(full.1, leaf.1, "la feuille envoie aux mêmes instants");
            if full.1 {
                prop_assert!(sent.is_none_or(|last| now - last >= PERIOD), "envois rapprochés");
                sent = Some(now);
            }
            for (side, (fingerprints, _)) in [full, leaf].into_iter().enumerate() {
                if fingerprints == 1 {
                    let apart = spoken[side].is_none_or(|last| now - last >= PERIOD);
                    prop_assert!(apart || full.1, "`05` rapprochée sans envoi accordé");
                    spoken[side] = Some(now);
                }
            }
        }
    }

    /// Deux nœuds dont les `Tick` ont leur phase et leur cadence : chacun continue de recevoir
    /// l'empreinte de l'autre, au plus tard une période et un intervalle de `Tick` après la
    /// précédente.
    #[test]
    fn neither_of_two_neighbours_stops_hearing_the_other(
        phases in [0..PERIOD, 0..PERIOD],
        every in [PERIOD / 4..=PERIOD + PERIOD / 10, PERIOD / 4..=PERIOD + PERIOD / 10],
        latency in 1..PERIOD / 10,
    ) {
        let mut nodes = [engine_with(|_| {}), engine_with(|_| {})];
        for node in &mut nodes {
            open_link(node, FROM);
        }
        let mut next_tick = phases;
        let mut in_flight: Vec<(u64, usize, Frame)> = Vec::new();
        let mut heard = [0, 0];
        let end = 40 * PERIOD;
        // Une empreinte par période et par nœud au plus : au-delà, ils se répondent sans fin.
        let most_deliveries = 2 * (end / PERIOD + 1);
        let mut deliveries = 0;
        // Au plus un tour par `Tick` des deux nœuds et un par livraison.
        let most_turns = 2 * (end / (PERIOD / 4) + 2) + most_deliveries + 2;
        let mut finished = false;
        for _ in 0..most_turns {
            let tick_of = usize::from(next_tick[1] < next_tick[0]);
            let delivery = (0..in_flight.len()).min_by_key(|&index| in_flight[index].0);
            let (now, node, output) = match delivery {
                Some(index) if in_flight[index].0 <= next_tick[tick_of] => {
                    let (now, node, frame) = in_flight.remove(index);
                    deliveries += 1;
                    prop_assert!(
                        deliveries <= most_deliveries,
                        "plus d'une empreinte par période et par nœud"
                    );
                    let silence = now - heard[node];
                    prop_assert!(silence <= PERIOD + every[1 - node] + latency, "{silence}");
                    heard[node] = now;
                    (now, node, hear(&mut nodes[node], FROM, &frame, at(now)))
                }
                _ => {
                    let now = next_tick[tick_of];
                    next_tick[tick_of] += every[tick_of];
                    (now, tick_of, tick(&mut nodes[tick_of], now))
                }
            };
            if now > end {
                finished = true;
                break;
            }
            for action in output.actions {
                if let Action::Send { frame, .. } = action {
                    in_flight.push((now + latency, 1 - node, frame));
                }
            }
        }
        prop_assert!(finished, "l'échange n'atteint pas la fin en {most_turns} tours");
        for last in heard {
            prop_assert!(end - last.min(end) <= 3 * PERIOD);
        }
    }
}

/// Nœud au crédit d'une seule trame qui tient l'opération avant l'ouverture de `FROM` : son envoi
/// complet attend dans la file du lien, puisque la `05` d'ouverture a déjà pris du crédit.
fn blocked_link_owing_the_registry() -> (TestEngine, Frame) {
    blocked_link_owing_the_registry_on(LinkScheduler::default())
}

fn blocked_link_owing_the_registry_on<Q: Scheduler + Clone>(
    scheduler: Q,
) -> (TestEngine<Q>, Frame) {
    let mut engine = engine_scheduled_by(scheduler, NODE_SEED, |config| {
        config.link_credit_frames = NonZeroUsize::new(1);
    });
    open_link(&mut engine, OTHER);
    receive(&mut engine, OTHER, &enrolment());
    let own = own_fingerprint(&mut engine);
    link_up(&mut engine, FROM, NOW);
    hear(&mut engine, FROM, &foreign_fingerprint(1), NOW);
    (engine, own)
}

/// Acquitte `FROM` jusqu'à ce que sa file ne rende plus rien.
fn drain<Q: Scheduler + Clone>(engine: &mut TestEngine<Q>, offset: u64) -> Vec<Output> {
    let mut outputs = Vec::new();
    for _ in 0..64 {
        let output = release(engine, offset);
        if output.actions.is_empty() {
            return outputs;
        }
        outputs.push(output);
    }
    panic!("la file de FROM ne se vide pas");
}

fn release<Q: Scheduler + Clone>(engine: &mut TestEngine<Q>, offset: u64) -> Output {
    engine
        .handle(Event::LinkReady {
            link: FROM,
            bytes: ReleasedBytes(400),
            now: host(at(offset)),
        })
        .expect("LinkReady")
}

fn copies<Q: Scheduler + Clone>(engine: &TestEngine<Q>, outputs: &[Output]) -> usize {
    outputs
        .iter()
        .map(|output| carried_to(engine, output, &enrolment()).len())
        .sum()
}

fn observed_entity(index: u64) -> EntityName {
    format!("/t1/c42/obs/pos/{index}").parse().expect("nom")
}

/// L'empreinte différente reçue à `offset`, puis les acquittements : tout ce qui part ensuite.
fn disagree_then_drain<Q: Scheduler + Clone>(
    engine: &mut TestEngine<Q>,
    offset: u64,
) -> Vec<Output> {
    let heard = hear(engine, FROM, &foreign_fingerprint(1), at(offset));
    let mut outputs = drain(engine, offset);
    outputs.insert(0, heard);
    outputs
}

/// Écrit une observation `Flash` sur une entité neuve ; rend la sortie de l'écriture.
fn observe<Q: Scheduler + Clone>(engine: &mut TestEngine<Q>, index: u64, offset: u64) -> Output {
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: observed_entity(index),
                priority: Priority::Flash,
                payload: Vec::new(),
            },
            now: host(at(offset)),
        })
        .expect("écriture")
}

/// Taille sur le fil de la trame seule par laquelle un envoi complet porte l'opération.
fn operation_frame_len() -> usize {
    let (mut engine, _) = blocked_link_owing_the_registry();
    match drain(&mut engine, 0).remove(0).actions.as_slice() {
        [Action::Send { frame, .. }] => frame.bytes.len(),
        other => panic!("une trame attendue, obtenu {other:?}"),
    }
}

#[test]
fn a_blocked_link_queues_the_registry_once_however_long_the_peer_disagrees() {
    let (mut engine, own) = blocked_link_owing_the_registry();

    for period in 0..1_000 {
        for frame in [own.clone(), foreign_fingerprint(1)] {
            hear(&mut engine, FROM, &frame, at(period * PERIOD));
        }
    }

    let sent = drain(&mut engine, 1_000 * PERIOD);
    assert_eq!(copies(&engine, &sent), 1);
}

#[test]
fn the_wait_before_a_resend_starts_when_the_previous_copy_leaves_the_queue() {
    let (mut engine, _) = blocked_link_owing_the_registry();
    let sent = drain(&mut engine, 5 * PERIOD);
    assert_eq!(copies(&engine, &sent), 1);

    let early = disagree_then_drain(&mut engine, 11 * PERIOD / 2);
    let due = disagree_then_drain(&mut engine, 6 * PERIOD);

    assert_eq!((copies(&engine, &early), copies(&engine, &due)), (0, 1));
}

#[test]
fn a_copy_that_left_a_busy_queue_no_longer_holds_back_the_next_one() {
    let (mut engine, _) = blocked_link_owing_the_registry();
    for index in 0..8 {
        observe(&mut engine, index, 0);
    }
    // La copie sort en tête de file ; des observations restent derrière elle.
    let first = release(&mut engine, 0);
    assert_eq!(copies(&engine, &[first]), 1);

    let sent = disagree_then_drain(&mut engine, PERIOD);

    assert_eq!(copies(&engine, &sent), 1);
}

#[test]
fn a_copy_dropped_by_a_narrower_budget_no_longer_holds_back_the_next_one() {
    let (mut engine, _) = blocked_link_owing_the_registry();
    observe(&mut engine, 0, 0);
    engine.set_link_frame_budget(FROM, FrameBudget(operation_frame_len() - 1));
    let narrowed = release(&mut engine, 0);
    assert_eq!(narrowed.actions.len(), 1, "l'observation seule");
    assert_eq!(copies(&engine, &[narrowed]), 0);
    engine.set_link_frame_budget(FROM, FrameBudget(400));
    // La file n'est jamais vue vide : une observation y entre avant le prochain acquittement.
    observe(&mut engine, 1, 0);

    let sent = disagree_then_drain(&mut engine, PERIOD);

    assert_eq!(copies(&engine, &sent), 1);
}

#[test]
fn a_copy_that_exactly_fits_the_narrowed_budget_is_still_queued() {
    let (mut engine, _) = blocked_link_owing_the_registry();
    drain(&mut engine, 0);
    observe(&mut engine, 0, 0);
    observe(&mut engine, 1, 0);
    hear(&mut engine, FROM, &foreign_fingerprint(1), at(PERIOD));
    engine.set_link_frame_budget(FROM, FrameBudget(operation_frame_len()));
    let narrowed = release(&mut engine, PERIOD);
    assert_eq!(copies(&engine, &[narrowed]), 0, "une observation devant");

    let sent = disagree_then_drain(&mut engine, 3 * PERIOD);

    assert_eq!(copies(&engine, &sent), 1);
}

/// Ordonnanceur qui perd sans le dire la première opération mise en file sur chaque lien.
#[derive(Clone, Default)]
struct LosesFirstOperation {
    inner: LinkScheduler,
    lost: bool,
}

impl Scheduler for LosesFirstOperation {
    fn next_frame_claimed(&self) -> bool {
        self.inner.next_frame_claimed()
    }

    fn enqueue(&mut self, item: Outgoing) {
        if !self.lost && matches!(item, Outgoing::Operation { .. }) {
            self.lost = true;
            return;
        }
        self.inner.enqueue(item);
    }

    fn promote(&mut self, id: &OpId, to: Priority) {
        self.inner.promote(id, to);
    }

    fn next_frame(&mut self, budget_bytes: usize) -> Option<Frame> {
        self.inner.next_frame(budget_bytes)
    }
}

#[test]
fn a_copy_the_scheduler_lost_does_not_hold_back_the_next_one_once_its_queue_is_empty() {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.reconcile = false;
    config.sync_period = Millis(PERIOD);
    let mut engine = Engine::with_policies_and_access(
        MemStore::new(),
        signer(NODE_SEED),
        registry_enrolling(&[]),
        config,
        LosesFirstOperation::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let frame = encode_envelope_frame(&sealed(&enrolment(), ADMIN_SEED), 400).expect("tient");
    let event = |from, frame: &Frame, offset| Event::FrameReceived {
        from,
        peer: NodeId([0; 32]),
        frame: frame.clone(),
        now: host(at(offset)),
    };
    engine.handle(event(OTHER, &frame, 0)).expect("réception");
    engine
        .handle(Event::LinkUp {
            link: FROM,
            now: host(NOW),
        })
        .expect("LinkUp");
    let lost = engine
        .handle(event(FROM, &foreign_fingerprint(1), 0))
        .expect("réception");
    assert!(lost.actions.is_empty(), "la copie s'est perdue");

    let again = engine
        .handle(event(FROM, &foreign_fingerprint(1), PERIOD))
        .expect("réception");

    assert_eq!(fingerprints_to(&again), [FROM]);
    assert_eq!(again.actions.len(), 2, "la réponse 05 et la copie");
}

/// Deux nœuds sur un lien sérialisé à 1 kbit/s, soit 8 ms par octet, `a` tenant `count`
/// opérations `_mx`. Rend les octets de `a` vers `b` et le nombre d'opérations reçues par `b`.
fn over_a_one_kbit_link(count: u8, duration: u64) -> (usize, usize) {
    let mut nodes = [0x09, 0x0a].map(|seed| {
        engine_signed_by([seed; 32], |config| {
            config.link_credit_frames = EngineConfig::default().link_credit_frames;
            config.sync_period = EngineConfig::default().sync_period;
            config.sync_period_max = EngineConfig::default().sync_period_max;
        })
    });
    for index in 0..count {
        let mut key = [0x77; 32];
        key[0] = index;
        let op = enrolment_op(&signer(key).public_key(), 1_000 + u64::from(index));
        receive(&mut nodes[0], OTHER, &op);
    }
    let mut queues: [VecDeque<Frame>; 2] = Default::default();
    let mut in_flight: [Option<(u64, Frame)>; 2] = [None, None];
    let (mut bytes, mut received) = (0, 0);
    for ms in (0..duration).step_by(8) {
        for side in 0..2 {
            let now = host(at(ms));
            let mut outputs = Vec::new();
            if ms == 0 {
                let up = nodes[side].handle(Event::LinkUp { link: FROM, now });
                outputs.push((side, up.expect("LinkUp")));
            }
            if ms % 1_000 == 0 {
                outputs.push((side, tick(&mut nodes[side], ms)));
            }
            if let Some((_, frame)) = in_flight[side].take_if(|(due, _)| *due <= ms) {
                let len = ReleasedBytes(frame.bytes.len());
                let ready = nodes[side].handle(Event::LinkReady {
                    link: FROM,
                    bytes: len,
                    now,
                });
                outputs.push((side, ready.expect("LinkReady")));
                let heard = hear(&mut nodes[1 - side], FROM, &frame, at(ms));
                if side == 0 {
                    received += heard
                        .ingestions
                        .iter()
                        .filter(|ingestion| matches!(ingestion, Ingestion::Inserted(_)))
                        .count();
                }
                outputs.push((1 - side, heard));
            }
            for (from, output) in outputs {
                for action in output.actions {
                    if let Action::Send { to: FROM, frame } = action {
                        queues[from].push_back(frame);
                    }
                }
            }
        }
        for side in 0..2 {
            if in_flight[side].is_some() {
                continue;
            }
            if let Some(frame) = queues[side].pop_front() {
                if side == 0 {
                    bytes += frame.bytes.len();
                }
                in_flight[side] = Some((ms + 8 * frame.bytes.len() as u64, frame));
            }
        }
    }
    (bytes, received)
}

#[test]
fn over_a_one_kbit_link_the_registry_crosses_once() {
    let (bytes, received) = over_a_one_kbit_link(100, 400_000);

    assert_eq!(received, 100);
    // Base avant #453 : 15 985 o.
    assert!(bytes <= 18_000, "{bytes} o");
}

#[test]
fn with_a_null_sync_period_two_neighbours_stop_answering_each_other() {
    let mut nodes = [0x09, 0x0a]
        .map(|seed| engine_signed_by([seed; 32], |config| config.sync_period = Millis(0)));
    let [first, second] = [0, 1].map(|side: usize| link_up(&mut nodes[side], FROM, NOW));
    // Une empreinte doublée par le lien appelle une première réponse, hors amorçage.
    let mut queue = VecDeque::from([(1, first.clone()), (0, second), (1, first)]);

    for offset in 1..=20 {
        let Some((to, frame)) = queue.pop_front() else {
            assert!(fingerprints_to(&tick(&mut nodes[0], offset * PERIOD)).is_empty());
            return;
        };
        for action in hear(&mut nodes[to], FROM, &frame, at(offset)).actions {
            if let Action::Send { frame, .. } = action {
                queue.push_back((1 - to, frame));
            }
        }
    }
    panic!("les empreintes tournent encore : {}", queue.len());
}

#[test]
fn with_a_null_sync_period_two_neighbours_with_different_registries_stop_answering() {
    let mut nodes = [0x09, 0x0a]
        .map(|seed| engine_signed_by([seed; 32], |config| config.sync_period = Millis(0)));
    receive(&mut nodes[0], OTHER, &enrolment());
    let [first, second] = [0, 1].map(|side: usize| link_up(&mut nodes[side], FROM, NOW));
    let mut queue = VecDeque::from([(1, first.clone()), (0, second), (1, first)]);

    for offset in 1..=20 {
        let Some((to, frame)) = queue.pop_front() else {
            return;
        };
        for action in hear(&mut nodes[to], FROM, &frame, at(offset)).actions {
            // `_mx` se perd en route : les registres restent différents.
            if let Action::Send { frame, .. } = action {
                if matches!(decode_frame(&frame), Ok(FrameBody::RegistryFingerprint(_))) {
                    queue.push_back((1 - to, frame));
                }
            }
        }
    }
    panic!("les empreintes tournent encore : {}", queue.len());
}

#[test]
fn a_fingerprint_granting_a_registry_send_is_answered_even_after_a_periodic_one() {
    for leaf in [false, true] {
        let (mut engine, _) = holding_an_operation(|config| config.leaf = leaf);
        assert_eq!(fingerprints_to(&tick(&mut engine, PERIOD)), [FROM, OTHER]);

        let output = hear(&mut engine, FROM, &foreign_fingerprint(1), at(PERIOD + 1));

        assert_eq!(fingerprints_to(&output), [FROM], "B leaf : {leaf}");
        let carried = carried_to(&engine, &output, &enrolment());
        assert_eq!(carried, [FROM], "B leaf : {leaf}");

        let again = hear(&mut engine, FROM, &foreign_fingerprint(1), at(PERIOD + 2));
        assert!(fingerprints_to(&again).is_empty(), "un seul par envoi");
    }
}

#[test]
fn with_a_null_sync_period_every_different_fingerprint_sends_the_registry_again() {
    let (mut engine, _) = holding_an_operation(|config| config.sync_period = Millis(0));

    for byte in 1..=3 {
        let output = hear(&mut engine, FROM, &foreign_fingerprint(byte), at(0));
        assert_eq!(
            carried_to(&engine, &output, &enrolment()),
            [FROM],
            "empreinte {byte} au même instant"
        );
    }
}

#[test]
fn a_registry_operation_admitted_after_waiting_for_its_parent_is_relayed() {
    let mut engine = engine_with(|_| {});
    for link in [FROM, OTHER] {
        open_link(&mut engine, link);
    }
    let parent = enrolment();
    let (entity, payload) =
        mx_registry::enrolment("t1", &signer(TARGET_SEED).public_key()).expect("enrôlement");
    let child = Operation::new(
        entity,
        vec![op_id(&parent)],
        Hlc::from_raw(2_000),
        parent.author(),
        Priority::Flash,
        payload,
    )
    .expect("state");
    let waiting = receive(&mut engine, FROM, &child);
    assert!(matches!(
        waiting.ingestions.as_slice(),
        [Ingestion::AwaitingParents { .. }]
    ));
    assert!(carried_to(&engine, &waiting, &child).is_empty());

    let output = receive(&mut engine, FROM, &parent);

    assert_eq!(carried_to(&engine, &output, &child), [OTHER]);
}

/// Ordonnanceur qui ajoute à la première trame qu'il rend un indice de nom illisible.
#[derive(Clone, Default)]
struct SpoilsFirstFrame {
    inner: LinkScheduler,
    spoiled: bool,
}

impl Scheduler for SpoilsFirstFrame {
    fn next_frame_claimed(&self) -> bool {
        self.inner.next_frame_claimed()
    }

    fn enqueue(&mut self, item: Outgoing) {
        self.inner.enqueue(item);
    }

    fn promote(&mut self, id: &OpId, to: Priority) {
        self.inner.promote(id, to);
    }

    fn next_frame(&mut self, budget_bytes: usize) -> Option<Frame> {
        let mut frame = self.inner.next_frame(budget_bytes)?;
        if !std::mem::replace(&mut self.spoiled, true) {
            if let Some((&tag, body)) = frame.bytes.split_first() {
                if tag != TYPE_COMPOSITE {
                    let len = u16::try_from(body.len()).expect("courte").to_be_bytes();
                    frame.bytes = [&[TYPE_COMPOSITE, tag][..], &len, body].concat();
                }
            }
            frame.bytes.extend([TYPE_NAME_HINT, 0, 1, 0xff]);
        }
        Some(frame)
    }
}

#[test]
fn a_sent_frame_without_reconciliation_message_is_noted_without_being_decoded() {
    let (mut engine, _) = blocked_link_owing_the_registry_on(SpoilsFirstFrame::default());
    for index in 0..8 {
        observe(&mut engine, index, 0);
    }
    // La copie sort en tête de file, avec l'élément illisible ; des observations restent derrière.
    let first = release(&mut engine, 0);
    let [Action::Send { frame, .. }] = first.actions.as_slice() else {
        panic!("une trame attendue, obtenu {:?}", first.actions);
    };
    assert!(decode_frame(frame).is_err(), "la trame ne se décode pas");

    let sent = disagree_then_drain(&mut engine, PERIOD);

    assert_eq!(
        copies(&engine, &sent),
        1,
        "la copie partie ne retient plus la suivante"
    );
}
