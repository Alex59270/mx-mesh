//! Renouvellement de la session de lien `noise`, à temps simulé : qui demande et quand, ce que
//! l'hôte apprend, et ce que la session remplacée lit encore.

#[expect(dead_code, reason = "les identités fixes servent aux autres tests")]
mod common;
#[expect(dead_code, reason = "une partie du fil simulé sert aux autres tests")]
#[path = "common/noise.rs"]
mod harness;

use harness::{smaller, Net, Side, STEP};
use mx_core::Millis;
use mx_crypto_link::{DelayMillis, HandshakeTiming, LinkEvent, ReleasedBytes, SessionId};
use mx_ports::{LinkChange, SessionTransport, Transport};

const VALUE: &[u8] = b"mx frame";
const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

/// Comme [`Net::opened`], avec les réglages `timing` des deux côtés.
fn opened_as(timing: HandshakeTiming) -> Net {
    let sides = [0, 1].map(|side| Side::with_timing(side, 0, timing));
    Net { sides, now: 0 }.open()
}

/// Le seul événement de `side`, qui doit être un renouvellement : l'ancienne session, la
/// nouvelle et l'âge de l'ancienne.
fn renewed(net: &Net, side: usize) -> (SessionId, SessionId, u64) {
    match net.sides[side].events[..] {
        [LinkEvent::Renewed {
            previous,
            session,
            age: DelayMillis(age),
        }] => (previous, session, age),
        _ => panic!("côté {side} : {:?}", net.sides[side].events),
    }
}

#[test]
fn the_smaller_node_id_renews_at_24_hours_and_both_sides_say_renewed() {
    let (small, big) = (smaller(), 1 - smaller());
    let mut net = Net::opened();
    let old = net.sides[0].session().unwrap();
    net.sleep(DAY - MINUTE);
    assert!(net.take(small).is_empty() && net.take(big).is_empty());
    net.sleep(MINUTE + 1_000);
    assert!(net.take(big).is_empty(), "le secours n'attend pas");
    net.run(20);
    assert!(net.agreed());
    let new = net.sides[0].session().unwrap();
    assert_ne!(old, new);
    for side in 0..2 {
        let (previous, session, age) = renewed(&net, side);
        assert_eq!((previous, session), (old, new));
        assert!((DAY..DAY + MINUTE).contains(&age), "{age}");
    }
}

#[test]
fn the_larger_node_id_asks_30_minutes_later_when_the_smaller_one_does_not_get_through() {
    let (small, big) = (smaller(), 1 - smaller());
    let mut net = Net::opened();
    net.sleep(DAY + MINUTE);
    assert_eq!(net.take(small).len(), 1);
    net.sleep(29 * MINUTE - 5_000);
    assert!(net.take(big).is_empty());
    net.take(small);
    net.sleep(10_000);
    let sent = net.take(big);
    assert_eq!(sent.len(), 1);
    net.take(small);
    net.receive(small, &sent[0]);
    net.run(30);
    assert!(net.agreed());
}

/// Seuls les messages de poignée de main se perdent : le voisin ne répond à aucune demande.
fn handshake_lost(_: usize, bytes: &[u8]) -> bool {
    bytes[0] != 4
}

