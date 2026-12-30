//! Les règles de publication, sans réseau : le test joue `publish`, puis le client.

use std::cell::Cell;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{Hlc, UnixMillis};
use mx_ports::{Adapter, EntityUpdate, Store};
use mx_store_mem::MemStore;

use super::*;
use crate::{
    ConnectionId, CotAdapter, CotLimits, CotStream, CotType, EntityArea, Latitude, Longitude, Uid,
};

const NOW: u64 = 1_700_000_000_000;
const MINUTES_10: u64 = 600_000;
const HOUR: u64 = 3_600_000;

type Clock = Box<dyn Fn() -> UnixMillis>;

struct Host {
    adapter: CotAdapter<Clock>,
    now: Rc<Cell<u64>>,
}

fn host_with(tracked_uids: usize) -> Host {
    let now = Rc::new(Cell::new(NOW));
    let read = Rc::clone(&now);
    let clock: Clock = Box::new(move || UnixMillis(read.get()));
    let limits = CotLimits {
        tracked_uids: NonZeroUsize::new(tracked_uids).expect("borne"),
        ..CotLimits::default()
    };
    let area = EntityArea::new("t1", "c42").expect("espace");
    let adapter = CotAdapter::new(area, clock, limits, &MemStore::new()).expect("adaptateur");
    Host { adapter, now }
}

fn host() -> Host {
    host_with(16)
}

/// Le client relié au serveur `connection`.
fn client(host: &Host, connection: &str) -> Subscription {
    host.adapter
        .output()
        .subscribe(ConnectionId::new(connection).expect("connexion"))
}

/// Objet de `uid` venu du serveur `tak-a`, à `time`, qui expire une heure après le départ.
fn object(uid: &str, time: u64) -> CotObservation {
    CotObservation {
        uid: Uid::new(uid).expect("UID"),
        connection: ConnectionId::new("tak-a").expect("connexion"),
        cot_type: CotType::new("a-f-G-U-C").expect("type"),
        time: UnixMillis(time),
        stale: UnixMillis(NOW + HOUR),
        lat: Latitude::from_e7(450_000_000).expect("latitude"),
        lon: Longitude::from_e7(50_000_000).expect("longitude"),
        hae: None,
        ce: None,
        le: None,
    }
}

fn name(uid: &str) -> EntityName {
    let area = EntityArea::new("t1", "c42").expect("espace");
    area.entity(&Uid::new(uid).expect("UID")).expect("nom")
}

fn publish_at(host: &mut Host, entity: EntityName, value: Vec<u8>) {
    host.adapter.publish(EntityUpdate {
        entity,
        hlc: Hlc::from_raw(1),
        value,
    });
}

fn publish(host: &mut Host, observation: &CotObservation) {
    let entity = name(observation.uid.as_str());
    publish_at(host, entity, observation.encode().expect("contenu"));
}

/// UID et `time` de chaque événement que le client a à envoyer, à `now`.
fn drain(client: &Subscription, now: u64) -> Vec<(String, u64)> {
    std::iter::from_fn(|| client.next(UnixMillis(now)))
        .take(100)
        .map(|event| {
            let connection = ConnectionId::new("lu").expect("connexion");
            let read = CotStream::new(connection).push(event.as_bytes());
            let [Ok(observation)] = read.as_slice() else {
                panic!("{read:?}");
            };
            (observation.uid.as_str().to_owned(), observation.time.0)
        })
        .collect()
}

fn sent(uid: &str, time: u64) -> (String, u64) {
    (uid.to_owned(), time)
}

fn counts(set: impl FnOnce(&mut PublicationCounts)) -> PublicationCounts {
    let mut counts = PublicationCounts::default();
    set(&mut counts);
    counts
}

#[test]
fn an_object_is_sent_once_for_each_time() {
    let mut host = host();
    let client = client(&host, "tak-b");
    publish(&mut host, &object("u", NOW));
    assert_eq!(drain(&client, NOW), [sent("u", NOW)]);
    // Le nœud publie parfois deux fois la même valeur.
    publish(&mut host, &object("u", NOW));
    assert_eq!(drain(&client, NOW), []);
    publish(&mut host, &object("u", NOW - 1));
    assert_eq!(drain(&client, NOW), []);
    publish(&mut host, &object("u", NOW + 1));
    assert_eq!(drain(&client, NOW), [sent("u", NOW + 1)]);
    assert_eq!(client.counts(), counts(|c| c.already_known = 2));
}

