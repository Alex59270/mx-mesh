//! Relance sur réception : un voisin qui se fait de nouveau entendre rouvre l'échange.

use core::num::NonZeroUsize;
use std::collections::VecDeque;

use mx_core::{Hlc, Millis, NodeId, Operation, Priority};
use mx_engine::{
    encode_envelope_frame, encode_registry_fingerprint_frame, Engine, Event, FrameBody, HostTime,
    LinkId, Output, ReleasedBytes,
};
use mx_ports::{AllowAll, Frame, LocalWrite, Signer, Store};
use mx_registry::RegistryFingerprint;
use mx_store_mem::MemStore;

use crate::link_restored::{
    after, clock, deadline, engine, kinds, link_up, open, receive, restore, send, tick,
    tick_skewed, write, TestEngine, LINK, PEER_SEED,
};
use crate::support::{
    enrolment_op, name, obs_at, registry_enrolling, sealed, set, signer, state_at, ADMIN_SEED,
    REFERENCE_HLC,
};

const RESTORED: [&str; 2] = ["empreinte", "sync"];
const NOTHING: [&str; 0] = [];

fn config() -> mx_engine::EngineConfig {
    let mut config = mx_engine::EngineConfig::default();
    // Aucun `LinkReady` dans ces essais : un crédit s'épuiserait.
    config.link_credit_frames = None;
    // Aucune réconciliation périodique : ce qui part vient de la relance.
    config.sync_period = Millis(3_600_000);
    config
}

/// Lien ouvert à `T0`, réglé, première session de réconciliation partie.
fn linked(auto: bool) -> TestEngine {
    let mut engine = engine(config());
    engine.set_link_auto_restore(LINK, auto);
    assert_eq!(kinds(&open(&mut engine)), ["sync"]);
    engine
}

/// Trame d'une `obs` valide du voisin ; `n` distingue les opérations.
fn op(n: u64) -> Frame {
    let obs = obs_at(PEER_SEED, "/t1/c42/obs/track/p", REFERENCE_HLC + n, vec![1]);
    encode_envelope_frame(&sealed(&obs, PEER_SEED), 1_200).expect("tient")
}

fn hears(engine: &mut TestEngine, n: u64, ms: u64) -> Vec<&'static str> {
    kinds(&receive(engine, op(n), ms))
}

#[test]
fn the_first_operation_after_a_cut_restores_the_exchange_without_the_host() {
    let mut engine = linked(true);
    assert_eq!(hears(&mut engine, 0, 1_000), NOTHING);
    // Coupure de 5 s : rien du voisin.
    assert_eq!(hears(&mut engine, 1, 6_000), RESTORED);
    assert_eq!(hears(&mut engine, 2, 6_100), NOTHING);
}

#[test]
fn three_seconds_without_an_operation_are_needed() {
    for (silence, expected) in [
        (2_900, &NOTHING[..]),
        (2_999, &NOTHING[..]),
        (3_000, &RESTORED[..]),
        (3_100, &RESTORED[..]),
    ] {
        let mut engine = linked(true);
        hears(&mut engine, 0, 1_000);
        assert_eq!(
            hears(&mut engine, 1, 1_000 + silence),
            expected,
            "{silence} ms"
        );
    }
}

#[test]
fn a_neighbor_never_heard_is_silent_since_the_link_opened() {
    let mut early = linked(true);
    assert_eq!(hears(&mut early, 0, 2_999), NOTHING);
    let mut late = linked(true);
    assert_eq!(hears(&mut late, 0, 3_000), RESTORED);
}

#[test]
fn a_replayed_or_parentless_operation_is_heard_too() {
    let mut engine = linked(true);
    hears(&mut engine, 0, 1_000);
    assert_eq!(hears(&mut engine, 0, 4_000), RESTORED, "rejouée");
    // Un écart de 3 s est connu : il en faut 6 de plus.

    let orphan = state_at(
        PEER_SEED,
        "/t1/c42/state/alert/1",
        REFERENCE_HLC + 9,
        vec![mx_core::OpId([7; 32])],
        b"v".to_vec(),
    );
    let frame = encode_envelope_frame(&sealed(&orphan, PEER_SEED), 1_200).expect("tient");
    let kinds = kinds(&receive(&mut engine, frame, 10_000));
    assert!(kinds.starts_with(&["empreinte"]), "{kinds:?}");
}

#[test]
fn what_is_refused_or_is_no_operation_restores_nothing_and_does_not_break_the_silence() {
    let mut engine = linked(true);
    let fingerprint = {
        let mut other = linked(false);
        crate::link_restored::frames(&restore(&mut other, 100)).remove(0)
    };
    hears(&mut engine, 0, 1_000);
    // Une obs datée de 20 min en avance est refusée.
    let ahead = REFERENCE_HLC + ((1_200_000) << 16);
    let refused = obs_at(PEER_SEED, "/t1/c42/obs/track/q", ahead, vec![1]);
    let refused = encode_envelope_frame(&sealed(&refused, PEER_SEED), 1_200).expect("tient");
    let output = receive(&mut engine, refused, 4_500);
    assert!(
        matches!(output.ingestions[..], [mx_engine::Ingestion::Refused(_)]),
        "{output:?}"
    );
    assert_eq!(kinds(&output), NOTHING);
    // Un auteur inconnu : la trame attend, elle n'est pas vérifiée.
    let stranger = [0x77; 32];
    let forged = obs_at(stranger, "/t1/c42/obs/track/p", REFERENCE_HLC + 5, vec![1]);
    let unverified = encode_envelope_frame(&sealed(&forged, stranger), 1_200).expect("tient");
    let output = receive(&mut engine, unverified, 4_600);
    assert!(!kinds(&output).contains(&"empreinte"), "{output:?}");
    let reply = kinds(&receive(&mut engine, fingerprint, 5_000));
    assert!(!reply.contains(&"sync"), "{reply:?}");
    // Le refus de 4,5 s n'a pas rompu le silence commencé à 1 s.
    assert_eq!(hears(&mut engine, 1, 5_100), RESTORED);
}

