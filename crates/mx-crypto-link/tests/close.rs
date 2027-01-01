//! Fermeture et réouverture d'un lien `noise` par l'hôte, à temps simulé.

#[expect(dead_code, reason = "les identités fixes servent aux autres tests")]
mod common;
#[expect(dead_code, reason = "une partie du fil simulé sert aux autres tests")]
#[path = "common/noise.rs"]
mod harness;

use harness::{garbage, id, smaller, Net, Side, MESSAGE_1_LEN, MESSAGE_LEN};
use mx_core::Millis;
use mx_crypto_link::{LinkEvent, MAX_DISCARDS_PER_POLL};
use mx_ports::{Destination, SessionTransport, Transport, TransportError};

const VALUE: &[u8] = b"mx frame";
const HOUR: u64 = 3_600_000;

fn close(net: &mut Net, side: usize) {
    SessionTransport::close(&mut net.sides[side].link, &id(1 - side));
}

fn reopen(net: &mut Net, side: usize) {
    SessionTransport::reopen(&mut net.sides[side].link, &id(1 - side));
}

fn is_up(net: &Net, side: usize) -> bool {
    SessionTransport::is_up(&net.sides[side].link, &id(1 - side))
}

fn poll(side: &mut Side, now: u64) {
    side.link.poll(Millis(now)).unwrap();
}

/// Le côté `side` ne rend rien : ni émission, ni trame, ni événement, ni session de lien.
fn assert_silent(net: &mut Net, side: usize) {
    assert_eq!(net.take(side), Vec::<Vec<u8>>::new());
    assert_eq!(net.sides[side].frames, Vec::<Vec<u8>>::new());
    assert_eq!(net.sides[side].events, []);
    assert_eq!(net.sides[side].session(), None);
    assert!(!is_up(net, side));
}

/// Avance l'heure du côté `side` au-delà de toutes les échéances.
fn pass_every_deadline(net: &mut Net, side: usize) {
    for wait in [500, 30_000, HOUR, 25 * HOUR, HOUR, 24 * HOUR] {
        net.now += wait;
        poll(&mut net.sides[side], net.now);
        net.sides[side].read();
    }
}

#[test]
fn a_closed_link_is_down_sends_nothing_and_renders_what_it_refuses() {
    let mut net = Net::opened();
    close(&mut net, 0);
    assert!(!is_up(&net, 0));
    assert_eq!(net.send(0, VALUE), Err(TransportError::Unreachable));
    pass_every_deadline(&mut net, 0);
    assert_silent(&mut net, 0);
}

#[test]
fn a_closed_link_answers_and_renders_nothing_the_neighbor_sends() {
    // Tout ce que le voisin a émis pour ouvrir (demande, réponse ou message 3, confirmation),
    // puis une trame de données.
    let mut other = Net::new();
    other.run(20);
    for (from, sender) in other.sides.iter().enumerate() {
        let mut net = Net::with_entropy(1).open();
        let to = 1 - from;
        let mut replayed = sender.wire.clone();
        assert!(replayed.iter().any(|bytes| bytes.len() == MESSAGE_1_LEN));
        assert!(replayed.iter().any(|bytes| bytes.len() == MESSAGE_LEN));
        replayed.push(net.sealed(from, VALUE));
        let before = net.sides[to].link.stats();
        close(&mut net, to);
        for bytes in &replayed {
            net.receive(to, bytes);
        }
        assert_silent(&mut net, to);
        assert_eq!(net.sides[to].link.stats(), before);
    }
}

#[test]
fn a_closed_link_empties_the_inner_link_a_bounded_number_of_frames_per_call() {
    let mut net = Net::opened();
    let old = net.sealed(1, VALUE);
    for _ in 0..=MAX_DISCARDS_PER_POLL {
        net.deliver(0, &old);
    }
    close(&mut net, 0);
    assert_eq!(net.sides[0].link.poll_recv(), None);
    assert!(net.sides[0].link.more_to_read());
    assert_eq!(net.sides[0].pipe.0.borrow().incoming.len(), 1);
    assert_eq!(net.sides[0].link.poll_recv(), None);
    assert!(!net.sides[0].link.more_to_read());
    assert!(net.sides[0].pipe.0.borrow().incoming.is_empty());
}

