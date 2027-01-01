//! Trames de données du mode `noise`, d'un lien à l'autre, à temps simulé.

#[expect(dead_code, reason = "les identités fixes servent aux autres tests")]
mod common;
#[path = "common/noise.rs"]
mod harness;

use common::Pipe;
use harness::{
    garbage, id, identity, smaller, Draws, Net, Side, MESSAGE_1_LEN, MESSAGE_LEN, READS_PER_TURN,
    STEP,
};
use mx_core::Millis;
use mx_core::NodeId;
use mx_crypto_link::{
    BudgetTooSmall, DelayMillis, EntropyError, HandshakeError, HandshakeTiming, LinkBudget,
    LinkEvent, NoiseLink, ReleasedBytes, MAX_DISCARDS_PER_POLL, MAX_OPENINGS_PER_POLL,
    NOISE_OVERHEAD,
};
use mx_ports::{Destination, Frame, LinkChange, SessionTransport, Transport, TransportError};
use proptest::prelude::*;

const VALUE: &[u8] = b"mx frame";

fn frame(bytes: &[u8]) -> Frame {
    Frame {
        bytes: bytes.to_vec(),
    }
}

#[test]
fn two_links_open_one_session_say_so_once_and_exchange_frames() {
    let mut net = Net::new();
    net.run(20);
    assert!(net.agreed());
    let session = net.sides[0].session().unwrap();
    for side in &net.sides {
        assert_eq!(side.events, [LinkEvent::Opened(session)]);
        assert_eq!(side.frames, Vec::<Vec<u8>>::new(), "trame vide remise");
    }
    for from in 0..2 {
        net.send(from, VALUE).unwrap();
    }
    net.run(2);
    for (index, side) in net.sides.iter().enumerate() {
        assert_eq!(side.frames, [VALUE.to_vec()]);
        // Départ simultané : le plus petit écarte la demande du plus grand.
        let expected = u64::from(index == smaller());
        assert_eq!(side.link.stats().refused_handshake, expected);
        assert_eq!(side.link.stats().unauthenticated, 0);
    }
    assert!(!net.sides[0]
        .wire
        .iter()
        .any(|bytes| bytes.windows(VALUE.len()).any(|window| window == VALUE)));
}

#[test]
fn thirty_seeds_at_thirty_percent_loss_open_one_common_session_at_the_link() {
    let mut slowest = 0;
    for seed in 0..30 {
        let mut net = Net::with_entropy(seed);
        let mut draw = seed;
        // Générateur congruentiel : les pertes ne dépendent que de la graine.
        let mut lost = move |_: usize, _: &[u8]| {
            draw = draw
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (draw >> 33) % 10 < 3
        };
        let mut turns = 0;
        while !net.agreed() {
            assert!(turns < 6_000, "graine {seed} : pas de session commune");
            net.turn(&mut lost);
            turns += 1;
        }
        slowest = slowest.max(net.now);
        // Le réseau redevenu sain, les deux liens s'entendent et se lisent.
        net.run(300);
        assert!(net.agreed(), "graine {seed}");
        for from in 0..2 {
            net.send(from, VALUE).unwrap();
        }
        net.run(2);
        for side in &net.sides {
            assert_eq!(side.frames, [VALUE.to_vec()], "graine {seed}");
        }
    }
    eprintln!("30 graines à 30 % : session commune en {slowest} ms simulées au plus");
}

#[test]
fn nothing_is_sent_before_a_session_and_the_bytes_are_rendered() {
    let mut side = Side::new(0, 0);
    let peer = Destination::Peer(id(1));
    for turn in 0..2 {
        assert_eq!(
            side.link.send(&peer, frame(VALUE)),
            Err(TransportError::Unreachable),
            "{turn}"
        );
        assert_eq!(side.link.release(Millis(0)), ReleasedBytes(VALUE.len()));
        side.link.poll(Millis(0)).unwrap();
        side.pipe.take_sent();
    }
}

#[test]
fn only_the_neighbor_can_be_addressed_and_the_budget_is_exact() {
    let mut net = Net::opened();
    let link = &mut net.sides[0].link;
    for to in [Destination::Broadcast, Destination::Peer(id(0))] {
        assert_eq!(
            link.send(&to, frame(VALUE)),
            Err(TransportError::Unreachable)
        );
    }
    let max = 1_232 - NOISE_OVERHEAD.0;
    assert_eq!(link.budget(), LinkBudget(max));
    let peer = Destination::Peer(id(1));
    assert_eq!(
        link.send(&peer, frame(&vec![1; max + 1])),
        Err(TransportError::FrameTooLarge { len: max + 1, max })
    );
    assert_eq!(net.take(0), Vec::<Vec<u8>>::new());
    let sealed = net.sealed(0, &vec![1; max]);
    assert_eq!(sealed.len(), 1_232);
    net.receive(1, &sealed);
    assert_eq!(net.sides[1].frames, [vec![1; max]]);
}

#[test]
fn an_empty_frame_of_the_caller_is_not_emitted() {
    let mut net = Net::opened();
    assert_eq!(net.send(0, &[]), Ok(()));
    assert_eq!(net.take(0), Vec::<Vec<u8>>::new());
    assert_eq!(net.sides[0].link.release(Millis(0)), ReleasedBytes(0));
}

fn open(budget: usize) -> Result<NoiseLink<Pipe, Draws>, BudgetTooSmall> {
    NoiseLink::open(
        Pipe::default(),
        identity(0),
        id(1),
        HandshakeTiming::default(),
        Draws::default(),
        LinkBudget(budget),
    )
}

