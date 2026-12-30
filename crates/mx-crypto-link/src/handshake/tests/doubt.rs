//! La règle du doute et l'ancienne session, message par message.

use core::num::NonZeroU8;

use super::*;

/// Deux nœuds sur des sessions de lien différentes, sans aucune poignée de main en attente.
/// `a` est la plus grande identité, `b` la plus petite.
struct Split {
    a: Handshake<Draws>,
    b: Handshake<Draws>,
    at: u64,
}

impl Split {
    fn assert_split(&mut self) {
        assert!(self.a.session().is_some() && self.b.session().is_some());
        assert_ne!(self.a.session(), self.b.session());
        assert_eq!((self.a.unconfirmed(), self.b.unconfirmed()), (None, None));
        assert!(self.a.pending.is_none() && self.b.pending.is_none());
    }
}

/// Sans redémarrage : un troisième message très retardé arrive après l'échange qui a ouvert la
/// session du plus petit, avant sa confirmation.
fn split_by_a_late_third_message() -> Split {
    let (mut a, mut b) = pair();
    let request = sent(b.poll(Millis(0)).unwrap());
    let answer = sent(a.receive(Millis(10), &request).unwrap());
    let late = sent(b.receive(Millis(20), &answer).unwrap());
    for at in &SENDS[1..] {
        assert_eq!(sent(b.poll(Millis(20 + at)).unwrap()), late);
    }
    let request = sent(a.poll(Millis(80_000)).unwrap());
    let answer = sent(b.receive(Millis(80_010), &request).unwrap());
    let third = sent(a.receive(Millis(80_020), &answer).unwrap());
    let abandoned = 20 + EXPIRY;
    sent(b.poll(Millis(abandoned)).unwrap());
    b.receive(Millis(abandoned + 100), &third).unwrap();
    a.receive(Millis(abandoned + 110), &late).unwrap();
    Split {
        a,
        b,
        at: abandoned + 110,
    }
}

/// Le plus petit redémarre alors qu'un de ses troisièmes messages est encore en route.
fn split_by_a_restart() -> Split {
    let (mut a, mut old) = pair();
    let request = sent(old.poll(Millis(0)).unwrap());
    let answer = sent(a.receive(Millis(10), &request).unwrap());
    let late = sent(old.receive(Millis(20), &answer).unwrap());
    let mut b = side(SEED_B, SEED_A);
    b.entropy.next = 0x70;
    let from_a = sent(a.poll(Millis(100)).unwrap());
    let answer = sent(b.receive(Millis(110), &from_a).unwrap());
    let from_b = sent(a.receive(Millis(120), &answer).unwrap());
    b.receive(Millis(130), &from_b).unwrap();
    a.receive(Millis(140), &late).unwrap();
    Split { a, b, at: 140 }
}

/// Une trame de données de l'un est illisible pour l'autre : `receiver` rouvre et les deux
/// finissent sur la même session de lien.
fn assert_doubt_repairs(mut split: Split, receiver_is_a: bool) {
    split.assert_split();
    let now = Millis(split.at + 30_000);
    let (receiver, sender) = if receiver_is_a {
        (&mut split.a, &mut split.b)
    } else {
        (&mut split.b, &mut split.a)
    };
    let kept = receiver.session();
    let request = sent(receiver.unreadable_frame(now).unwrap());
    assert_eq!(receiver.session(), kept);
    let answer = sent(sender.receive(now, &request).unwrap());
    let third = sent(receiver.receive(now, &answer).unwrap());
    sender.receive(now, &third).unwrap();
    assert!(matches!(
        receiver.peer_confirmed(now, FrameKind::Confirmation),
        Ok(Some(Action::Established(_)))
    ));
    assert_eq!(receiver.session(), sender.session());
}

#[test]
fn a_split_left_by_a_late_third_message_is_repaired_by_either_side() {
    for receiver_is_a in [true, false] {
        assert_doubt_repairs(split_by_a_late_third_message(), receiver_is_a);
    }
}

#[test]
fn a_split_left_by_a_restart_is_repaired_by_either_side() {
    for receiver_is_a in [true, false] {
        assert_doubt_repairs(split_by_a_restart(), receiver_is_a);
    }
}

/// Instant d'établissement de la session de lien de [`established`].
const OPENED: u64 = 1_000_000;