#[test]
fn closing_keeps_saying_there_is_more_to_read_while_frames_wait() {
    let mut net = Net::opened();
    for _ in 0..=MAX_DISCARDS_PER_POLL {
        net.deliver(0, &[0]);
    }
    assert_eq!(net.sides[0].link.poll_recv(), None);
    assert!(net.sides[0].link.more_to_read());
    close(&mut net, 0);
    assert!(net.sides[0].link.more_to_read());
    assert_eq!(net.sides[0].pipe.0.borrow().incoming.len(), 1);
}

/// Les deux liens arrêtés au cours d'une ouverture demandée par le plus petit `NodeId`, après
/// `messages` messages de poignée de main remis ; son émetteur et le suivant, pas encore remis.
fn opening(messages: usize) -> (Net, usize, Vec<u8>) {
    let mut net = Net::new();
    let asking = smaller();
    for side in &mut net.sides {
        poll(side, 0);
    }
    // La demande du plus grand se perd : il répond à celle du plus petit.
    net.take(1 - asking);
    let mut from = asking;
    let mut message = net.take(asking).remove(0);
    for _ in 0..messages {
        from = 1 - from;
        net.receive(from, &message);
        message = net.take(from).remove(0);
    }
    (net, from, message)
}

#[test]
fn closing_during_an_opening_ends_it() {
    // Demande envoyée, réponse envoyée, session de lien non confirmée.
    for sent in 0..3 {
        let (mut net, from, next) = opening(sent);
        close(&mut net, from);
        net.receive(1 - from, &next);
        // La suite de l'échange, que le côté fermé reçoit après coup.
        for bytes in net.take(1 - from) {
            net.receive(from, &bytes);
        }
        pass_every_deadline(&mut net, from);
        assert_silent(&mut net, from);
    }
}

/// Le côté `asking` a lu la trame qui confirme sa session de lien : l'événement et la trame
/// attendent.
fn confirming_frame_held() -> (Net, usize) {
    let (mut net, asking, third) = opening(2);
    let answering = 1 - asking;
    net.receive(answering, &third);
    net.take(answering);
    let data = net.sealed(answering, VALUE);
    net.deliver(asking, &data);
    assert_eq!(net.sides[asking].link.poll_recv(), None);
    assert!(net.sides[asking].session().is_some());
    (net, asking)
}

#[test]
fn nothing_read_before_the_closing_is_rendered_after_it() {
    for reopened in [false, true] {
        let (mut net, side) = confirming_frame_held();
        close(&mut net, side);
        if reopened {
            reopen(&mut net, side);
        }
        assert_eq!(net.sides[side].link.poll_event(), None);
        assert_eq!(net.sides[side].link.poll_recv(), None);
        assert!(!is_up(&net, side));
    }
}

#[test]
fn closing_an_unproven_session_produces_no_closed_event() {
    let mut net = Net::opened();
    close(&mut net, 0);
    pass_every_deadline(&mut net, 0);
    reopen(&mut net, 0);
    net.run(20);
    assert!(net.agreed());
    let session = net.sides[0].session().unwrap();
    assert_eq!(net.sides[0].events, [LinkEvent::Opened(session)]);
}