#[test]
fn the_budget_is_refused_under_200_and_stops_at_the_longest_noise_message() {
    let Err(refused) = open(224) else {
        panic!("ouvert sous 200 o");
    };
    assert_eq!(
        (refused.inner, refused.overhead),
        (LinkBudget(224), NOISE_OVERHEAD)
    );
    assert_eq!(open(225).unwrap().budget(), LinkBudget(200));
    assert_eq!(open(65_544).unwrap().budget(), LinkBudget(65_519));
    assert_eq!(open(usize::MAX).unwrap().budget(), LinkBudget(65_519));
}

#[test]
fn nothing_is_read_before_the_first_poll() {
    let mut net = Net::new();
    net.sides[0].link.poll(Millis(0)).unwrap();
    let request = net.take(0).remove(0);
    net.deliver(1, &request);
    net.sides[1].read();
    assert!(!net.sides[1].link.more_to_read());
    assert_eq!(net.sides[1].pipe.0.borrow().incoming.len(), 1);
    net.sides[1].link.poll(Millis(0)).unwrap();
    net.sides[1].pipe.take_sent();
    net.sides[1].read();
    assert_eq!(net.sides[1].pipe.0.borrow().incoming.len(), 0);
    assert_eq!(net.take(1).len(), 1, "pas de réponse");
}

#[test]
fn one_handshake_message_is_processed_per_call_and_the_data_behind_is_kept() {
    let mut net = Net::opened();
    let data = net.sealed(1, VALUE);
    // La demande d'un autre échange : trois fois la même, trois réponses.
    let mut other = Net::new();
    other.sides[1].link.poll(Millis(0)).unwrap();
    let request = other.take(1).remove(0);
    for _ in 0..3 {
        net.deliver(0, &request);
    }
    net.deliver(0, &data);
    for answered in 1..=3 {
        assert_eq!(net.sides[0].link.poll_recv(), None, "{answered}");
        assert!(net.sides[0].link.more_to_read());
        assert_eq!(net.take(0).len(), 1, "{answered}");
    }
    let read = net.sides[0].link.poll_recv().map(|(_, frame)| frame.bytes);
    assert_eq!(read, Some(VALUE.to_vec()));
    assert_eq!(net.sides[0].link.poll_recv(), None);
    assert!(!net.sides[0].link.more_to_read());
}

#[test]
fn a_message_refused_for_its_size_or_type_does_not_stop_the_reading() {
    let mut net = Net::opened();
    let before = net.sides[0].link.stats();
    let data = net.sealed(1, VALUE);
    let mut unknown = vec![9; 40];
    let cut = vec![1; 20];
    net.deliver(0, &[]);
    net.deliver(0, &cut);
    net.deliver(0, &unknown);
    unknown[0] = 0;
    net.deliver(0, &unknown);
    net.deliver(0, &garbage(1)[..24]);
    net.sides[0].pipe.deliver(id(0), &data);
    net.deliver(0, &data);
    let read = net.sides[0].link.poll_recv().map(|(_, frame)| frame.bytes);
    assert_eq!(read, Some(VALUE.to_vec()));
    let stats = net.sides[0].link.stats();
    assert_eq!((stats.malformed, stats.foreign_peer), (5, 1), "{stats:?}");
    assert_eq!(stats.unauthenticated, before.unauthenticated);
    assert_eq!(stats.refused_handshake, before.refused_handshake);
}

#[test]
fn any_altered_truncated_or_foreign_frame_is_refused_and_the_window_does_not_move() {
    let mut net = Net::opened();
    let sealed = net.sealed(1, VALUE);
    let mut other = Net::opened_with(7);
    let foreign = other.sealed(1, VALUE);
    for at in 0..sealed.len() {
        for flip in [0x01, 0x80] {
            let mut altered = sealed.clone();
            altered[at] ^= flip;
            net.receive(0, &altered);
        }
    }
    for len in 0..sealed.len() {
        net.receive(0, &sealed[..len]);
    }
    net.receive(0, &foreign);
    assert_eq!(net.sides[0].frames, Vec::<Vec<u8>>::new());
    assert_eq!(net.sides[0].link.stats().replayed, 0);
    net.receive(0, &sealed);
    assert_eq!(net.sides[0].frames, [VALUE.to_vec()]);
}

#[test]
fn losses_and_disorder_keep_the_other_frames_and_a_replay_is_dropped() {
    let mut net = Net::opened();
    let sealed: Vec<Vec<u8>> = (0..130u8).map(|n| net.sealed(1, &[n])).collect();
    // La plus récente d'abord, puis le reste à l'envers : les deux plus anciennes sortent de la
    // fenêtre, la 2 est à 127 derrière.
    for bytes in sealed.iter().rev() {
        net.receive(0, bytes);
    }
    let read: Vec<u8> = net.sides[0].frames.iter().map(|frame| frame[0]).collect();
    assert_eq!(read, (2..130).rev().collect::<Vec<u8>>());
    assert_eq!(net.sides[0].link.stats().replayed, 2);
    net.receive(0, &sealed[129]);
    assert_eq!(net.sides[0].link.stats().replayed, 3);
    assert_eq!(net.sides[0].frames.len(), 128);
}

#[test]
fn a_silent_link_asks_again_only_for_a_well_formed_frame_it_cannot_read() {
    let mut net = Net::opened();
    net.sleep(31_000);
    for bytes in [&garbage(1)[..24], &[9; 40], &[]] {
        net.receive(0, bytes);
        assert_eq!(net.take(0), Vec::<Vec<u8>>::new());
    }
    net.receive(0, &garbage(1));
    let sent = net.take(0);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0][0], sent[0].len()), (1, MESSAGE_1_LEN));
    assert_eq!(net.sides[0].link.stats().unauthenticated, 1);
}