#[test]
fn an_unreachable_neighbor_leaves_the_session_usable_and_is_asked_again_an_hour_after_giving_up() {
    let mut net = Net::opened();
    let session = net.sides[0].session();
    net.sleep(DAY - 1_000);
    // Les instants où chacun émet une demande qu'il n'avait pas encore émise, et la minute la plus
    // chargée en demandes, renvois compris.
    let mut asked: [Vec<(u64, Vec<u8>)>; 2] = [Vec::new(), Vec::new()];
    let mut per_minute = std::collections::BTreeMap::new();
    for _ in 0..4 * HOUR / STEP {
        let now = net.now;
        net.turn(|from, bytes| {
            if bytes[0] == 1 {
                *per_minute.entry((from, now / MINUTE)).or_insert(0) += 1;
                if asked[from].iter().all(|(_, known)| known != bytes) {
                    asked[from].push((now, bytes.to_vec()));
                }
            }
            handshake_lost(from, bytes)
        });
    }
    for series in &asked {
        assert!((3..=4).contains(&series.len()), "{}", series.len());
        for pair in series.windows(2) {
            let gap = pair[1].0 - pair[0].0;
            // Une série dure 91,5 s puis 240 s, et l'attente court depuis son abandon.
            assert!((HOUR + 90_000..HOUR + 5 * MINUTE).contains(&gap), "{gap}");
        }
    }
    assert!(per_minute.values().all(|&sent| sent <= 8), "{per_minute:?}");
    assert_eq!(net.sides[0].session(), session);
    net.send(0, VALUE).unwrap();
    net.run(2);
    assert_eq!(net.sides[1].frames, [VALUE.to_vec()]);
    assert!(net.sides.iter().all(|side| side.events.is_empty()));

    // Le voisin revenu, l'essai suivant aboutit, sans second remplacement.
    // 1 h 10 min.
    net.run(42_000);
    assert!(net.agreed() && net.sides[0].session() != session);
    for side in 0..2 {
        renewed(&net, side);
    }
}

#[test]
fn both_asking_at_once_ends_in_one_session_renewed_once() {
    let mut net = Net::opened();
    net.sleep(DAY + 31 * MINUTE);
    net.run(100);
    assert!(net.agreed());
    for side in 0..2 {
        renewed(&net, side);
    }
}

/// Le côté `restarted` repart avec un lien neuf quand la session a `age`, après `off` sans rien
/// porter. Rend ce que l'autre côté a appris.
fn restarted_at(restarted: usize, age: u64, off: u64) -> Vec<LinkEvent> {
    let mut net = Net::opened();
    let survivor = 1 - restarted;
    net.sleep(age - off - net.now);
    net.take(0);
    net.take(1);
    net.now += off;
    net.sides[restarted] = Side::new(restarted, 9);
    net.run(600);
    assert!(net.agreed(), "{restarted} à {age}");
    assert!(matches!(
        net.sides[restarted].events[..],
        [LinkEvent::Opened(_)]
    ));
    net.sides[survivor].events.clone()
}

#[test]
fn a_neighbor_restarting_before_23_h_50_is_replaced_and_after_it_renewed() {
    for restarted in 0..2 {
        for (age, renewal) in [
            (DAY - 11 * MINUTE, false),
            (DAY - 9 * MINUTE, true),
            (DAY, true),
            (DAY + 2 * HOUR, true),
        ] {
            let events = restarted_at(restarted, age, 2_000);
            let told = match events[..] {
                [LinkEvent::Replaced { .. }] => false,
                [LinkEvent::Renewed { .. }] => true,
                _ => panic!("{restarted} à {age} : {events:?}"),
            };
            assert_eq!(told, renewal, "{restarted} à {age}");
        }
    }
}

#[test]
fn a_frame_of_the_replaced_session_is_read_9_s_after_the_first_new_data_and_not_11_s() {
    for (after, read) in [(9_000, true), (11_000, false)] {
        let mut net = Net::opened();
        let late = net.sealed(1, b"old");
        net.renew(0);
        let first = net.sealed(1, VALUE);
        net.receive(0, &first);
        net.sleep(after);
        net.receive(0, &late);
        assert_eq!(net.sides[0].frames.len() == 2, read, "{after}");
    }
}