#[test]
fn a_reopened_link_asks_anew_and_the_neighbor_left_open_sees_a_replacement() {
    let mut net = Net::new();
    net.run(20);
    let old_session = net.sides[0].session().unwrap();
    let old_requests: Vec<_> = net.sides[0]
        .wire
        .iter()
        .filter(|bytes| bytes.len() == MESSAGE_1_LEN)
        .cloned()
        .collect();
    let old_frame = net.sealed(1, VALUE);
    net.sides[1].events.clear();
    close(&mut net, 0);
    reopen(&mut net, 0);
    assert!(!is_up(&net, 0));
    poll(&mut net.sides[0], net.now);
    let request = net.take(0);
    assert_eq!(request.len(), 1);
    assert_eq!(request[0].len(), MESSAGE_1_LEN);
    assert!(!old_requests.contains(&request[0]));
    net.deliver(1, &request[0]);
    net.sides[0].events.clear();
    net.run(20);
    assert!(net.agreed());
    let session = net.sides[0].session().unwrap();
    assert_ne!(session, old_session);
    assert_eq!(net.sides[0].events, [LinkEvent::Opened(session)]);
    assert!(matches!(
        net.sides[1].events[..],
        [LinkEvent::Replaced { previous, session: new, .. }]
            if previous == old_session && new == session
    ));
    for from in 0..2 {
        net.send(from, VALUE).unwrap();
    }
    net.run(2);
    for side in &net.sides {
        assert_eq!(side.frames, [VALUE.to_vec()]);
    }
    let unauthenticated = net.sides[0].link.stats().unauthenticated;
    net.receive(0, &old_frame);
    assert_eq!(net.sides[0].frames, [VALUE.to_vec()]);
    assert_eq!(
        net.sides[0].link.stats().unauthenticated,
        unauthenticated + 1
    );
}

#[test]
fn a_reopened_link_answers_the_same_request_with_a_new_key() {
    let (mut net, answering, answer) = opening(1);
    let request = net.sides[1 - answering].wire.last().unwrap().clone();
    close(&mut net, answering);
    reopen(&mut net, answering);
    net.receive(answering, &request);
    let again = net.take(answering);
    assert_eq!(again.len(), 1);
    assert_ne!(again[0], answer);
}

#[test]
fn after_a_given_up_request_the_retries_start_over_at_the_reopening() {
    let mut net = Net::new();
    let side = &mut net.sides[0];
    // 91,5 s : les huit envois puis l'abandon.
    for turn in 0..=1_000 {
        poll(side, turn * 100);
    }
    net.take(0);
    close(&mut net, 0);
    reopen(&mut net, 0);
    let start = 200_000;
    for (at, sends) in [(0, 1), (499, 0), (500, 1)] {
        poll(&mut net.sides[0], start + at);
        assert_eq!(net.take(0).len(), sends, "à {at} ms");
    }
}

#[test]
fn the_doubt_rule_starts_over_at_the_reopening() {
    let mut net = Net::opened();
    net.sleep(31_000);
    net.receive(0, &garbage(1));
    assert_eq!(net.take(0).len(), 1);
    close(&mut net, 0);
    reopen(&mut net, 0);
    net.run(20);
    assert!(net.agreed());
    // Moins de 60 s après la demande précédente due au doute.
    net.sleep(31_000);
    net.take(0);
    net.receive(0, &garbage(2));
    assert_eq!(net.take(0).len(), 1);
}

#[test]
fn closing_twice_reopens_once() {
    let mut net = Net::opened();
    close(&mut net, 0);
    close(&mut net, 0);
    reopen(&mut net, 0);
    net.run(20);
    assert!(net.agreed());
}

#[test]
fn a_reopening_without_a_closing_and_an_unknown_neighbor_change_nothing() {
    let mut net = Net::opened();
    let session = net.sides[0].session();
    reopen(&mut net, 0);
    SessionTransport::close(&mut net.sides[0].link, &id(0));
    net.send(1, VALUE).unwrap();
    net.run(2);
    assert_eq!(net.sides[0].session(), session);
    assert!(is_up(&net, 0));
    assert_eq!(net.sides[0].frames, [VALUE.to_vec()]);
    assert_eq!(net.sides[0].events, []);
    assert_eq!(net.send(0, VALUE), Ok(()));
    close(&mut net, 0);
    net.take(0);
    SessionTransport::reopen(&mut net.sides[0].link, &id(0));
    poll(&mut net.sides[0], net.now);
    assert_eq!(net.take(0), Vec::<Vec<u8>>::new());
    assert_eq!(net.send(0, VALUE), Err(TransportError::Unreachable));
    assert_eq!(
        net.sides[0].link.send(&Destination::Broadcast, frame()),
        Err(TransportError::Unreachable)
    );
}

fn frame() -> mx_ports::Frame {
    mx_ports::Frame {
        bytes: VALUE.to_vec(),
    }
}