/// Un type inconnu n'entre pas dans la règle du doute, même sur une trame par ailleurs bien
/// formée et après le silence exigé.
#[test]
fn a_frame_of_unknown_type_is_counted_malformed_and_asks_nothing() {
    let mut net = Net::opened();
    net.sleep(31_000);
    for kind in [0, 5, 0xff] {
        let mut unknown = garbage(1);
        unknown[0] = kind;
        net.receive(0, &unknown);
    }
    assert_eq!(net.take(0), Vec::<Vec<u8>>::new());
    let stats = net.sides[0].link.stats();
    assert_eq!((stats.malformed, stats.unauthenticated), (3, 0));
}

#[test]
fn a_replaced_session_has_a_new_window_and_counter_and_its_age_is_told() {
    let mut net = Net::opened();
    let old = net.sides[0].session().unwrap();
    for _ in 0..3 {
        net.sealed(0, VALUE);
    }
    let late = net.sealed(1, VALUE);
    net.receive(0, &late);
    net.renew(0);
    let new = net.sides[0].session().unwrap();
    for side in &net.sides {
        let [LinkEvent::Replaced {
            previous,
            session,
            age,
        }] = side.events[..]
        else {
            panic!("{:?}", side.events);
        };
        assert_eq!((previous, session), (old, new));
        // Ouverte avant le sommeil de 31 s, remplacée dans les 2 s qui le suivent.
        assert!(
            (DelayMillis(31_000)..DelayMillis(35_000)).contains(&age),
            "{age:?}"
        );
    }
    let first = net.sealed(0, VALUE);
    assert_eq!(first[1..9], 0_u64.to_be_bytes(), "émise sous la nouvelle");
    // Le rejeu sous l'ancienne est écarté.
    net.receive(0, &late);
    assert_eq!(net.sides[0].link.stats().replayed, 1);
    // Elle avait été lue une fois, avant le remplacement.
    assert_eq!(net.sides[0].frames, [VALUE.to_vec()]);
}

/// Une trame de `from` scellée avant le remplacement de la session, encore en vol après.
fn in_flight_across_a_replacement() -> (Net, Vec<u8>) {
    let mut net = Net::opened();
    let in_flight = net.sealed(1, b"old");
    net.renew(0);
    (net, in_flight)
}

/// Lue, elle ne prouve pas la nouvelle : ni le silence exigé ne repart, ni l'ancienne n'est
/// oubliée.
#[test]
fn a_data_frame_of_the_replaced_session_does_not_count_for_the_new_one() {
    let mut net = Net::opened();
    let in_flight = [net.sealed(1, b"one"), net.sealed(1, b"two")];
    net.renew(0);
    net.sleep(31_000);
    net.receive(0, &in_flight[0]);
    net.receive(0, &in_flight[1]);
    assert_eq!(net.sides[0].frames, [b"one".to_vec(), b"two".to_vec()]);
    assert_eq!(net.take(0), Vec::<Vec<u8>>::new());
    net.sleep(31_000);
    net.receive(0, &garbage(6));
    assert_eq!(net.take(0).len(), 1);
}

#[test]
fn the_replaced_session_is_no_longer_read_long_after_a_data_frame_of_the_new_one() {
    let (mut net, in_flight) = in_flight_across_a_replacement();
    net.receive(0, &in_flight);
    assert_eq!(net.sides[0].frames, [b"old".to_vec()]);

    let (mut net, in_flight) = in_flight_across_a_replacement();
    let first = net.sealed(1, VALUE);
    net.receive(0, &first);
    net.sleep(31_000);
    net.receive(0, &in_flight);
    assert_eq!(net.sides[0].frames, [VALUE.to_vec()]);
    assert_eq!(net.sides[0].link.stats().unauthenticated, 2);
}

#[test]
fn a_frame_of_the_old_session_10_s_behind_the_first_new_data_is_counted_and_asks_nothing() {
    let (mut net, in_flight) = in_flight_across_a_replacement();
    let first = net.sealed(1, VALUE);
    net.receive(0, &first);
    net.sleep(10_000);
    let before = net.sides[0].link.stats().unauthenticated;
    net.receive(0, &in_flight);
    assert_eq!(net.sides[0].link.stats().unauthenticated, before + 1);
    assert_eq!(net.take(0), Vec::<Vec<u8>>::new());
}

#[test]
fn the_replaced_session_is_unreadable_after_five_minutes() {
    for (age, read) in [(299_900, true), (300_000, false)] {
        let mut net = Net::opened();
        let in_flight = net.sealed(1, VALUE);
        net.sleep(31_000);
        net.deliver(0, &garbage(0x5a));
        for _ in 0..20 {
            if net.sides[0].events.is_empty() {
                net.turn(|_, _| false);
            }
        }
        assert_eq!(net.sides[0].events.len(), 1);
        // La session a été remplacée à l'heure du sondage d'il y a deux tours.
        net.sleep(age - 2 * STEP);
        net.receive(0, &in_flight);
        assert_eq!(!net.sides[0].frames.is_empty(), read, "{age}");
    }
}

#[test]
fn replays_neither_prolong_the_silence_nor_ask_for_anything() {
    let mut net = Net::opened();
    let held = net.sealed(1, VALUE);
    net.receive(0, &held);
    net.renew(0);
    let current = net.sealed(1, VALUE);
    net.receive(0, &current);
    net.sleep(61_000);
    for _ in 0..5 {
        net.receive(0, &current);
    }
    assert_eq!(net.take(0), Vec::<Vec<u8>>::new(), "un rejeu demande");
    net.receive(0, &garbage(2));
    assert_eq!(net.take(0).len(), 1, "un rejeu a compté comme trame reçue");
}

