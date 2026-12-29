//! Les vrais datagrammes, vus par un relais : une trame au budget tient dans un seul.

mod common;
#[path = "common/proxy.rs"]
mod proxy;

use std::thread;
use std::time::Duration;

use common::*;
use mx_ports::Transport;
use mx_transport_zenoh::{Endpoint, LinkConfig, LinkKey, Protocol, DEFAULT_PAYLOAD};
use proxy::{proxy, Seen};
use zenoh::Wait;

/// Une trame dont aucune suite de 8 o ne se répète ailleurs sur le fil.
fn marked(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| b"mxframe!"[i % 8] ^ u8::try_from(i / 8).expect("trame courte"))
        .collect()
}

/// Les datagrammes qui portent un morceau de `frame`.
fn carrying(seen: &Seen, frame: &[u8]) -> Vec<Vec<u8>> {
    let seen = seen.lock().expect("journal");
    seen.iter()
        .filter(|datagram| {
            frame
                .as_chunks::<8>()
                .0
                .iter()
                .any(|piece| datagram.windows(8).any(|window| window == piece))
        })
        .cloned()
        .collect()
}

#[test]
fn a_frame_at_the_budget_leaves_in_one_datagram_within_the_payload() {
    let (_, mut listener, (front, seen)) = listen(Protocol::Udp, |address| {
        (config(Endpoint::Listen(address), B), proxy(address, None))
    });
    let mut dialer = open(config(Endpoint::Connect(front), A));
    exchange(&mut dialer, &mut listener, b"pret");
    let frame = marked(dialer.budget().0);
    send(&mut dialer, frame.clone());
    until("la grande trame", || {
        listener.poll_recv().filter(|(_, got)| got.bytes == frame)
    });
    let datagrams = carrying(&seen, &frame);
    assert_eq!(datagrams.len(), 1);
    assert!(datagrams[0].windows(frame.len()).any(|w| w == frame));
    assert!(datagrams[0].len() <= usize::from(DEFAULT_PAYLOAD.0));
}

/// La plus grande forme d'un message : la clé la plus longue en texte, telle qu'un pair nu sans
/// déclaration l'émet vers un abonnement générique. L'adaptateur, lui, fait partir un identifiant
/// déclaré ; le budget réserve pourtant le texte.
#[test]
fn zenoh_adds_at_most_eleven_bytes_to_a_key_sent_as_text() {
    let key = "a".repeat(32);
    let (listener, front, seen) = on_free_port(
        Protocol::Udp,
        |address| proxy(address, None),
        |address, (front, seen)| {
            try_raw_peer(Some(address), None).map(|listener| (listener, front, seen))
        },
    );
    let everything = listener
        .declare_subscriber("**")
        .wait()
        .expect("abonnement");
    let publisher = raw_peer(None, Some(front));
    let payload = marked(1_000);
    until("le message", || {
        publisher
            .put(key.as_str(), &payload)
            .wait()
            .expect("publication");
        thread::sleep(Duration::from_millis(20));
        everything.try_recv().expect("canal ouvert")
    });
    let datagrams = carrying(&seen, &payload);
    let datagram = datagrams.first().expect("datagramme");
    assert!(
        datagram.windows(32).any(|w| w == key.as_bytes()),
        "clé en texte"
    );
    // Le numéro de séquence, tiré au hasard, prend d'ordinaire 4 o, parfois moins.
    let added = datagram.len() - payload.len();
    assert!((11 + 32 - 3..=11 + 32).contains(&added), "{added}");
}

#[test]
fn a_frame_at_the_budget_of_the_longest_key_stays_within_the_payload() {
    let key = LinkKey::new(&"a".repeat(32)).expect("clé");
    let (_, mut listener, (front, seen)) = listen(Protocol::Udp, |address| {
        let listening = LinkConfig::new(Endpoint::Listen(address), B, key.clone());
        (listening, proxy(address, None))
    });
    let mut dialer = open(LinkConfig::new(Endpoint::Connect(front), A, key));
    exchange(&mut dialer, &mut listener, b"pret");
    let frame = marked(dialer.budget().0);
    send(&mut dialer, frame.clone());
    until("la grande trame", || {
        listener.poll_recv().filter(|(_, got)| got.bytes == frame)
    });
    let datagrams = carrying(&seen, &frame);
    assert_eq!(datagrams.len(), 1);
    // 10 o avec l'identifiant déclaré : la réserve du texte reste inemployée.
    assert!(datagrams[0].len() <= frame.len() + 10);
}

/// Un échec silencieux : Zenoh ne répète pas une déclaration perdue. Selon que le voisin a
/// regroupé ou non dans le même datagramme la fin de ses déclarations, sa perte rend ou non le
/// sens sourd : d'où plusieurs essais.
#[test]
fn a_lost_declaration_can_leave_one_direction_deaf_without_a_word() {
    for _ in 0..20 {
        let (_, mut listener, (front, _seen)) = listen(Protocol::Udp, |address| {
            let relayed = proxy(address, Some(KEY.as_bytes()));
            (config(Endpoint::Listen(address), B), relayed)
        });
        let mut dialer = open(config(Endpoint::Connect(front), A));
        exchange(&mut listener, &mut dialer, b"retour");
        for _ in 0..25 {
            send(&mut dialer, b"aller".to_vec());
            thread::sleep(Duration::from_millis(20));
        }
        if listener.poll_recv().is_none() {
            assert_eq!(dialer.stats(), Default::default());
            return;
        }
    }
    panic!("aucun essai n'a rendu le sens sourd");
}