#[test]
fn the_time_after_the_first_new_data_is_set_by_the_host_and_stops_at_previous_kept() {
    // (réglage, `previous_kept`, attente, lue).
    for (after_data, kept, wait, read) in [
        (0, 300_000, 0, false),
        // La première donnée est datée d'un tour avant le début de l'attente.
        (20_000, 300_000, 19_800, true),
        (20_000, 300_000, 19_900, false),
        (900_000, 40_000, 35_000, true),
        (900_000, 40_000, 40_000, false),
    ] {
        let mut timing = HandshakeTiming::default();
        timing.previous_after_data = DelayMillis(after_data);
        timing.previous_kept = DelayMillis(kept);
        let mut net = opened_as(timing);
        let late = net.sealed(1, b"old");
        net.renew(0);
        let first = net.sealed(1, VALUE);
        net.receive(0, &first);
        net.sleep(wait);
        net.receive(0, &late);
        assert_eq!(
            net.sides[0].frames.len() == 2,
            read,
            "{after_data} {kept} {wait}"
        );
    }
}

#[test]
fn a_renewal_delay_out_of_bounds_is_brought_back_without_any_burst() {
    let week = 7 * DAY;
    for (set, due) in [(0, HOUR), (1, HOUR), (2 * HOUR, 2 * HOUR), (u64::MAX, week)] {
        let mut timing = HandshakeTiming::default();
        timing.renew_after = DelayMillis(set);
        let mut net = opened_as(timing);
        net.sleep(due - MINUTE);
        net.run(10);
        assert!(net.sides.iter().all(|side| side.events.is_empty()), "{set}");
        net.sleep(MINUTE + 1_000);
        net.run(100);
        for side in 0..2 {
            renewed(&net, side);
        }
        // Une ouverture, pas une suite d'ouvertures : la session neuve attend son tour.
        let session = net.sides[0].session();
        net.run(1_000);
        assert_eq!(net.sides[0].session(), session, "{set}");
        let requests = net.sides[smaller()].wire.iter().filter(|m| m[0] == 1);
        assert_eq!(requests.count(), 1, "{set}");
    }
}

#[test]
fn a_clock_that_goes_back_counts_the_delay_from_the_earlier_time() {
    let mut net = Net::new();
    net.now = 10 * HOUR;
    net.run(20);
    assert!(net.agreed());
    for side in &mut net.sides {
        side.events.clear();
    }
    // L'heure repart de zéro : l'échéance se compte de là, et non de l'ouverture à 10 h.
    net.now = 0;
    net.sleep(0);
    net.sleep(DAY - MINUTE);
    assert!(net.sides.iter().all(|side| side.link.session().is_some()));
    net.run(10);
    assert!(net.sides.iter().all(|side| side.events.is_empty()));
    net.sleep(MINUTE + 1_000);
    net.run(30);
    for side in 0..2 {
        let (_, _, age) = renewed(&net, side);
        assert!(age >= DAY, "{age}");
    }
}

/// Le plus petit, qui a demandé le renouvellement, et son événement pas encore retiré.
fn renewal_held() -> (Net, usize) {
    let holder = smaller();
    let mut net = Net::opened();
    net.send(holder, VALUE).unwrap();
    net.take(holder);
    net.sleep(DAY + 1_000);
    let before = net.sides[holder].session();
    while net.sides[holder].session() == before {
        net.sides[1 - holder].read();
        let _ = net.sides[holder].link.poll_recv();
        for side in &mut net.sides {
            side.link.poll(Millis(net.now)).unwrap();
        }
        for from in 0..2 {
            for bytes in net.take(from) {
                net.deliver(1 - from, &bytes);
            }
        }
        net.now += STEP;
        assert!(net.now < 2 * DAY, "pas de renouvellement");
    }
    (net, holder)
}

#[test]
fn through_the_port_a_renewal_is_told_as_renewed_and_the_bytes_stay_due() {
    let (mut net, holder) = renewal_held();
    let neighbor = harness::id(1 - holder);
    let link: &mut dyn SessionTransport<Error = _> = &mut net.sides[holder].link;
    assert!(link.is_up(&neighbor));
    assert_eq!(link.poll_event(), Some((neighbor, LinkChange::Renewed)));
    assert!(link.is_up(&neighbor));
    net.sides[holder].pipe.0.borrow_mut().drained = usize::MAX;
    let released = net.sides[holder].link.release(Millis(net.now));
    assert_eq!(released, ReleasedBytes(VALUE.len()));
}