#[test]
fn a_replay_under_the_replaced_session_is_dropped_and_asks_for_nothing() {
    let mut net = Net::opened();
    let held = net.sealed(1, VALUE);
    net.receive(0, &held);
    net.renew(0);
    net.sleep(61_000);
    net.receive(0, &held);
    assert_eq!(net.sides[0].link.stats().replayed, 1);
    assert_eq!(net.take(0), Vec::<Vec<u8>>::new());
}

/// Ce qui sépare les deux nœuds : le plus petit rouvre, et tout ce que le plus grand lui envoie
/// se perd au-delà de son abandon. Le plus grand a alors remplacé la session, pas le plus petit,
/// dont la fenêtre est loin devant le compteur du voisin.
fn separated() -> Net {
    let (small, big) = (smaller(), 1 - smaller());
    let mut net = Net::opened();
    for _ in 0..200 {
        let sealed = net.sealed(big, VALUE);
        net.receive(small, &sealed);
    }
    net.sleep(31_000);
    net.deliver(small, &garbage(3));
    let mut replies = 0;
    net.run_lossy(1_000, |from, _| {
        replies += usize::from(from == big);
        from == big && replies > 1
    });
    assert!(!net.agreed(), "pas de séparation");
    assert!(net.sides.iter().all(|side| side.session().is_some()));
    net
}

#[test]
fn a_counter_already_seen_under_our_session_does_not_hide_the_neighbor_session() {
    let (small, big) = (smaller(), 1 - smaller());
    let mut net = separated();
    let sealed = net.sealed(big, VALUE);
    net.receive(small, &sealed);
    assert_eq!(net.sides[small].link.stats().replayed, 0);
    net.run(100);
    assert!(net.agreed(), "les nœuds ne se sont pas retrouvés");
}

/// Le plus petit ferme une session douteuse : les deux nœuds demandent, son troisième message et
/// les trames du plus grand se perdent jusqu'à son abandon.
#[test]
fn a_closed_session_is_told_emits_nothing_reads_nothing_and_opens_again() {
    let (small, big) = (smaller(), 1 - smaller());
    let mut net = Net::opened();
    net.sleep(31_000);
    for side in 0..2 {
        net.deliver(side, &garbage(4));
    }
    let closed = |net: &Net| {
        let events = net.sides[small].events.iter();
        events
            .filter(|event| matches!(event, LinkEvent::Closed(_)))
            .count()
    };
    for _ in 0..1_200 {
        if closed(&net) > 0 {
            break;
        }
        net.turn(|from, bytes| (from == small && bytes[0] == 3) || (from == big && bytes[0] == 4));
    }
    assert_eq!(closed(&net), 1, "{:?}", net.sides[small].events);
    let Some(LinkEvent::Closed(session)) = net.sides[small].events.last() else {
        panic!("{:?}", net.sides[small].events);
    };
    assert_eq!(
        net.sides[big].session(),
        Some(*session),
        "session que le voisin tient"
    );
    assert_eq!(net.sides[small].session(), None);
    assert_eq!(net.send(small, VALUE), Err(TransportError::Unreachable));
    let under_closed_keys = net.sealed(big, VALUE);
    net.receive(small, &under_closed_keys);
    assert_eq!(net.sides[small].frames, Vec::<Vec<u8>>::new());
    net.run(700);
    assert!(net.agreed());
}

#[test]
fn a_lost_confirmation_until_given_up_ends_with_an_open_link() {
    let mut net = Net::new();
    net.run_lossy(1_500, |_, bytes| bytes.first() == Some(&4));
    assert!(net.sides.iter().any(|side| side.events.is_empty()));
    net.run(700);
    assert!(net.agreed());
}

#[test]
fn each_datagram_of_the_opening_lost_in_turn_still_opens() {
    for lost in 0..8 {
        let mut net = Net::new();
        let mut rank = 0;
        net.run_lossy(900, |_, _| {
            rank += 1;
            rank - 1 == lost
        });
        assert!(net.agreed(), "{lost}");
    }
}

/// Les deux nœuds jusqu'au troisième message de `asking`, pas encore remis.
fn before_third() -> (Net, usize, Vec<u8>) {
    let mut net = Net::new();
    let small = smaller();
    let big = 1 - small;
    net.sides[small].link.poll(Millis(0)).unwrap();
    net.sides[big].link.poll(Millis(0)).unwrap();
    let request = net.take(small).remove(0);
    net.take(big);
    net.receive(big, &request);
    let answer = net.take(big).remove(0);
    net.receive(small, &answer);
    let third = net.take(small).remove(0);
    assert_eq!(third.len(), MESSAGE_LEN);
    (net, small, third)
}

/// Les deux nœuds jusqu'à la confirmation, pas encore remise à `asking`, et la trame de données
/// que le répondeur a émise derrière elle.
fn before_confirmation() -> (Net, usize, Vec<u8>, Vec<u8>) {
    let (mut net, asking, third) = before_third();
    net.receive(1 - asking, &third);
    let confirmation = net.take(1 - asking).remove(0);
    let data = net.sealed(1 - asking, VALUE);
    (net, asking, confirmation, data)
}