#[test]
fn an_object_from_the_server_of_the_client_is_not_sent_back_to_it() {
    let mut host = host();
    let own = client(&host, "tak-a");
    let other = client(&host, "tak-b");
    publish(&mut host, &object("u", NOW));
    assert_eq!(drain(&own, NOW), []);
    assert_eq!(drain(&other, NOW), [sent("u", NOW)]);
    assert_eq!(own.counts(), counts(|c| c.own_origin = 1));
    assert_eq!(other.counts(), PublicationCounts::default());
}

#[test]
fn a_newer_value_from_the_own_server_withdraws_the_value_waiting() {
    let mut host = host();
    let client = client(&host, "tak-a");
    let mut from_elsewhere = object("u", NOW);
    from_elsewhere.connection = ConnectionId::new("tak-b").expect("connexion");
    publish(&mut host, &from_elsewhere);
    publish(&mut host, &object("u", NOW + 1));
    assert_eq!(drain(&client, NOW), []);
}

#[test]
fn only_positions_and_markers_are_sent() {
    let mut host = host();
    let client = client(&host, "tak-b");
    let published = ["a-f-G-U-C", "a-", "b-m-p", "b-m-p-s-m"];
    let others = [
        "a", "b-m-r", "b-m-px", "b-t-f", "t-x-c-t", "u-d-c-c", "b-m-",
    ];
    for cot_type in published.iter().chain(&others) {
        let mut observation = object(cot_type, NOW);
        observation.cot_type = CotType::new(cot_type).expect("type");
        publish(&mut host, &observation);
    }
    let uids: Vec<String> = drain(&client, NOW).into_iter().map(|sent| sent.0).collect();
    assert_eq!(uids, published);
    assert_eq!(client.counts(), counts(|c| c.other_type = 7));
}

#[test]
fn an_object_is_judged_expired_or_too_far_ahead_when_it_is_sent() {
    let mut host = host();
    let client = client(&host, "tak-b");
    publish(&mut host, &object("u", NOW));
    publish(&mut host, &object("v", NOW));
    assert_eq!(drain(&client, NOW + HOUR), []);
    assert_eq!(client.counts(), counts(|c| c.expired = 2));
    publish(&mut host, &object("u", NOW + 1));
    assert_eq!(drain(&client, NOW + HOUR - 1), [sent("u", NOW + 1)]);

    publish(&mut host, &object("w", NOW + MINUTES_10 + 1));
    assert_eq!(drain(&client, NOW), []);
    publish(&mut host, &object("x", NOW + MINUTES_10));
    assert_eq!(drain(&client, NOW), [sent("x", NOW + MINUTES_10)]);
    assert_eq!(client.counts(), counts(|c| (c.expired, c.future) = (2, 1)));
}

#[test]
fn a_time_received_from_the_server_is_not_sent_to_it() {
    let mut host = host();
    let client = client(&host, "tak-b");
    // Le serveur a ce `time` : un autre nœud l'a écrit avec une autre origine.
    client.received(&object("u", NOW), UnixMillis(NOW));
    // Un `time` plus ancien reçu ensuite ne fait pas reculer la mémoire.
    client.received(&object("u", NOW - 5), UnixMillis(NOW));
    for time in [NOW - 1, NOW] {
        publish(&mut host, &object("u", time));
        assert_eq!(drain(&client, NOW), [], "{time}");
    }
    publish(&mut host, &object("u", NOW + 1));
    assert_eq!(drain(&client, NOW), [sent("u", NOW + 1)]);
    assert_eq!(client.counts(), counts(|c| c.already_known = 2));
}

#[test]
fn a_time_received_more_than_10_minutes_ahead_does_not_block_the_object() {
    let mut host = host();
    let client = client(&host, "tak-b");
    client.received(&object("u", NOW + MINUTES_10 + 1), UnixMillis(NOW));
    client.received(&object("v", NOW + MINUTES_10), UnixMillis(NOW));
    publish(&mut host, &object("u", NOW));
    publish(&mut host, &object("v", NOW));
    assert_eq!(drain(&client, NOW), [sent("u", NOW)]);
}

#[test]
fn only_the_last_value_of_an_object_waits() {
    let mut host = host();
    let client = client(&host, "tak-b");
    publish(&mut host, &object("u", NOW));
    publish(&mut host, &object("v", NOW));
    publish(&mut host, &object("u", NOW + 1));
    publish(&mut host, &object("u", NOW + 1));
    publish(&mut host, &object("u", NOW + 2));
    // Chaque objet garde son tour.
    assert_eq!(drain(&client, NOW), [sent("u", NOW + 2), sent("v", NOW)]);
    assert_eq!(client.counts(), counts(|c| c.replaced = 2));
}