/// Le répondeur, avec une session de lien ouverte à `OPENED`, qui abandonne une demande au bout
/// d'une milliseconde : l'écart entre deux doutes est seul en jeu.
fn established() -> Handshake<Draws> {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(OPENED));
    b.timing.attempts = NonZeroU8::MIN;
    b.timing.first_retry = DelayMillis(1);
    b.timing.max_retry = DelayMillis(1);
    b
}

/// Vrai si une trame illisible à `now` fait émettre une demande.
fn doubts(node: &mut Handshake<Draws>, now: u64) -> bool {
    node.poll(Millis(now)).unwrap();
    let held = node.session();
    let actions = node.unreadable_frame(Millis(now)).unwrap();
    assert_eq!(node.session(), held);
    match actions.as_slice() {
        [] => false,
        [Action::Send(request)] => {
            assert_eq!(request[0], 1);
            true
        }
        other => panic!("une demande ou rien : {other:?}"),
    }
}

/// Le doute suivant vient à `last + gap`, pas un instant plus tôt. Rend cet instant.
fn next_doubt(node: &mut Handshake<Draws>, last: u64, gap: u64) -> u64 {
    assert!(!doubts(node, last + gap - 1), "avant {gap} ms");
    assert!(doubts(node, last + gap), "à {gap} ms");
    last + gap
}

#[test]
fn a_doubt_needs_30_s_without_an_authenticated_frame() {
    let mut node = established();
    next_doubt(&mut node, OPENED, 30_000);
    for frame in [FrameKind::Confirmation, FrameKind::Data] {
        let mut node = established();
        node.session_proven(Millis(OPENED + 45_000), frame);
        next_doubt(&mut node, OPENED + 45_000, 30_000);
    }
}

#[test]
fn the_confirmation_of_our_own_session_starts_the_30_s() {
    let (mut a, mut b) = pair();
    let request = sent(a.poll(Millis(0)).unwrap());
    let answer = sent(b.receive(Millis(0), &request).unwrap());
    let third = sent(a.receive(Millis(0), &answer).unwrap());
    b.receive(Millis(0), &third).unwrap();
    a.peer_confirmed(Millis(5_000), FrameKind::Confirmation)
        .unwrap();
    next_doubt(&mut a, 5_000, 30_000);
}

#[test]
fn no_doubt_without_a_session_or_beside_a_pending_request() {
    let (mut a, _) = pair();
    assert_eq!(a.unreadable_frame(Millis(OPENED)), Ok(Vec::new()));
    let mut node = established();
    node.timing = HandshakeTiming::default();
    assert!(doubts(&mut node, OPENED + 30_000));
    // La demande est encore en attente : l'écart de 60 s écoulé ne suffit pas.
    assert!(!doubts(&mut node, OPENED + 90_000));
}

#[test]
fn the_gap_between_two_doubts_doubles_up_to_one_hour() {
    let mut node = established();
    let mut last = next_doubt(&mut node, OPENED, 30_000);
    for seconds in [60, 120, 240, 480, 960, 1_920, 3_600, 3_600] {
        last = next_doubt(&mut node, last, seconds * 1_000);
    }
}

#[test]
fn two_hours_without_a_doubt_bring_the_gap_back_to_30_s() {
    for (pause, then) in [(7_199_999, 240_000), (7_200_000, 60_000)] {
        let mut node = established();
        let first = next_doubt(&mut node, OPENED, 30_000);
        let second = next_doubt(&mut node, first, 60_000);
        let late = second + pause;
        assert!(doubts(&mut node, late), "{pause}");
        next_doubt(&mut node, late, then);
    }
}

#[test]
fn without_entropy_a_doubt_changes_nothing_not_even_the_gap() {
    let mut node = established();
    let first = next_doubt(&mut node, OPENED, 30_000);
    node.poll(Millis(first + 1)).unwrap();
    let held = node.session();
    node.entropy.failing = true;
    for _ in 0..2 {
        assert_eq!(
            node.unreadable_frame(Millis(first + 60_000)),
            Err(HandshakeError::Entropy(EntropyError))
        );
    }
    assert_eq!(node.session(), held);
    assert!(node.pending.is_none());
    node.entropy.failing = false;
    assert!(doubts(&mut node, first + 60_000));
    next_doubt(&mut node, first + 60_000, 120_000);
}