#[test]
fn no_frame_comes_out_before_the_opening_is_taken_by_the_asking_side() {
    // La confirmation est perdue : la première trame sous les clés non confirmées l'ouvre.
    let (mut net, asking, _, data) = before_confirmation();
    net.deliver(asking, &data);
    net.deliver(asking, &data);
    let link = &mut net.sides[asking].link;
    for _ in 0..3 {
        assert_eq!(link.poll_recv(), None);
        assert!(!link.more_to_read());
    }
    assert!(matches!(link.poll_event(), Some(LinkEvent::Opened(_))));
    assert!(link.more_to_read());
    let read = link.poll_recv().map(|(_, frame)| frame.bytes);
    assert_eq!(read, Some(VALUE.to_vec()));
    assert_eq!(link.poll_recv(), None);
    assert_eq!(link.stats().replayed, 1);
}

#[test]
fn no_frame_comes_out_before_the_opening_is_taken_by_the_answering_side() {
    let (mut net, asking, third) = before_third();
    let answering = 1 - asking;
    net.deliver(answering, &third);
    assert_eq!(net.sides[answering].link.poll_recv(), None);
    let confirmation = net.take(answering).remove(0);
    net.receive(asking, &confirmation);
    let data = net.sealed(asking, VALUE);
    net.deliver(answering, &data);
    let link = &mut net.sides[answering].link;
    assert_eq!(link.poll_recv(), None);
    assert!(!link.more_to_read());
    assert!(matches!(link.poll_event(), Some(LinkEvent::Opened(_))));
    let read = link.poll_recv().map(|(_, frame)| frame.bytes);
    assert_eq!(read, Some(VALUE.to_vec()));
}

#[test]
fn an_opening_missing_entropy_waits_for_the_next_frame() {
    let (mut net, asking, confirmation, data) = before_confirmation();
    net.sides[asking].failing.set(true);
    net.receive(asking, &confirmation);
    assert_eq!(net.sides[asking].events, []);
    assert_eq!(net.sides[asking].link.stats().refused_handshake, 1);
    assert_eq!(net.sides[asking].link.stats().unauthenticated, 0);
    net.sides[asking].failing.set(false);
    net.receive(asking, &confirmation);
    net.receive(asking, &data);
    assert_eq!(net.sides[asking].events.len(), 1);
    assert_eq!(net.sides[asking].frames, [VALUE.to_vec()]);
    assert_eq!(net.sides[asking].link.stats().replayed, 0);
}

#[test]
fn at_most_64_sessions_are_tried_per_call() {
    // Une seule session tenue, puis une de plus gardée lisible.
    for (replaced, per_call) in [(false, 62), (true, 31)] {
        let mut net = Net::opened();
        if replaced {
            net.renew(0);
        }
        for _ in 0..200 {
            net.deliver(0, &garbage(5));
        }
        let waiting = |net: &Net| net.sides[0].pipe.0.borrow().incoming.len();
        assert_eq!(net.sides[0].link.poll_recv(), None);
        assert_eq!(200 - waiting(&net), per_call);
        assert!(net.sides[0].link.more_to_read());
    }
    assert_eq!(MAX_OPENINGS_PER_POLL, 64);
}

#[test]
fn at_most_64_frames_are_dropped_per_call() {
    let mut net = Net::opened();
    for _ in 0..MAX_DISCARDS_PER_POLL + 1 {
        net.deliver(0, &[]);
    }
    assert_eq!(net.sides[0].link.poll_recv(), None);
    assert!(net.sides[0].link.more_to_read());
    assert_eq!(net.sides[0].link.stats().malformed, 64);
    assert_eq!(net.sides[0].link.poll_recv(), None);
    assert!(!net.sides[0].link.more_to_read());
    assert_eq!(net.sides[0].link.stats().malformed, 65);
}

#[test]
fn a_burst_of_handshake_messages_mixed_with_data_is_read_in_one_turn() {
    let mut net = Net::opened();
    let mut other = Net::new();
    other.sides[1].link.poll(Millis(0)).unwrap();
    let request = other.take(1).remove(0);
    for n in 0..10 {
        let data = net.sealed(1, &[n]);
        net.deliver(0, &request);
        net.deliver(0, &data);
    }
    net.sides[0].read();
    assert_eq!(net.sides[0].frames.len(), 10);
    assert!(net.sides[0].pipe.0.borrow().incoming.is_empty());
}

#[test]
fn the_bytes_of_the_mx_frames_are_rendered_after_the_link_overheads() {
    let mut net = Net::new();
    net.run(20);
    let drain = |net: &mut Net, side: usize, bytes: usize| {
        net.sides[side].pipe.0.borrow_mut().drained = bytes;
        net.sides[side].link.release(Millis(net.now)).0
    };
    for side in 0..2 {
        let overhead: usize = net.sides[side].wire.iter().map(Vec::len).sum();
        assert!(overhead > 0);
        net.send(side, VALUE).unwrap();
        // Le dernier octet des surcoûts, celui de la trame mx compris, ne rend rien.
        assert_eq!(drain(&mut net, side, overhead + NOISE_OVERHEAD.0), 0);
        assert_eq!(drain(&mut net, side, VALUE.len()), VALUE.len());
        assert_eq!(drain(&mut net, side, 1_000), 0);
    }
}

/// L'ouverture ou le remplacement retiré, le moteur repart d'un crédit plein.
#[test]
fn taking_an_event_stops_rendering_what_was_handed_over_before_it() {
    let mut net = Net::opened();
    net.send(0, VALUE).unwrap();
    net.renew(0);
    net.sides[0].pipe.0.borrow_mut().drained = usize::MAX;
    assert_eq!(net.sides[0].link.release(Millis(net.now)), ReleasedBytes(0));
}

#[test]
fn asking_for_an_event_when_there_is_none_keeps_the_bytes_due() {
    let mut net = Net::opened();
    net.send(0, VALUE).unwrap();
    assert_eq!(net.sides[0].link.poll_event(), None);
    net.sides[0].pipe.0.borrow_mut().drained = usize::MAX;
    assert_eq!(
        net.sides[0].link.release(Millis(net.now)),
        ReleasedBytes(VALUE.len())
    );
}