#[test]
fn what_is_not_a_cot_object_of_the_area_under_its_name_is_not_sent() {
    let mut host = host();
    let client = client(&host, "tak-b");
    publish_at(&mut host, name("texte"), b"pas du CoT".to_vec());
    let elsewhere = EntityArea::new("t1", "c43").expect("espace");
    let outside = elsewhere.entity(&Uid::new("u").expect("UID")).expect("nom");
    publish_at(
        &mut host,
        outside,
        object("u", NOW).encode().expect("contenu"),
    );
    publish_at(
        &mut host,
        name("v"),
        object("u", NOW).encode().expect("contenu"),
    );
    assert_eq!(drain(&client, NOW), []);
    assert_eq!(
        client.counts(),
        counts(|c| (c.not_cot, c.outside_area, c.other_uid) = (1, 1, 1))
    );
}

#[test]
fn a_content_that_is_no_longer_cot_withdraws_the_object() {
    let mut host = host();
    let early = client(&host, "tak-b");
    publish(&mut host, &object("u", NOW));
    publish_at(&mut host, name("u"), b"pas du CoT".to_vec());
    assert_eq!(drain(&early, NOW), []);
    // Ni à la connexion suivante.
    early.connected(UnixMillis(NOW));
    assert_eq!(drain(&early, NOW), []);
}

#[test]
fn an_ignored_content_leaves_the_last_valid_value_to_send() {
    let mut host = host();
    let early = client(&host, "tak-b");
    publish(&mut host, &object("u", NOW));
    let intruder = object("autre", NOW + 1).encode().expect("contenu");
    publish_at(&mut host, name("u"), intruder);
    assert_eq!(drain(&early, NOW), [sent("u", NOW)]);
    // À la connexion suivante aussi.
    early.connected(UnixMillis(NOW));
    assert_eq!(drain(&early, NOW), [sent("u", NOW)]);
    assert_eq!(early.counts(), counts(|c| c.other_uid = 1));
}

#[test]
fn a_character_that_xml_forbids_is_counted_and_nothing_is_sent() {
    let mut host = host();
    let client = client(&host, "tak-b");
    publish(&mut host, &object("u\u{1}", NOW));
    publish(&mut host, &object("v", NOW));
    assert_eq!(drain(&client, NOW), [sent("v", NOW)]);
    assert_eq!(client.counts(), counts(|c| c.unwritable = 1));
}

#[test]
fn a_new_connection_sends_every_live_object_once_and_forgets_the_server() {
    let mut host = host();
    let client = client(&host, "tak-b");
    let mut own = object("du-serveur", NOW);
    own.connection = ConnectionId::new("tak-b").expect("connexion");
    let mut brief = object("bref", NOW);
    brief.stale = UnixMillis(NOW + 1);
    for observation in [&object("u", NOW), &object("v", NOW), &own, &brief] {
        publish(&mut host, observation);
    }
    client.received(&object("v", NOW), UnixMillis(NOW));
    drain(&client, NOW);
    client.received(&object("u", NOW + 9), UnixMillis(NOW));
    let before = client.counts();
    client.connected(UnixMillis(NOW + 1));
    let mut again = drain(&client, NOW + 1);
    again.sort();
    assert_eq!(again, [sent("u", NOW), sent("v", NOW)]);
    // Rien de ce qui est resté de côté n'est recompté.
    assert_eq!(client.counts(), before);
}

/// Ce que le serveur envoie sur la connexion, avant que l'état parte, n'est pas renvoyé.
#[test]
fn a_time_received_on_the_new_connection_is_not_sent_back() {
    let mut host = host();
    let client = client(&host, "tak-b");
    publish(&mut host, &object("u", NOW));
    client.connected(UnixMillis(NOW));
    client.received(&object("u", NOW), UnixMillis(NOW));
    assert_eq!(drain(&client, NOW), []);
}

#[test]
fn the_objects_of_the_store_are_sent_by_a_later_client() {
    let mut store = MemStore::new();
    let signer = mx_crypto::Ed25519Signer::from_seed([1; 32]);
    let op = mx_core::Operation::new(
        name("u"),
        Vec::new(),
        Hlc::from_raw(NOW << 16),
        mx_ports::Signer::public_key(&signer),
        mx_core::Priority::Routine,
        object("u", NOW).encode().expect("contenu"),
    )
    .expect("opération");
    let sealed = mx_crypto::seal(&op, &signer).expect("scellement");
    store
        .insert(mx_crypto::open(sealed).expect("ouverture"))
        .expect("insertion");
    let area = EntityArea::new("t1", "c42").expect("espace");
    let clock = || UnixMillis(NOW);
    let mut host = Host {
        adapter: CotAdapter::new(area, Box::new(clock) as Clock, CotLimits::default(), &store)
            .expect("adaptateur"),
        now: Rc::new(Cell::new(NOW)),
    };
    let early = client(&host, "tak-b");
    early.connected(UnixMillis(NOW));
    assert_eq!(drain(&early, NOW), []);
    // La republication du premier `step` du nœud, que le test joue.
    publish(&mut host, &object("u", NOW));
    assert_eq!(drain(&early, NOW), [sent("u", NOW)]);
    let later = client(&host, "tak-c");
    later.connected(UnixMillis(NOW));
    assert_eq!(drain(&later, NOW), [sent("u", NOW)]);
}