#[test]
fn extreme_doubt_delays_do_what_their_rustdoc_says() {
    // Aucun silence ni écart exigé : une demande à chaque trame, dès que la précédente est abandonnée.
    let mut node = established();
    node.timing.doubt_wait = DelayMillis(0);
    assert!(doubts(&mut node, OPENED));
    assert!(doubts(&mut node, OPENED + 1));
    // La règle ne joue plus.
    let mut node = established();
    node.timing.doubt_wait = DelayMillis(u64::MAX);
    assert!(!doubts(&mut node, OPENED + 1_000_000_000));
    // Un écart plus court que le silence exigé.
    let mut node = established();
    node.timing.max_doubt_wait = DelayMillis(5);
    let first = next_doubt(&mut node, OPENED, 30_000);
    next_doubt(&mut node, first, 5);
    // La remise remplace l'écart en cours, ou le supprime.
    for (reset, gap) in [(100, 100), (0, 2)] {
        let mut node = established();
        node.timing.doubt_reset = DelayMillis(reset);
        let first = next_doubt(&mut node, OPENED, 30_000);
        assert!(doubts(&mut node, first + gap), "{reset}");
    }
    // Rien n'est gardé.
    let (_, mut b, _, _) = replaced();
    b.timing.previous_kept = DelayMillis(0);
    assert_eq!(b.previous(Millis(OPENED + 1)), None);
}

#[test]
fn a_clock_that_goes_back_adds_no_longer_wait() {
    // Recul après l'ouverture : 30 s à partir de l'heure reculée.
    let mut node = established();
    assert!(!doubts(&mut node, 10));
    next_doubt(&mut node, 10, 30_000);
    // Recul après un doute : l'écart en cours à partir de l'heure reculée.
    let mut node = established();
    next_doubt(&mut node, OPENED, 30_000);
    assert!(!doubts(&mut node, 10));
    next_doubt(&mut node, 10, 60_000);
}

#[test]
fn the_doubt_delays_of_the_host_are_followed() {
    let mut node = established();
    node.timing.doubt_wait = DelayMillis(7);
    node.timing.max_doubt_wait = DelayMillis(20);
    node.timing.doubt_reset = DelayMillis(100);
    let mut last = next_doubt(&mut node, OPENED, 7);
    for gap in [14, 20, 20] {
        last = next_doubt(&mut node, last, gap);
    }
    assert!(doubts(&mut node, last + 100));
    next_doubt(&mut node, last + 100, 14);
}

/// Une nouvelle poignée de main ouverte par `a`, sans la confirmation.
fn exchange(a: &mut Handshake<Draws>, b: &mut Handshake<Draws>, a_entropy: u8, now: Millis) {
    let mut fresh = side(SEED_A, SEED_B);
    fresh.entropy.next = a_entropy;
    let request = sent(fresh.poll(now).unwrap());
    let answer = sent(b.receive(now, &request).unwrap());
    let third = sent(fresh.receive(now, &answer).unwrap());
    b.receive(now, &third).unwrap();
    fresh.peer_confirmed(now, FrameKind::Confirmation).unwrap();
    *a = fresh;
}

/// `b` tient la session de lien ouverte à `OPENED + 1`, l'ancienne étant celle de `OPENED`. Rend
/// aussi `a` et les identifiants des deux sessions, l'ancienne d'abord.
fn replaced() -> (Handshake<Draws>, Handshake<Draws>, SessionId, SessionId) {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(OPENED));
    let old = b.session().unwrap();
    exchange(&mut a, &mut b, 0x70, Millis(OPENED + 1));
    let new = b.session().unwrap();
    assert_ne!(old, new);
    (a, b, old, new)
}