/// L'hôte ne retire rien : le lien cesse de lire, et la file tient l'ouverture et la fermeture.
#[test]
fn the_event_queue_stays_bounded_when_the_host_never_takes_from_it() {
    let small = smaller();
    let mut net = Net::new();
    for _ in 0..3_000 {
        for side in &mut net.sides {
            side.link.poll(Millis(net.now)).unwrap();
            assert_eq!(side.link.poll_recv(), None);
        }
        for from in 0..2 {
            for bytes in net.take(from) {
                if !(from == small && bytes[0] == 3) {
                    net.deliver(1 - from, &bytes);
                }
            }
        }
        net.now += STEP;
    }
    // Le voisin ne lit plus non plus : les nouvelles demandes attendent dans son lien interne.
    assert!(!net.sides[1 - small].pipe.0.borrow().incoming.is_empty());
    let link = &mut net.sides[small].link;
    let events: Vec<LinkEvent> = std::iter::from_fn(|| link.poll_event()).take(10).collect();
    assert!(
        matches!(events[..], [LinkEvent::Opened(a), LinkEvent::Closed(b)] if a == b),
        "{events:?}"
    );
}

#[test]
fn a_clock_that_goes_back_is_borne() {
    let mut net = Net::opened();
    net.now = 0;
    net.run(3);
    net.send(0, VALUE).unwrap();
    net.run(2);
    assert_eq!(net.sides[1].frames, [VALUE.to_vec()]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn no_counter_is_sent_twice_in_a_session_and_no_frame_is_read_twice(
        steps in prop::collection::vec((0usize..2, 0u8..4, any::<usize>()), 1..40),
    ) {
        let mut net = Net::opened();
        let mut emitted: [Vec<Vec<u8>>; 2] = [Vec::new(), Vec::new()];
        let mut counters = std::collections::BTreeSet::new();
        let mut value = 0u32;
        for (from, action, pick) in steps {
            match action {
                0 => {
                    value += 1;
                    if net.send(from, &value.to_be_bytes()).is_ok() {
                        let session = net.sides[from].session().unwrap().0;
                        for sent in net.take(from) {
                            let counter = <[u8; 8]>::try_from(&sent[1..9]).unwrap();
                            prop_assert!(counters.insert((from, session, counter)));
                            emitted[from].push(sent);
                        }
                    }
                }
                1 | 2 => {
                    if !emitted[from].is_empty() {
                        let at = pick % emitted[from].len();
                        let bytes = emitted[from][at].clone();
                        net.receive(1 - from, &bytes);
                    }
                }
                _ => net.renew_lossy(from, |_, _| false),
            }
            net.run(1);
        }
        for side in &net.sides {
            let mut read = side.frames.clone();
            read.sort();
            let total = read.len();
            read.dedup();
            prop_assert_eq!(read.len(), total);
        }
    }
}

#[test]
fn every_request_answered_is_counted_those_of_a_normal_opening_included() {
    let mut net = Net::new();
    net.run(20);
    // Les deux ont demandé à la fois : seul le plus grand a répondu.
    let answered = |net: &Net, side: usize| net.sides[side].link.stats().answered_requests;
    let (small, large) = (smaller(), 1 - smaller());
    assert_eq!((answered(&net, small), answered(&net, large)), (0, 1));
    for side in &mut net.sides {
        side.wire.clear();
    }
    let mut other = Net::new();
    other.sides[small].link.poll(Millis(0)).unwrap();
    let request = other.take(small).remove(0);
    for count in 2..=4 {
        net.receive(large, &request);
        let sent = net.take(large);
        assert_eq!(sent.len(), 1);
        assert_eq!((sent[0][0], sent[0].len()), (2, MESSAGE_LEN));
        assert_eq!(answered(&net, large), count);
    }
    // Une demande de mauvaise taille et une réponse non attendue ne sont pas répondues.
    net.receive(large, &request[..MESSAGE_1_LEN - 1]);
    let mut unexpected = [0; MESSAGE_LEN];
    unexpected[0] = 2;
    net.receive(large, &unexpected);
    assert_eq!(net.take(large), Vec::<Vec<u8>>::new());
    assert_eq!(answered(&net, large), 4);
}

/// Chaque demande arrête son appel de `poll_recv` avec `more_to_read` vrai : sans borne, l'hôte
/// ne sortirait de sa lecture qu'une fois l'afflux fini.
#[test]
fn a_turn_ends_while_frames_still_wait_and_the_link_is_still_polled() {
    let mut net = Net::opened();
    let large = 1 - smaller();
    let mut other = Net::new();
    other.sides[smaller()].link.poll(Millis(0)).unwrap();
    let request = other.take(smaller()).remove(0);
    for _ in 0..100 {
        net.deliver(large, &request);
    }
    net.turn(|_, _| false);
    let waiting = net.sides[large].pipe.0.borrow().incoming.len();
    assert_eq!(waiting, 100 - READS_PER_TURN);
    assert!(net.sides[large].link.more_to_read());
    // Et celle de l'ouverture.
    let answered = net.sides[large].link.stats().answered_requests;
    assert_eq!(answered, 1 + READS_PER_TURN as u64);
}

type Port<'a> = &'a mut dyn SessionTransport<Error = HandshakeError>;

fn port(net: &mut Net, side: usize) -> Port<'_> {
    &mut net.sides[side].link
}