#[test]
fn an_object_left_out_at_the_bound_is_counted_and_an_expired_one_makes_room() {
    let mut host = host_with(2);
    let client = client(&host, "tak-b");
    let mut brief = object("bref", NOW);
    brief.stale = UnixMillis(NOW + 1);
    publish(&mut host, &brief);
    publish(&mut host, &object("u", NOW));
    publish(&mut host, &object("v", NOW));
    assert_eq!(client.counts(), counts(|c| c.too_many_uids = 1));
    host.now.set(NOW + 1);
    let mut gone = object("x", NOW);
    gone.stale = UnixMillis(NOW);
    publish(&mut host, &gone);
    publish(&mut host, &object("v", NOW));
    // `bref` n'a plus de place : il n'attend plus.
    assert_eq!(drain(&client, NOW), [sent("u", NOW), sent("v", NOW)]);
    assert_eq!(
        client.counts(),
        counts(|c| (c.too_many_uids, c.expired) = (1, 2))
    );
}

#[test]
fn the_memory_of_the_server_is_bounded_and_forgets_the_oldest_stale_first() {
    let mut host = host_with(2);
    let client = client(&host, "tak-b");
    for (uid, stale) in [("long", HOUR), ("court", 1), ("neuf", HOUR)] {
        let mut received = object(uid, NOW);
        received.stale = UnixMillis(NOW + stale);
        client.received(&received, UnixMillis(NOW));
    }
    // `long` reste connu ; `court` est oublié : un doublon part. Envoyé, il est retenu à son tour.
    publish(&mut host, &object("long", NOW));
    publish(&mut host, &object("court", NOW));
    assert_eq!(drain(&client, NOW), [sent("court", NOW)]);
}

#[test]
fn a_client_let_go_no_longer_takes_updates() {
    let host = host();
    let output = host.adapter.output();
    let first = client(&host, "tak-b");
    let second = client(&host, "tak-c");
    assert_eq!(output.subscribers(), 2);
    drop(first);
    assert_eq!(output.subscribers(), 1);
    drop(second);
    assert_eq!(output.subscribers(), 0);
}

#[test]
fn each_event_written_is_counted() {
    let host = host();
    let client = client(&host, "tak-b");
    client.sent();
    client.sent();
    assert_eq!(client.counts(), counts(|c| c.published = 2));
}

#[test]
fn a_retracted_object_no_longer_waits_for_any_client_nor_comes_back_on_connection() {
    let mut host = host();
    let one = client(&host, "tak-b");
    let two = client(&host, "tak-c");
    publish(&mut host, &object("u", NOW));
    publish(&mut host, &object("v", NOW));
    host.adapter.output().retract(&name("u"));
    for client in [&one, &two] {
        assert_eq!(drain(client, NOW), [sent("v", NOW)]);
        client.connected(UnixMillis(NOW));
        assert_eq!(drain(client, NOW), [sent("v", NOW)]);
        // Un retrait n'est ni un refus ni un remplacement.
        assert_eq!(client.counts(), PublicationCounts::default());
    }
}

#[test]
fn a_retraction_keeps_the_memory_of_the_server_and_a_newer_value_is_sent() {
    let mut host = host();
    let client = client(&host, "tak-b");
    publish(&mut host, &object("u", NOW));
    assert_eq!(drain(&client, NOW), [sent("u", NOW)]);
    host.adapter.output().retract(&name("u"));
    publish(&mut host, &object("u", NOW));
    assert_eq!(drain(&client, NOW), []);
    assert_eq!(client.counts(), counts(|c| c.already_known = 1));
    publish(&mut host, &object("u", NOW + 1));
    assert_eq!(drain(&client, NOW), [sent("u", NOW + 1)]);
}

#[test]
fn retracting_an_unknown_name_twice_changes_nothing() {
    let mut host = host();
    let client = client(&host, "tak-b");
    publish(&mut host, &object("u", NOW));
    let output = host.adapter.output();
    output.retract(&name("inconnu"));
    output.retract(&name("inconnu"));
    assert_eq!(drain(&client, NOW), [sent("u", NOW)]);
    assert_eq!(client.counts(), PublicationCounts::default());
}