#[test]
fn a_session_message_restores_nothing() {
    let mut peer = linked(false);
    let session = crate::link_restored::frames(&restore(&mut peer, 100)).remove(1);
    assert!(matches!(
        mx_engine::decode_frame(&session),
        Ok(FrameBody::Sync(_))
    ));
    let mut engine = linked(true);
    hears(&mut engine, 0, 1_000);
    let reply = kinds(&receive(&mut engine, session, 9_000));
    assert!(!reply.contains(&"empreinte"), "{reply:?}");
}

#[test]
fn a_link_not_set_or_set_back_restores_nothing() {
    let mut undeclared = linked(false);
    assert_eq!(hears(&mut undeclared, 0, 20_000), NOTHING);
    let mut radio = linked(true);
    radio.set_link_auto_restore(LINK, false);
    assert_eq!(hears(&mut radio, 0, 20_000), NOTHING);
    let mut other = linked(false);
    other.set_link_auto_restore(LinkId(9), true);
    assert_eq!(hears(&mut other, 0, 20_000), NOTHING);
}

#[test]
fn the_setting_survives_link_down() {
    let mut engine = linked(true);
    send(&mut engine, Event::LinkDown { link: LINK });
    let now = after(10_000);
    let up = send(&mut engine, Event::LinkUp { link: LINK, now });
    let fingerprint = crate::link_restored::frames(&up).remove(0);
    receive(&mut engine, fingerprint, 10_000);
    assert_eq!(hears(&mut engine, 0, 12_999), NOTHING);
    assert_eq!(hears(&mut engine, 1, 16_000), RESTORED);
}

#[test]
fn the_host_request_and_the_reception_share_the_one_per_second_bound() {
    let mut engine = linked(true);
    hears(&mut engine, 0, 1_000);
    assert_eq!(kinds(&restore(&mut engine, 4_000)), RESTORED);
    assert_eq!(hears(&mut engine, 1, 4_500), NOTHING);
    assert_eq!(deadline(&engine), Some(5_000));
    assert_eq!(kinds(&tick(&mut engine, 5_000)), RESTORED);

    // Un écart de 3,5 s est connu : il en faut 7.
    assert_eq!(hears(&mut engine, 2, 12_000), RESTORED);
    assert_eq!(restore(&mut engine, 12_500), Output::default());
}

#[test]
fn the_silence_is_counted_on_the_monotonic_clock() {
    let mut engine = linked(true);
    hears(&mut engine, 0, 1_000);
    tick_skewed(&mut engine, 60_000, 1_100);
    let jumped: HostTime = clock(60_100, 1_200);
    let early = send(
        &mut engine,
        Event::FrameReceived {
            from: LINK,
            peer: crate::link_restored::peer(),
            frame: op(1),
            now: jumped,
        },
    );
    assert_eq!(kinds(&early), NOTHING, "saut en avant");
    // L'horloge murale revient en arrière ; 3 s de monotone ont passé.
    let back = clock(1_300, 4_200);
    let late = send(
        &mut engine,
        Event::FrameReceived {
            from: LINK,
            peer: crate::link_restored::peer(),
            frame: op(2),
            now: back,
        },
    );
    assert_eq!(kinds(&late), RESTORED, "saut en arrière");
}

/// Une opération du voisin à chaque instant de `at` ; dit à chacun s'il a relancé.
fn restorations(at: &[u64]) -> Vec<bool> {
    let mut engine = linked(true);
    (0..)
        .zip(at)
        .map(|(n, ms)| kinds(&receive(&mut engine, op(n), *ms)).contains(&"empreinte"))
        .collect()
}

/// Les instants qui suivent une première opération à 100 ms puis les écarts `gaps`.
fn after_gaps(gaps: &[u64]) -> Vec<u64> {
    let mut at = 100;
    let mut times = vec![at];
    for gap in gaps {
        at += gap;
        times.push(at);
    }
    times
}

/// Vrai si le dernier des écarts `gaps` relance.
fn last_restores(gaps: &[u64]) -> bool {
    restorations(&after_gaps(gaps)).last() == Some(&true)
}

#[test]
fn a_regular_rhythm_restores_nothing_once_one_gap_is_known() {
    for every in [4_000, 10_000, 30_000] {
        let seen = restorations(&after_gaps(&[every; 8]));
        assert_eq!(seen[..2], [false, true], "{every} ms : premier silence");
        assert!(!seen[2..].contains(&true), "{every} ms : {seen:?}");
    }
}

#[test]
fn a_silence_must_last_twice_the_longer_of_the_two_known_gaps() {
    assert!(!last_restores(&[2_000, 3_999]));
    assert!(last_restores(&[2_000, 4_000]));
    for known in [[2_000, 5_000], [5_000, 2_000]] {
        assert!(!last_restores(&[known[0], known[1], 9_999]), "{known:?}");
        assert!(last_restores(&[known[0], known[1], 10_000]), "{known:?}");
    }
    // Sous 3 s, le double d'un écart court ne suffit pas.
    assert!(!last_restores(&[1_200, 2_900]));
}

#[test]
fn gaps_under_a_second_are_a_burst_and_are_ignored() {
    // Deux écarts d'une seconde font oublier celui de 4 s.
    assert!(last_restores(&[4_000, 1_000, 1_000, 3_000]));
    // Deux écarts de 999 ms ne font rien oublier.
    assert!(!last_restores(&[4_000, 999, 999, 7_999]));
    assert!(last_restores(&[4_000, 999, 999, 8_000]));
}