#[test]
fn through_the_port_the_opening_comes_before_the_frame_that_confirmed_the_session() {
    let (mut net, asking, _, data) = before_confirmation();
    net.deliver(asking, &data);
    let link = port(&mut net, asking);
    assert_eq!(link.poll_recv(), None);
    assert_eq!(
        link.poll_event(),
        Some((id(1 - asking), LinkChange::Opened))
    );
    let read = link.poll_recv().map(|(_, frame)| frame.bytes);
    assert_eq!(read, Some(VALUE.to_vec()));
}

/// Des tours où `holder` lit sans retirer d'événement, jusqu'à ce que sa session de lien change.
fn hold_the_change(net: &mut Net, holder: usize) {
    let before = net.sides[holder].session();
    for _ in 0..100 {
        for _ in 0..READS_PER_TURN {
            let _ = net.sides[holder].link.poll_recv();
        }
        if net.sides[holder].session() != before {
            return;
        }
        net.sides[1 - holder].read();
        for side in &mut net.sides {
            side.link.poll(Millis(net.now)).unwrap();
        }
        for from in 0..2 {
            for bytes in net.take(from) {
                net.deliver(1 - from, &bytes);
            }
        }
        net.now += STEP;
    }
    panic!("la session de lien n'a pas changé");
}

/// Le côté 0, qui a demandé le remplacement, et son `Replaced` pas encore retiré.
fn replacement_held() -> Net {
    let mut net = Net::opened();
    net.sleep(31_000);
    net.deliver(0, &garbage(0x5a));
    hold_the_change(&mut net, 0);
    assert!(net.sides[0].session().is_some());
    net
}

/// Le plus petit ferme une session de lien que rien n'a prouvée, et son `Closed` n'est pas
/// encore retiré.
fn closure_held() -> (Net, usize) {
    let (small, big) = (smaller(), 1 - smaller());
    let mut net = Net::opened();
    net.sleep(31_000);
    for side in 0..2 {
        net.deliver(side, &garbage(4));
    }
    for _ in 0..1_200 {
        for side in &mut net.sides {
            side.read();
        }
        let held = net.sides[small].session().is_some();
        for side in &mut net.sides {
            side.link.poll(Millis(net.now)).unwrap();
        }
        // Seul `poll` ferme : rien n'a été lu depuis, la fermeture est en file.
        if held && net.sides[small].session().is_none() {
            return (net, small);
        }
        for from in 0..2 {
            for bytes in net.take(from) {
                if !((from == small && bytes[0] == 3) || (from == big && bytes[0] == 4)) {
                    net.deliver(1 - from, &bytes);
                }
            }
        }
        net.now += STEP;
    }
    panic!("pas de fermeture");
}

#[test]
fn through_the_port_nothing_is_read_while_an_event_waits_then_reading_resumes() {
    let mut net = replacement_held();
    let data = net.sealed(1, VALUE);
    net.deliver(0, &data);
    let link = port(&mut net, 0);
    for _ in 0..3 {
        assert_eq!(link.poll_recv(), None);
    }
    assert!(link.poll_event().is_some());
    let read = link.poll_recv().map(|(_, frame)| frame.bytes);
    assert_eq!(read, Some(VALUE.to_vec()));
}

#[test]
fn through_the_port_a_replacement_is_told_as_replaced() {
    let mut net = replacement_held();
    let link = port(&mut net, 0);
    assert_eq!(link.poll_event(), Some((id(1), LinkChange::Replaced)));
    assert_eq!(link.poll_event(), None);
}

#[test]
fn through_the_port_a_closure_is_told_as_closed() {
    let (mut net, small) = closure_held();
    let link = port(&mut net, small);
    assert_eq!(link.poll_event(), Some((id(1 - small), LinkChange::Closed)));
    assert_eq!(link.poll_event(), None);
}

#[test]
fn through_the_port_a_handshake_message_leaves_more_to_read() {
    let mut net = Net::new();
    net.sides[0].link.poll(Millis(0)).unwrap();
    net.sides[1].link.poll(Millis(0)).unwrap();
    let request = net.take(0).remove(0);
    net.deliver(1, &request);
    let link = port(&mut net, 1);
    assert!(!link.more_to_read());
    assert_eq!(link.poll_recv(), None);
    assert!(link.more_to_read());
}

#[test]
fn through_the_port_a_missing_entropy_is_returned() {
    let mut net = Net::new();
    net.sides[0].failing.set(true);
    assert_eq!(
        port(&mut net, 0).poll(Millis(0)),
        Err(HandshakeError::Entropy(EntropyError))
    );
}

/// Ce qu'un appel rend : l'événement, la trame reçue et `more_to_read`.
type Step = (Option<(NodeId, LinkChange)>, Option<Vec<u8>>, bool);

/// Une ouverture, des données dans les deux sens puis un remplacement, chaque côté étant mené
/// par le port ou par les méthodes propres.
fn driven(through_port: bool) -> (Vec<Step>, [Vec<Vec<u8>>; 2]) {
    let mut net = Net::new();
    let mut steps = Vec::new();
    for turn in 0..60 {
        if turn == 20 {
            for from in 0..2 {
                net.send(from, VALUE).unwrap();
            }
        }
        if turn == 30 {
            net.now += 31_000;
        }
        // Un tour après le saut, les liens ayant gardé la nouvelle heure.
        if turn == 31 {
            net.deliver(0, &garbage(0x5a));
        }
        for (index, side) in net.sides.iter_mut().enumerate() {
            let now = Millis(net.now);
            for _ in 0..4 {
                steps.push(if through_port {
                    let link: Port<'_> = &mut side.link;
                    let event = link.poll_event();
                    let frame = link.poll_recv().map(|(_, frame)| frame.bytes);
                    (event, frame, link.more_to_read())
                } else {
                    let event = side.link.poll_event().map(|event| {
                        let change = match event {
                            LinkEvent::Opened(_) => LinkChange::Opened,
                            LinkEvent::Replaced { .. } => LinkChange::Replaced,
                            LinkEvent::Closed(_) => LinkChange::Closed,
                            LinkEvent::Renewed { .. } => LinkChange::Renewed,
                            _ => panic!("{event:?}"),
                        };
                        (id(1 - index), change)
                    });
                    let frame = side.link.poll_recv().map(|(_, frame)| frame.bytes);
                    (event, frame, side.link.more_to_read())
                });
            }
            if through_port {
                let link: Port<'_> = &mut side.link;
                link.poll(now).unwrap();
            } else {
                side.link.poll(now).unwrap();
            }
        }
        for from in 0..2 {
            for bytes in net.take(from) {
                net.deliver(1 - from, &bytes);
            }
        }
        net.now += STEP;
    }
    (steps, net.sides.map(|side| side.wire))
}

