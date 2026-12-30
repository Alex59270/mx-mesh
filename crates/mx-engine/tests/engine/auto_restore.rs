//! Relance sur réception : un voisin qui se fait de nouveau entendre rouvre l'échange.

use mx_engine::{encode_envelope_frame, Event, FrameBody, HostTime, LinkId, Output};
use mx_ports::Frame;

use crate::link_restored::{
    after, clock, deadline, engine, kinds, open, receive, restore, send, tick, tick_skewed,
    TestEngine, LINK, PEER_SEED,
};
use crate::support::{obs_at, sealed, state_at, REFERENCE_HLC};

const RESTORED: [&str; 2] = ["empreinte", "sync"];
const NOTHING: [&str; 0] = [];

fn config() -> mx_engine::EngineConfig {
    let mut config = mx_engine::EngineConfig::default();
    // Aucun `LinkReady` dans ces essais : un crédit s'épuiserait.
    config.link_credit_frames = None;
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

    let orphan = state_at(
        PEER_SEED,
        "/t1/c42/state/alert/1",
        REFERENCE_HLC + 9,
        vec![mx_core::OpId([7; 32])],
        b"v".to_vec(),
    );
    let frame = encode_envelope_frame(&sealed(&orphan, PEER_SEED), 1_200).expect("tient");
    let kinds = kinds(&receive(&mut engine, frame, 7_000));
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

    assert_eq!(hears(&mut engine, 2, 8_000), RESTORED);
    assert_eq!(restore(&mut engine, 8_500), Output::default());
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

/// Rejoue la même opération valide toutes les `every` ms pendant une heure ; `Tick` à chaque
/// envoi. Rend le nombre de relances et les octets émis.
fn replayed_for_an_hour(auto: bool, every: u64) -> (usize, usize) {
    let mut engine = linked(auto);
    let frame = op(0);
    let (mut restorations, mut bytes) = (0, 0);
    for n in 1..=3_600_000 / every {
        let ms = n * every;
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
    let (quiet, without) = replayed_for_an_hour(false, 3_000);
    let (restorations, with) = replayed_for_an_hour(true, 3_000);
    println!("3 s : {restorations} relances, {with} o contre {without} o");
    assert_eq!(quiet, 0);
    assert_eq!(restorations, 1_200);
    // Une heure au pire rythme qui relance : moins de 100 o/s.
    assert!(with - without < 360_000, "{with} contre {without}");
    let (fast, _) = replayed_for_an_hour(true, 100);
    assert!(fast <= 1, "sans silence, aucune relance : {fast}");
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