#[test]
fn a_replaced_session_stays_readable_on_both_sides_10_s_after_a_data_frame() {
    // Répondeur.
    let (_, mut b, old, new) = replaced();
    assert_eq!(b.previous(Millis(OPENED + 2)), Some(old));
    b.session_proven(Millis(OPENED + 3), FrameKind::Confirmation);
    assert_eq!(b.previous(Millis(OPENED + 4)), Some(old));
    b.session_proven(Millis(OPENED + 5), FrameKind::Data);
    // Une donnée suivante ne repousse rien.
    b.session_proven(Millis(OPENED + 5_000), FrameKind::Data);
    assert_eq!(b.previous(Millis(OPENED + 5 + 9_999)), Some(old));
    assert_eq!(b.previous(Millis(OPENED + 5 + 10_000)), None);
    assert_eq!(b.session(), Some(new));
    // Initiateur, dont la confirmation ouvre la session de lien.
    for (frame, kept) in [(FrameKind::Confirmation, true), (FrameKind::Data, false)] {
        let (mut a, mut b) = pair();
        complete(&mut a, &mut b, Millis(OPENED));
        let old = a.session().unwrap();
        a.timing.doubt_wait = DelayMillis(0);
        let request = sent(a.unreadable_frame(Millis(OPENED + 1)).unwrap());
        let answer = sent(b.receive(Millis(OPENED + 2), &request).unwrap());
        let third = sent(a.receive(Millis(OPENED + 3), &answer).unwrap());
        b.receive(Millis(OPENED + 4), &third).unwrap();
        a.peer_confirmed(Millis(OPENED + 5), frame).unwrap();
        assert_eq!(a.previous(Millis(OPENED + 5 + 10_000)), kept.then_some(old));
    }
}

#[test]
fn a_replaced_session_is_dropped_after_five_minutes() {
    let (_, mut b, old, _) = replaced();
    assert_eq!(b.previous(Millis(OPENED + 1 + 299_999)), Some(old));
    assert_eq!(b.previous(Millis(OPENED + 1 + 300_000)), None);
    // Une fois écartée, elle ne revient pas, même si l'heure recule.
    assert_eq!(b.previous(Millis(OPENED + 2)), None);
    let (_, mut b, _, _) = replaced();
    assert_eq!(b.poll(Millis(OPENED + 1 + 300_000)).unwrap(), Vec::new());
    let held = b.established.as_ref().unwrap();
    assert!(held.previous.is_none(), "les clés ne sont plus tenues");
    let (_, mut b, _, _) = replaced();
    b.timing.previous_kept = DelayMillis(2);
    assert!(b.previous(Millis(OPENED + 2)).is_some());
    assert!(b.previous(Millis(OPENED + 3)).is_none());
}

/// Après une demande abandonnée, session gardée, la suivante dure `attempts` fois `max_retry`,
/// soit 240 s : le voisin, lui, l'établit tout de suite, et ses confirmations se perdent ici.
#[test]
fn a_replaced_session_outlives_a_request_made_after_a_given_up_one() {
    for x_is_a in [true, false] {
        let (mut a, mut b) = pair();
        complete(&mut a, &mut b, Millis(0));
        let (x, y) = if x_is_a {
            (&mut a, &mut b)
        } else {
            (&mut b, &mut a)
        };
        let old = x.session().unwrap();

        // Premier doute : aucun envoi n'arrive, la demande est abandonnée.
        let first = 30_000;
        let request = sent(x.unreadable_frame(Millis(first)).unwrap());
        assert_resends(x, first, &request);
        assert_eq!(x.poll(Millis(first + EXPIRY)).unwrap(), Vec::new());
        assert_eq!(x.session(), Some(old));

        // Le suivant aboutit chez le voisin.
        let asked = first + EXPIRY + 1;
        let request = sent(x.unreadable_frame(Millis(asked)).unwrap());
        let answer = sent(y.receive(Millis(asked), &request).unwrap());
        let third = sent(x.receive(Millis(asked), &answer).unwrap());
        let mut confirm_lost = |at: u64| {
            let actions = y.receive(Millis(at), &third).unwrap();
            assert!(actions.contains(&Action::Confirm), "{at}");
        };
        confirm_lost(asked);
        assert_slow_resends(x, asked, &third);
        for send in 1..8 {
            confirm_lost(asked + send * 30_000);
        }

        // Jusqu'à l'abandon, `x` émet sous l'ancienne session, et `y` la lit encore.
        let given_up = asked + 240_000;
        assert_eq!(x.poll(Millis(given_up - 1)).unwrap(), Vec::new());
        assert_eq!(x.session(), Some(old));
        assert_ne!(y.session(), Some(old));
        assert_eq!(y.previous(Millis(given_up - 1)), Some(old));
        assert_eq!(x.poll(Millis(given_up)).unwrap(), Vec::new());
        assert_eq!(y.previous(Millis(given_up)), Some(old));
    }
}