#[test]
fn the_gap_of_a_cut_is_forgotten_after_two_ordinary_gaps() {
    assert!(last_restores(&[2_000, 2_000, 20_000]));
    assert!(!last_restores(&[2_000, 20_000, 2_000, 8_000]));
    assert!(last_restores(&[2_000, 20_000, 2_000, 2_000, 4_000]));
}

#[test]
fn a_neighbor_that_slows_down_then_speeds_up_is_learnt_again() {
    let at = after_gaps(&[4_000, 4_000, 20_000, 20_000, 20_000, 4_000, 4_000, 8_000]);
    assert_eq!(
        restorations(&at),
        [false, true, false, true, false, false, false, false, true]
    );
}

#[test]
fn a_second_cut_close_to_the_first_waits_for_the_periodic_exchange() {
    // Limite acceptée : 7 s ne font pas deux fois les 10 s de la coupure précédente.
    let at = after_gaps(&[4_000, 4_000, 10_000, 4_000, 7_000]);
    assert_eq!(restorations(&at), [false, true, false, true, false, false]);
}

/// Les trames de réconciliation de `output`.
fn requests(output: &Output) -> Vec<Frame> {
    crate::link_restored::frames(output)
        .into_iter()
        .filter(|frame| matches!(mx_engine::decode_frame(frame), Ok(FrameBody::Sync(_))))
        .collect()
}

/// Lien réglé et la requête de l'ouverture, restée sans réponse.
fn unanswered() -> (TestEngine, Vec<Frame>) {
    let mut engine = engine(config());
    engine.set_link_auto_restore(LINK, true);
    let first = requests(&open(&mut engine));
    assert_eq!(first.len(), 1);
    (engine, first)
}

#[test]
fn an_unanswered_request_is_sent_again_and_not_replaced() {
    let (mut engine, first) = unanswered();
    assert_eq!(requests(&receive(&mut engine, op(0), 3_000)), first);
    // L'appel de l'hôte, lui, ouvre une session neuve.
    let asked = requests(&restore(&mut engine, 5_000));
    assert_eq!(asked.len(), 1);
    assert_ne!(asked, first);
}

/// Cinq silences d'au moins 3 s, chacun après deux écarts d'une seconde.
fn five_silences(engine: &mut TestEngine) -> Vec<Vec<Frame>> {
    (0..5)
        .map(|n| {
            let start = n * 5_500;
            let sent = requests(&receive(engine, op(3 * n), start + 3_500));
            receive(engine, op(3 * n + 1), start + 4_500);
            receive(engine, op(3 * n + 2), start + 5_500);
            sent
        })
        .collect()
}

#[test]
fn an_unanswered_request_is_sent_again_four_times_at_most() {
    let (mut engine, first) = unanswered();
    let sent = five_silences(&mut engine);
    assert_eq!(sent[..4], vec![first; 4]);
    assert_eq!(sent[4], Vec::<Frame>::new());
    // Au-delà, la relance dit encore l'empreinte, et l'appel de l'hôte rouvre toujours.
    assert_eq!(kinds(&receive(&mut engine, op(99), 40_000)), ["empreinte"]);
    assert_eq!(kinds(&restore(&mut engine, 42_000)), RESTORED);
}

#[test]
fn a_postponed_automatic_restoration_resends_unless_the_host_asked_too() {
    for host_asks in [false, true] {
        let (mut engine, _) = unanswered();
        let asked = requests(&restore(&mut engine, 2_600));
        assert_eq!(requests(&receive(&mut engine, op(0), 3_000)), vec![]);
        if host_asks {
            // Une seconde demande de l'hôte n'efface pas la première.
            assert_eq!(restore(&mut engine, 3_100), Output::default());
            assert_eq!(restore(&mut engine, 3_200), Output::default());
        }
        let later = requests(&tick(&mut engine, 3_600));
        assert_eq!(later.len(), 1);
        assert_eq!(later == asked, !host_asks, "hôte : {host_asks}");
    }
}

/// Deux moteurs sur un lien d'aller `latency`, relance allumée des deux côtés.
struct Delayed {
    nodes: [TestEngine; 2],
    queue: VecDeque<(u64, usize, Frame)>,
    latency: u64,
}

const SEEDS: [[u8; 32]; 2] = [[0x09; 32], PEER_SEED];

impl Delayed {
    fn new(latency: u64) -> Self {
        let keys = SEEDS.map(|seed| signer(seed).public_key());
        let nodes = SEEDS.map(|seed| {
            let mut config = mx_engine::EngineConfig::default();
            config.link_credit_frames = None;
            let mut engine = Engine::with_access(
                MemStore::new(),
                signer(seed),
                registry_enrolling(&keys),
                config,
                mx_custody::StaticPolicy::unsecured(),
                AllowAll,
            );
            engine.set_link_auto_restore(LINK, true);
            engine
        });
        Self {
            nodes,
            queue: VecDeque::new(),
            latency,
        }
    }

    fn handle(&mut self, side: usize, event: Event, ms: u64, cut: bool) {
        let output = send(&mut self.nodes[side], event);
        if !cut {
            let at = ms + self.latency;
            let sent = crate::link_restored::frames(&output);
            self.queue
                .extend(sent.into_iter().map(|frame| (at, 1 - side, frame)));
        }
    }

    fn write(&mut self, side: usize, entity: &str, ms: u64, cut: bool) {
        self.write_as(side, entity, Priority::Routine, vec![7; 40], ms, cut);
    }