#[test]
fn the_port_returns_exactly_what_the_own_methods_return() {
    let (steps, wire) = driven(false);
    let told = |change| {
        steps
            .iter()
            .any(|step| matches!(step.0, Some((_, told)) if told == change))
    };
    assert!(told(LinkChange::Opened) && told(LinkChange::Replaced));
    assert!(steps.iter().any(|step| step.1.is_some()));
    assert!(steps.iter().any(|step| step.2));
    assert_eq!(driven(true), (steps, wire));
}

#[test]
fn is_up_is_false_before_any_session() {
    let mut net = Net::new();
    assert!(!port(&mut net, 0).is_up(&id(1)));
}

#[test]
fn is_up_is_false_while_the_opening_waits() {
    let (mut net, asking, confirmation, _) = before_confirmation();
    net.deliver(asking, &confirmation);
    let link = port(&mut net, asking);
    assert_eq!(link.poll_recv(), None);
    assert!(!link.is_up(&id(1 - asking)));
}

#[test]
fn is_up_is_true_once_the_opening_is_taken() {
    let (mut net, asking, confirmation, _) = before_confirmation();
    net.deliver(asking, &confirmation);
    let link = port(&mut net, asking);
    assert_eq!(link.poll_recv(), None);
    assert!(link.poll_event().is_some());
    assert!(link.is_up(&id(1 - asking)));
}

#[test]
fn is_up_stays_true_while_the_replacement_waits() {
    let mut net = replacement_held();
    assert!(port(&mut net, 0).is_up(&id(1)));
}

#[test]
fn is_up_is_true_once_the_replacement_is_taken() {
    let mut net = replacement_held();
    let link = port(&mut net, 0);
    assert!(link.poll_event().is_some());
    assert!(link.is_up(&id(1)));
}

#[test]
fn is_up_stays_true_while_the_closure_waits() {
    let (mut net, small) = closure_held();
    assert!(port(&mut net, small).is_up(&id(1 - small)));
}

#[test]
fn is_up_is_false_once_the_closure_is_taken() {
    let (mut net, small) = closure_held();
    let link = port(&mut net, small);
    assert!(link.poll_event().is_some());
    assert!(!link.is_up(&id(1 - small)));
}

#[test]
fn is_up_is_false_for_another_peer_than_the_neighbor() {
    let mut net = Net::opened();
    assert!(!port(&mut net, 0).is_up(&id(0)));
}

/// Fait écouler le lien interne de `side` par petits bouts et rend la somme annoncée. Rien n'est
/// annoncé ensuite, quoi que le lien interne écoule encore.
fn announced(side: &mut Side, now: u64) -> usize {
    let mut total = 0;
    for _ in 0..200 {
        side.pipe.0.borrow_mut().drained = 40;
        total += side
            .link
            .poll_released(Millis(now))
            .map_or(0, |(_, bytes)| bytes.0);
    }
    side.pipe.0.borrow_mut().drained = 1_000_000;
    assert_eq!(side.link.poll_released(Millis(now)), None);
    total
}

/// Comme la façade : `poll_released` est appelé avant le premier événement retiré.
fn announcing(mut net: Net) -> Net {
    for side in &mut net.sides {
        assert_eq!(side.link.poll_released(Millis(0)), None);
    }
    net
}

#[test]
fn announced_bytes_outlive_the_opening_of_the_session() {
    let mut net = announcing(Net::new());
    assert!(net.send(0, VALUE).is_err());
    net.run(20);
    assert!(matches!(net.sides[0].events[..], [LinkEvent::Opened(_)]));
    net.send(0, VALUE).unwrap();
    assert_eq!(announced(&mut net.sides[0], net.now), 2 * VALUE.len());
}

#[test]
fn announced_bytes_outlive_a_replacement_of_the_session() {
    let mut net = announcing(Net::new()).open();
    net.send(0, VALUE).unwrap();
    net.renew(0);
    assert!(matches!(
        net.sides[0].events[..],
        [LinkEvent::Replaced { .. }]
    ));
    net.send(0, VALUE).unwrap();
    assert_eq!(announced(&mut net.sides[0], net.now), 2 * VALUE.len());
}

#[test]
fn announced_bytes_outlive_a_renewal_of_the_session() {
    let mut net = announcing(Net::new()).open();
    net.send(0, VALUE).unwrap();
    net.sleep(86_400_000 + 60_000);
    net.run(20);
    assert!(matches!(
        net.sides[0].events[..],
        [LinkEvent::Renewed { .. }]
    ));
    net.send(0, VALUE).unwrap();
    assert_eq!(announced(&mut net.sides[0], net.now), 2 * VALUE.len());
}