#[test]
fn a_clock_that_goes_back_does_not_keep_the_replaced_session_longer() {
    let (_, mut b, old, _) = replaced();
    assert_eq!(b.previous(Millis(10)), Some(old));
    assert_eq!(b.previous(Millis(10 + 299_999)), Some(old));
    assert_eq!(b.previous(Millis(10 + 300_000)), None);
}

#[test]
fn only_one_replaced_session_is_kept() {
    let (mut a, mut b, _, second) = replaced();
    exchange(&mut a, &mut b, 0x80, Millis(OPENED + 2));
    assert_eq!(b.previous(Millis(OPENED + 3)), Some(second));
}

/// La vraie crypto : une trame chiffrée sous l'ancienne session se lit avec les clés gardées, et
/// pas avec celles de la session établie.
#[test]
fn the_kept_keys_read_a_frame_of_the_replaced_session_and_the_current_ones_do_not() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(OPENED));
    let old = a.session().unwrap();
    let mut frame = [0; 32];
    let written = a
        .transport()
        .unwrap()
        .write_message_with_additional_data(0, &[4], b"ancienne", &mut frame)
        .unwrap();
    let read = |node: &mut Handshake<Draws>, now| {
        let mut clear = [0; 16];
        node.previous_transport(Millis(now))
            .is_some_and(|keys| {
                keys.read_message_with_additional_data(0, &[4], &frame[..written], &mut clear)
                    .is_ok()
            })
    };
    exchange(&mut a, &mut b, 0x70, Millis(OPENED + 1));
    assert!(read(&mut b, OPENED + 2));
    assert_ne!(b.session(), Some(old));
    let mut clear = [0; 16];
    assert!(b
        .transport()
        .unwrap()
        .read_message_with_additional_data(0, &[4], &frame[..written], &mut clear)
        .is_err());
    b.session_proven(Millis(OPENED + 3), FrameKind::Data);
    assert!(read(&mut b, OPENED + 3 + 9_999));
    assert!(!read(&mut b, OPENED + 3 + 10_000));
}

#[test]
fn a_clock_that_goes_back_after_the_first_data_keeps_the_replaced_session_no_longer() {
    let (_, mut b, old, _) = replaced();
    b.session_proven(Millis(OPENED + 5_000), FrameKind::Data);
    assert_eq!(b.previous(Millis(10)), Some(old));
    assert_eq!(b.previous(Millis(10 + 10_000)), None);
}

#[test]
fn an_old_third_message_does_not_bring_the_replaced_session_back() {
    let (mut a, mut b) = pair();
    let request = sent(a.poll(Millis(0)).unwrap());
    let answer = sent(b.receive(Millis(0), &request).unwrap());
    let old_third = sent(a.receive(Millis(0), &answer).unwrap());
    b.receive(Millis(0), &old_third).unwrap();
    exchange(&mut a, &mut b, 0x70, Millis(1));
    let new = b.session();
    assert_eq!(
        b.receive(Millis(60_000), &old_third),
        Err(HandshakeError::Unreadable)
    );
    assert_eq!(b.session(), new);
}

#[test]
fn a_closed_session_leaves_nothing_readable() {
    let (mut a, mut node) = pair();
    complete(&mut a, &mut node, Millis(0));
    node.timing.doubt_wait = DelayMillis(0);
    let ours = sent(node.unreadable_frame(Millis(1)).unwrap());
    let answer = sent(side(SEED_A, SEED_B).receive(Millis(1), &ours).unwrap());
    sent(node.receive(Millis(1), &answer).unwrap());
    let third = captured_third(&mut node, SEED_A, SEED_B, 0x70);
    node.receive(Millis(1), &third).unwrap();
    let held = node.session().unwrap();
    assert!(node.previous(Millis(2)).is_some());
    for at in &SENDS[1..] {
        node.poll(Millis(1 + at)).unwrap();
    }
    assert_eq!(
        node.poll(Millis(1 + EXPIRY)).unwrap(),
        vec![Action::Closed(held)]
    );
    assert_eq!(node.session(), None);
    assert_eq!(node.previous(Millis(1 + EXPIRY)), None);
}