    fn write_as(
        &mut self,
        side: usize,
        entity: &str,
        priority: Priority,
        payload: Vec<u8>,
        ms: u64,
        cut: bool,
    ) {
        let write = LocalWrite {
            entity: name(entity),
            priority,
            payload,
        };
        let now = after(ms);
        self.handle(side, Event::LocalWrite { write, now }, ms, cut);
    }

    fn step(&mut self, ms: u64, cut: bool) {
        for side in [0, 1] {
            let now = after(ms);
            self.handle(side, Event::Tick { now }, ms, cut);
        }
        while self.queue.front().is_some_and(|(at, _, _)| *at <= ms) {
            let Some((_, side, frame)) = self.queue.pop_front() else {
                return;
            };
            let peer = NodeId(signer(SEEDS[1 - side]).public_key().0);
            let event = Event::FrameReceived {
                from: LINK,
                peer,
                frame,
                now: after(ms),
            };
            self.handle(side, event, ms, cut);
        }
    }
}

/// Les deux côtés écrivent toutes les `every` ms ; une coupure de 10 s à partir de 60 s, pendant
/// laquelle chacun écrit une entité de plus. Vrai si les deux arrivent 400 s au plus après.
fn catches_up(latency: u64, every: u64) -> bool {
    let mut pair = Delayed::new(latency);
    for side in [0, 1] {
        let now = after(0);
        pair.handle(side, Event::LinkUp { link: LINK, now }, 0, false);
    }
    let missed = ["/t1/c42/obs/track/x0", "/t1/c42/obs/track/x1"];
    (1..4_700_u64).any(|turn| {
        let ms = turn * 100;
        let cut = (60_000..70_000).contains(&ms);
        for (side, entity) in missed.iter().enumerate() {
            if ms % every == 100 * side as u64 {
                pair.write(side, &format!("/t1/c42/obs/track/live{side}"), ms, cut);
            }
            if ms == 65_000 {
                pair.write(side, entity, ms, cut);
            }
        }
        pair.step(ms, cut);
        ms > 70_000
            && missed.iter().enumerate().all(|(side, entity)| {
                let held = pair.nodes[1 - side].store().latest_obs(&name(entity));
                held.expect("lu").is_some()
            })
    })
}

#[test]
fn a_link_of_five_seconds_one_way_still_catches_up_while_both_sides_write() {
    for every in [3_500, 4_000] {
        assert!(catches_up(5_000, every), "toutes les {every} ms");
    }
}

#[test]
fn a_link_of_eight_seconds_one_way_still_catches_up_while_both_sides_write() {
    for every in [3_500, 4_000] {
        assert!(catches_up(8_000, every), "toutes les {every} ms");
    }
}

/// Aller de 50 ms, l'autre côté écrit chaque seconde, coupure de 62 à 67 s. A écrit une alerte
/// `Flash` à 66,5 s, après avoir envoyé ou non une requête que la coupure a perdue. Rend le temps
/// entre la fin de la coupure et l'arrivée de l'alerte chez B.
fn alert_delay_after_a_cut(request_lost_in_the_cut: bool) -> u64 {
    let mut pair = Delayed::new(50);
    for side in [0, 1] {
        let now = after(0);
        pair.handle(side, Event::LinkUp { link: LINK, now }, 0, false);
    }
    let alert = "/t1/c42/obs/alert/x";
    // Borne : 100 s de temps simulé.
    for turn in 1..2_000_u64 {
        let ms = turn * 50;
        let cut = (62_000..67_000).contains(&ms);
        if ms % 1_000 == 0 {
            pair.write(1, "/t1/c42/obs/track/live", ms, cut);
        }
        if request_lost_in_the_cut && ms == 64_000 {
            let now = after(ms);
            pair.handle(0, Event::LinkRestored { link: LINK, now }, ms, cut);
        }
        if ms == 66_500 {
            let write = LocalWrite {
                entity: name(alert),
                priority: Priority::Flash,
                payload: vec![7; 40],
            };
            let now = after(ms);
            pair.handle(0, Event::LocalWrite { write, now }, ms, cut);
        }
        pair.step(ms, cut);
        if pair.nodes[1]
            .store()
            .latest_obs(&name(alert))
            .expect("lu")
            .is_some()
        {
            return ms - 67_000;
        }
    }
    panic!("l'alerte n'est jamais arrivée");
}

#[test]
fn an_alert_written_after_the_lost_request_does_not_wait_for_the_periodic_exchange() {
    for request_lost in [true, false] {
        let delay = alert_delay_after_a_cut(request_lost);
        assert!(delay < 2_000, "{request_lost} : {delay} ms");
    }
}

/// Trame d'une alerte `Flash` du voisin ; `n` distingue les opérations.
fn alert(n: u64) -> Frame {
    let op = Operation::new(
        name("/t1/c42/obs/alert/p"),
        Vec::new(),
        Hlc::from_raw(REFERENCE_HLC + n),
        signer(PEER_SEED).public_key(),
        Priority::Flash,
        vec![1],
    )
    .expect("obs sans parent");
    encode_envelope_frame(&sealed(&op, PEER_SEED), 1_200).expect("tient")
}

fn write_alert(engine: &mut TestEngine, ms: u64) {
    write(engine, "/t1/c42/obs/alert/mine", Priority::Flash, ms);
}

/// Les messages de réconciliation de `output`, seuls ou dans une trame composite.
fn messages(output: &Output) -> Vec<mx_ports::SyncMessage> {
    crate::link_restored::frames(output)
        .iter()
        .flat_map(
            |frame| match mx_engine::decode_frame(frame).expect("trame") {
                FrameBody::Composite(items) => items,
                body => vec![body],
            },
        )
        .filter_map(|body| match body {
            FrameBody::Sync(message) => Some(message),
            _ => None,
        })
        .collect()
}

/// Vrai si `sent` est une seule requête, et pas celle de `old`.
fn is_a_new_request(sent: &[Frame], old: &[Frame]) -> bool {
    sent.len() == 1 && sent != old
}

#[test]
fn an_alert_written_since_the_unanswered_request_replaces_it() {
    let (mut engine, first) = unanswered();
    write_alert(&mut engine, 1_000);
    let sent = requests(&receive(&mut engine, op(0), 3_000));
    assert!(is_a_new_request(&sent, &first), "{sent:?}");
}

#[test]
fn an_alert_received_since_the_unanswered_request_replaces_it() {
    let (mut engine, first) = unanswered();
    let sent = requests(&receive(&mut engine, alert(0), 3_000));
    assert!(is_a_new_request(&sent, &first), "à la relance : {sent:?}");

    let (mut engine, first) = unanswered();
    assert_eq!(requests(&receive(&mut engine, alert(0), 1_000)), vec![]);
    let sent = requests(&receive(&mut engine, op(1), 4_500));
    assert!(is_a_new_request(&sent, &first), "avant : {sent:?}");
}

#[test]
fn a_routine_write_leaves_the_unanswered_request_to_be_sent_again() {
    let (mut engine, first) = unanswered();
    write(
        &mut engine,
        "/t1/c42/obs/track/mine",
        Priority::Routine,
        1_000,
    );
    let sent = messages(&receive(&mut engine, op(0), 3_000));
    let first: Vec<_> = first
        .iter()
        .map(|frame| match mx_engine::decode_frame(frame) {
            Ok(FrameBody::Sync(message)) => message,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(sent, first);
}

#[test]
fn a_request_still_queued_is_not_replaced_after_an_alert() {
    let [control, restored] = [false, true].map(|restored| {
        let mut config = config();
        config.link_credit_frames = NonZeroUsize::new(1);
        let mut engine = engine(config);
        engine.set_link_auto_restore(LINK, true);
        // L'empreinte prend le seul crédit : la requête reste en file.
        assert_eq!(requests(&open(&mut engine)), vec![]);
        write_alert(&mut engine, 1_000);
        if restored {
            assert_eq!(messages(&receive(&mut engine, op(0), 3_000)), vec![]);
        }
        let ready = Event::LinkReady {
            link: LINK,
            bytes: ReleasedBytes(100_000),
            now: after(3_100),
        };
        messages(&send(&mut engine, ready))
    });
    assert_eq!(control.len(), 1);
    assert_eq!(restored, control);
}

#[test]
fn an_alert_replaces_a_request_whose_four_resends_are_spent() {
    let (mut engine, first) = unanswered();
    five_silences(&mut engine);
    write_alert(&mut engine, 30_000);
    let sent = requests(&receive(&mut engine, op(99), 40_000));
    assert!(is_a_new_request(&sent, &first), "{sent:?}");
}

#[test]
fn a_replayed_alert_leaves_the_unanswered_request_to_be_sent_again() {
    let (mut engine, _) = unanswered();
    receive(&mut engine, alert(0), 100);
    // La requête de l'hôte, construite après l'alerte, la contient.
    let asked = requests(&restore(&mut engine, 1_100));
    let output = receive(&mut engine, alert(0), 4_500);
    assert!(
        matches!(
            output.ingestions[..],
            [mx_engine::Ingestion::AlreadyPresent(_)]
        ),
        "{output:?}"
    );
    assert_eq!(requests(&output), asked);
}

#[test]
fn an_alert_replaces_the_unanswered_request_only_once() {
    let (mut engine, first) = unanswered();
    write_alert(&mut engine, 1_000);
    let second = requests(&receive(&mut engine, op(0), 3_000));
    assert!(is_a_new_request(&second, &first), "{second:?}");
    assert_eq!(requests(&receive(&mut engine, op(1), 9_000)), second);
}

#[test]
fn a_session_opened_for_an_alert_is_not_replaced_for_another() {
    let (mut engine, first) = unanswered();
    write_alert(&mut engine, 1_000);
    let second = requests(&receive(&mut engine, op(0), 3_000));
    assert!(is_a_new_request(&second, &first), "{second:?}");
    write(
        &mut engine,
        "/t1/c42/obs/alert/other",
        Priority::Flash,
        4_000,
    );
    assert_eq!(requests(&receive(&mut engine, op(1), 9_000)), second);
    // L'appel de l'hôte ouvre une session qu'une alerte peut de nouveau remplacer.
    let asked = requests(&restore(&mut engine, 11_000));
    assert!(is_a_new_request(&asked, &second), "{asked:?}");
    write(
        &mut engine,
        "/t1/c42/obs/alert/third",
        Priority::Flash,
        12_000,
    );
    let third = requests(&receive(&mut engine, op(2), 30_000));
    assert!(is_a_new_request(&third, &asked), "{third:?}");
}

#[test]
fn an_alert_written_after_a_request_sent_since_the_return_replaces_it_too() {
    // Sans alerte, cette requête suit sa seule échéance.
    let (mut engine, _, reply) = session_with_a_reply_on_its_way();
    assert_eq!(hears(&mut engine, 0, 4_500), NOTHING);
    let sent = requests(&receive(&mut engine, reply, 4_600));
    write_alert(&mut engine, 4_700);
    let replaced = requests(&tick(&mut engine, 5_000));
    assert!(is_a_new_request(&replaced, &sent), "{replaced:?}");
}

/// Aller de 8 s ; le voisin écrit à 0, 1 et 2 s de chaque tranche de 5 s, ce qui relance sans
/// cesse. A écrit 20 `state` pendant une coupure de 20 s commencée à `cut_start`, puis une alerte
/// toutes les 2 s. Rend le temps entre la fin de la coupure et l'arrivée du dernier `state` chez B.
fn states_of_the_cut_arrive_after(cut_start: u64) -> u64 {
    let mut pair = Delayed::new(8_000);
    for side in [0, 1] {
        let now = after(0);
        pair.handle(side, Event::LinkUp { link: LINK, now }, 0, false);
    }
    let states: Vec<String> = (0..20)
        .map(|n| format!("/t1/c42/state/alert/{n}"))
        .collect();
    let cut_end = cut_start + 20_000;
    // Borne : au moins 390 s simulées après la coupure.
    for turn in 1..4_800_u64 {
        let ms = turn * 100;
        let cut = (cut_start..cut_end).contains(&ms);
        if ms % 5_000 <= 2_000 && ms % 1_000 == 0 {
            pair.write(1, "/t1/c42/obs/track/live", ms, cut);
        }
        if cut && ms % 1_000 == 0 {
            let n = usize::try_from((ms - cut_start) / 1_000).expect("petit");
            pair.write_as(0, &states[n], Priority::Routine, set(b"v"), ms, cut);
        }
        if ms >= cut_end && ms % 2_000 == 0 {
            let entity = format!("/t1/c42/obs/alert/a{turn}");
            pair.write_as(0, &entity, Priority::Flash, vec![7; 40], ms, cut);
        }
        pair.step(ms, cut);
        let held = pair.nodes[1].store();
        if ms >= cut_end
            && states
                .iter()
                .all(|entity| !held.heads(&name(entity)).expect("lu").is_empty())
        {
            return ms - cut_end;
        }
    }
    panic!("des `state` de la coupure ne sont jamais arrivés");
}

#[test]
fn alerts_replacing_requests_on_a_long_link_do_not_starve_the_states_of_the_cut() {
    let delays: Vec<u64> = (0..12)
        .map(|phase| states_of_the_cut_arrive_after(60_000 + phase * 700))
        .collect();
    // Sans la règle, le pire de ces phases est de 89,8 s ; il ne doit pas s'allonger.
    let worst = delays.iter().max().expect("douze phases");
    assert!(*worst <= 90_000, "{delays:?}");
}

/// Deux côtés écrivent des alertes en salves (3 toutes les 5 s, décalées), sur des coupures de
/// 10 s qui reviennent toutes les 43,7 s. Chacun écrit 20 `obs` pendant la première. Rend le temps
/// entre la fin de celle-ci et l'arrivée de la dernière chez l'autre.
fn others_arrive_under_alert_bursts(latency: u64) -> u64 {
    let mut pair = Delayed::new(latency);
    for side in [0, 1] {
        let now = after(0);
        pair.handle(side, Event::LinkUp { link: LINK, now }, 0, false);
    }
    let missed: [Vec<String>; 2] = ["a", "b"].map(|side| {
        (0..20)
            .map(|n| format!("/t1/c42/obs/track/{side}{n}"))
            .collect()
    });
    let (start, end) = (60_000, 70_000);
    // Borne : 930 s de temps simulé après la première coupure.
    for turn in 1..10_000_u64 {
        let ms = turn * 100;
        let cut = ms >= start && (ms - start) % 43_700 < end - start;
        for side in [0, 1] {
            let salvo = if side == 0 { 0 } else { 2_500 };
            if (ms % 5_000)
                .checked_sub(salvo)
                .is_some_and(|at| at <= 2_000 && at % 1_000 == 0)
            {
                let entity = format!("/t1/c42/obs/alert/s{side}n{}", turn % 97);
                pair.write_as(side, &entity, Priority::Flash, vec![7; 40], ms, cut);
            }
            if ms == start + 1_000 {
                for entity in &missed[side] {
                    pair.write(side, entity, ms, true);
                }
            }
        }
        pair.step(ms, cut);
        if ms >= end
            && [0, 1].iter().all(|&side| {
                missed[side].iter().all(|entity| {
                    let held = pair.nodes[1 - side].store().latest_obs(&name(entity));
                    held.expect("lu").is_some()
                })
            })
        {
            return ms - end;
        }
    }
    panic!("des `obs` de la coupure ne sont jamais arrivées");
}

#[test]
fn alert_bursts_do_not_starve_the_other_data_on_a_two_second_link() {
    let delay = others_arrive_under_alert_bursts(2_000);
    assert!(delay < 300_000, "{delay} ms");
}

#[test]
fn alert_bursts_do_not_starve_the_other_data_on_a_three_second_link() {
    let delay = others_arrive_under_alert_bursts(3_000);
    assert!(delay < 300_000, "{delay} ms");
}

/// Rejoue la même opération valide aux écarts de `cycle` pendant une heure ; `Tick` à chaque
/// envoi. Rend le nombre de relances et les octets émis.
fn replayed_for_an_hour(auto: bool, cycle: &[u64]) -> (usize, usize) {
    let mut engine = linked(auto);
    let frame = op(0);
    let (mut restorations, mut bytes, mut ms) = (0, 0, 0);
    // Borne : aucun écart n'est sous 100 ms.
    for n in 0..36_000 {
        ms += cycle[n % cycle.len()];
        if ms > 3_600_000 {
            break;
        }
        let received = receive(&mut engine, frame.clone(), ms);
        // À la réception d'un doublon, seule une relance émet une empreinte.
        restorations += usize::from(kinds(&received).contains(&"empreinte"));
        for output in [received, tick(&mut engine, ms)] {
            bytes += crate::link_restored::frames(&output)
                .iter()
                .map(|frame| frame.bytes.len())
                .sum::<usize>();
        }
    }
    (restorations, bytes)
}

#[test]
fn a_hostile_neighbor_replaying_a_valid_operation_is_bounded() {
    // Le pire cycle : deux écarts d'une seconde font oublier le silence précédent.
    let worst = [1_000, 1_000, 3_000];
    let (quiet, without) = replayed_for_an_hour(false, &worst);
    let (restorations, with) = replayed_for_an_hour(true, &worst);
    println!("pire : {restorations} relances, {with} o contre {without} o");
    assert_eq!(quiet, 0);
    assert_eq!(restorations, 720, "une toutes les 5 s en régime établi");
    // Moins de 60 o/s.
    assert!(with - without < 216_000, "{with} contre {without}");
}

/// Tous les cycles de trois écarts commençant par `first`, une heure chacun. Un cycle sans écart
/// d'au moins 3 s est passé : aucun silence ne peut y relancer.
fn no_cycle_starting_with_exceeds_the_worst(first: u64) {
    const STEPS: [u64; 5] = [100, 1_000, 3_000, 6_000, 24_000];
    for b in STEPS {
        for c in STEPS {
            if first.max(b).max(c) < 3_000 {
                continue;
            }
            let (restorations, _) = replayed_for_an_hour(true, &[first, b, c]);
            assert!(restorations <= 720, "{first} {b} {c} : {restorations}");
        }
    }
}

// Un essai par premier écart : ils tournent en parallèle.
#[test]
fn replay_cycles_starting_at_100_ms_are_bounded() {
    no_cycle_starting_with_exceeds_the_worst(100);
}

#[test]
fn replay_cycles_starting_at_1_s_are_bounded() {
    no_cycle_starting_with_exceeds_the_worst(1_000);
}

#[test]
fn replay_cycles_starting_at_3_s_are_bounded() {
    no_cycle_starting_with_exceeds_the_worst(3_000);
}

#[test]
fn replay_cycles_starting_at_6_s_are_bounded() {
    no_cycle_starting_with_exceeds_the_worst(6_000);
}

#[test]
fn replay_cycles_starting_at_24_s_are_bounded() {
    no_cycle_starting_with_exceeds_the_worst(24_000);
}

/// À l'ouverture du lien, deux relances peuvent se suivre à 3 s.
#[test]
fn the_opening_of_a_link_allows_restorations_closer_than_five_seconds() {
    let seen = restorations(&[3_000, 6_000, 7_000, 8_000, 11_000]);
    assert_eq!(seen, [true, true, false, false, true]);
}

#[test]
fn a_budget_too_small_for_the_fingerprint_does_not_fail_the_reception() {
    let mut engine = engine(config());
    engine.set_link_auto_restore(LINK, true);
    let now = after(0);
    send(&mut engine, Event::LinkUp { link: LINK, now });
    engine.set_link_frame_budget(LINK, mx_engine::FrameBudget(1));
    let output = receive(&mut engine, op(0), 5_000);
    assert!(
        matches!(output.ingestions[..], [mx_engine::Ingestion::Inserted(_)]),
        "{output:?}"
    );
}

/// Session à plusieurs tours, chaque côté détenant 200 observations que l'autre n'a pas : l'appel
/// de l'hôte l'ouvre à 4 000 ms, et sa première réponse, pas encore remise, en fera partir une
/// seconde requête.
fn session_with_a_reply_on_its_way() -> (TestEngine, TestEngine, Frame) {
    let mut peer = engine_of(PEER_SEED);
    let mut engine = linked(true);
    for n in 0..200 {
        let theirs = format!("/t1/c42/obs/track/n{n}");
        write(&mut peer, &theirs, Priority::Routine, 0);
        let ours = format!("/t1/c42/obs/track/m{n}");
        write(&mut engine, &ours, Priority::Routine, 0);
    }
    // Les écritures partent avant la session.
    tick(&mut peer, 3_000);
    tick(&mut engine, 3_000);
    let request = requests(&restore(&mut engine, 4_000)).remove(0);
    let reply = exchange(&mut peer, request, 4_000);
    (engine, peer, reply)
}

/// Remet `request` au voisin et rend la réponse de réconciliation, sans les opérations qui
/// l'accompagnent.
fn exchange(peer: &mut TestEngine, request: Frame, ms: u64) -> Frame {
    let now = after(ms);
    let from = NodeId(signer(SEEDS[0]).public_key().0);
    let event = Event::FrameReceived {
        from: LINK,
        peer: from,
        frame: request,
        now,
    };
    let mut sent = requests(&send(peer, event));
    // Borne : la réponse passe derrière les opérations qu'elle accompagne.
    for turn in 1..100 {
        if !sent.is_empty() {
            break;
        }
        sent = requests(&tick(peer, ms + turn));
    }
    sent.remove(0)
}

fn engine_of(seed: [u8; 32]) -> TestEngine {
    let keys = SEEDS.map(|seed| signer(seed).public_key());
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(seed),
        registry_enrolling(&keys),
        config(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let now = after(0);
    send(&mut engine, Event::LinkUp { link: LINK, now });
    let fingerprint = crate::link_restored::frames(&restore(&mut engine, 0)).remove(0);
    let now = after(0);
    let from = NodeId(signer(SEEDS[0]).public_key().0);
    send(
        &mut engine,
        Event::FrameReceived {
            from: LINK,
            peer: from,
            frame: fingerprint,
            now,
        },
    );
    engine
}

#[test]
fn a_request_sent_after_the_return_is_not_sent_again_by_the_postponed_restoration() {
    let (mut engine, _, reply) = session_with_a_reply_on_its_way();
    assert_eq!(hears(&mut engine, 0, 4_500), NOTHING);
    assert_eq!(requests(&receive(&mut engine, reply, 4_600)).len(), 1);
    assert_eq!(kinds(&tick(&mut engine, 5_000)), ["empreinte"]);
}

#[test]
fn a_tick_before_the_postponed_restoration_does_not_move_the_instant_of_the_return() {
    let (mut engine, _, reply) = session_with_a_reply_on_its_way();
    assert_eq!(hears(&mut engine, 0, 4_500), NOTHING);
    assert_eq!(requests(&receive(&mut engine, reply, 4_600)).len(), 1);
    assert_eq!(kinds(&tick(&mut engine, 4_800)), NOTHING);
    assert_eq!(kinds(&tick(&mut engine, 5_000)), ["empreinte"]);
}

#[test]
fn a_request_sent_and_lost_before_the_return_is_sent_again() {
    let (mut engine, _, reply) = session_with_a_reply_on_its_way();
    let lost = requests(&receive(&mut engine, reply, 4_400));
    assert_eq!(lost.len(), 1);
    assert_eq!(hears(&mut engine, 0, 4_500), NOTHING);
    assert_eq!(requests(&tick(&mut engine, 5_000)), lost);
}

#[test]
fn a_request_of_a_session_never_answered_is_sent_again_though_it_left_after_the_return() {
    let mut engine = engine(config());
    engine.set_link_auto_restore(LINK, true);
    // Relance pendant l'amorçage : la session ne s'ouvre qu'à l'empreinte du voisin.
    let fingerprint = crate::link_restored::frames(&link_up(&mut engine, 0)).remove(0);
    assert_eq!(kinds(&restore(&mut engine, 4_000)), ["empreinte"]);
    assert_eq!(hears(&mut engine, 0, 4_500), NOTHING);
    let lost = requests(&receive(&mut engine, fingerprint, 4_600));
    assert_eq!(lost.len(), 1);
    assert_eq!(requests(&tick(&mut engine, 5_000)), lost);
}

#[test]
fn the_instant_of_a_return_is_forgotten_once_the_postponed_restoration_is_done() {
    let (mut engine, _, reply) = session_with_a_reply_on_its_way();
    assert_eq!(hears(&mut engine, 0, 4_500), NOTHING);
    let sent = requests(&receive(&mut engine, reply, 4_600));
    assert_eq!(sent.len(), 1);
    assert_eq!(kinds(&tick(&mut engine, 5_000)), ["empreinte"]);
    // Nouveau silence, relance immédiate : la requête toujours sans réponse est renvoyée.
    assert_eq!(requests(&receive(&mut engine, op(1), 8_000)), sent);
}

#[test]
fn a_request_sent_at_the_instant_of_the_return_is_sent_again() {
    let (mut engine, _, reply) = session_with_a_reply_on_its_way();
    let sent = requests(&receive(&mut engine, reply, 4_500));
    assert_eq!(sent.len(), 1);
    assert_eq!(hears(&mut engine, 0, 4_500), NOTHING);
    assert_eq!(requests(&tick(&mut engine, 5_000)), sent);
}

#[test]
fn the_instant_of_the_return_follows_a_clock_correction() {
    let (mut engine, _, reply) = session_with_a_reply_on_its_way();
    assert_eq!(hears(&mut engine, 0, 4_500), NOTHING);
    assert_eq!(requests(&receive(&mut engine, reply, 4_600)).len(), 1);
    // L'heure confirmée recule de 2 s : tout instant armé recule d'autant.
    engine.confirm_wall_clock(clock(2_700, 4_700));
    assert_eq!(
        kinds(&tick_skewed(&mut engine, 3_000, 5_000)),
        ["empreinte"]
    );
}

#[test]
fn a_request_lost_after_the_return_leaves_again_at_its_deadline() {
    let (mut engine, mut peer, reply) = session_with_a_reply_on_its_way();
    assert_eq!(hears(&mut engine, 0, 4_500), NOTHING);
    let lost = requests(&receive(&mut engine, reply, 4_600));
    assert_eq!(kinds(&tick(&mut engine, 5_000)), ["empreinte"]);
    let due = deadline(&engine).expect("renvoi armé");
    let again = requests(&tick(&mut engine, due));
    assert_eq!(again, lost);
    // La réponse fait avancer la session.
    let reply = exchange(&mut peer, again[0].clone(), due);
    assert_eq!(requests(&receive(&mut engine, reply, due)).len(), 1);
}

/// Trame d'un enrôlement signé par l'administrateur, que le voisin transmet.
fn enrolment_frame(seed: [u8; 32], hlc: u64) -> Frame {
    let op = enrolment_op(&signer(seed).public_key(), hlc);
    encode_envelope_frame(&sealed(&op, ADMIN_SEED), 1_200).expect("tient")
}

#[test]
fn a_session_the_rule_could_not_open_does_not_count_as_opened() {
    let mut config = config();
    // Un élément par fenêtre : l'envoi du registre reste en cours jusqu'aux `Tick` suivants.
    config.parents_answer_capacity = NonZeroUsize::MIN;
    let mut engine = engine(config);
    engine.set_link_auto_restore(LINK, true);
    let first = requests(&open(&mut engine));
    for (seed, hlc) in [([0x31; 32], 1_000), ([0x32; 32], 1_001)] {
        receive(&mut engine, enrolment_frame(seed, hlc), 0);
    }
    write_alert(&mut engine, 1_000);
    let other = RegistryFingerprint::new([9; 32]);
    let differs = encode_registry_fingerprint_frame(&other, 1_200).expect("tient");
    receive(&mut engine, differs, 2_000);
    // Le voisin se fait de nouveau entendre pendant l'envoi : aucune session ne peut s'ouvrir.
    assert_eq!(requests(&receive(&mut engine, op(0), 3_000)), vec![]);
    for ms in [3_100, 3_200, 3_300] {
        tick(&mut engine, ms);
    }
    let sent = requests(&receive(&mut engine, op(1), 9_000));
    assert!(is_a_new_request(&sent, &first), "{sent:?}");
}
