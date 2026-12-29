//! Octets ajoutés à une trame mx par Zenoh et par le protocole, comptés sur un relais.

mod common;
#[path = "common/relay.rs"]
mod relay;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use common::*;
use mx_ports::Transport;
use mx_transport_zenoh::{Mtu, Protocol, ZenohTransport};

const FRAME: usize = 200;
const MESSAGES: usize = 100;
/// En-têtes IPv4 et UDP, que le relais ne voit pas.
const IP_UDP: usize = 28;
/// En-têtes IPv4, et TCP avec ses horodatages, calculés.
const IP_TCP: usize = 52;

/// Sens et taille de chaque datagramme.
type Sizes = Arc<Mutex<Vec<(relay::Way, usize)>>>;

fn through_udp(protocol: Protocol) -> (ZenohTransport, ZenohTransport, Sizes) {
    let (_, listener, (dialing, sizes)) = listen(protocol, |address| {
        let sizes = Sizes::default();
        let record = Arc::clone(&sizes);
        let front = relay::udp(address, move |way, datagram| {
            record.lock().expect("journal").push((way, datagram.len()));
            true
        });
        let [listening, dialing] = ends(protocol, address, front);
        (listening, (dialing, sizes))
    });
    (listener, open(dialing), sizes)
}

fn receive(listener: &mut ZenohTransport, frame: &[u8]) {
    until("la trame", || {
        listener.poll_recv().filter(|(_, got)| got.bytes == frame)
    });
}

/// Plus petit, médian, 99e centile (rang le plus proche) et plus grand.
fn summary(mut added: Vec<usize>) -> (usize, usize, usize, usize) {
    added.sort_unstable();
    let at = |i: usize| added.get(i).copied().expect("mesures");
    (
        at(0),
        at(added.len() / 2),
        at((added.len() * 99).div_ceil(100) - 1),
        at(added.len() - 1),
    )
}

/// Réserve du budget : ce que `open` retire d'un MTU de 1 500 o.
fn reserve(protocol: Protocol) -> usize {
    let (_, listener, ()) = listen(protocol, |address| {
        let [mut listening, _] = ends(protocol, address, address);
        listening.mtu = Some(Mtu(1_500));
        (listening, ())
    });
    1_500 - listener.budget().0
}

/// Datagrammes de la taille d'un message : ni accusé ou entretien seul, ni sonde de MTU.
fn udp_messages(protocol: Protocol) -> Vec<usize> {
    let (mut listener, mut dialer, sizes) = through_udp(protocol);
    exchange(&mut dialer, &mut listener, b"pret");
    let probes = largest_up_and_down(&sizes);
    thread::sleep(Duration::from_millis(500));
    // Datagrammes qui ne portent pas de trame : accusés, entretien et sondes.
    let mut others: Vec<(relay::Way, usize)> = Vec::new();
    let added = (0..MESSAGES)
        .map(|i| {
            let mut frame = vec![0x55; FRAME];
            frame[0] = u8::try_from(i).expect("moins de 256 messages");
            sizes.lock().expect("journal").clear();
            send(&mut dialer, frame.clone());
            receive(&mut listener, &frame);
            thread::sleep(Duration::from_millis(30));
            let sizes = sizes.lock().expect("journal");
            let message = |(way, len): &(relay::Way, usize)| {
                *way == relay::Way::Up && (FRAME..FRAME + 120).contains(len)
            };
            let carrying: Vec<_> = sizes.iter().filter(|seen| message(seen)).collect();
            assert_eq!(carrying.len(), 1, "{sizes:?}");
            others.extend(sizes.iter().filter(|seen| !message(seen)));
            carrying[0].1 - FRAME + IP_UDP
        })
        .collect();
    for way in [relay::Way::Up, relay::Way::Down] {
        let lengths: Vec<usize> = others
            .iter()
            .filter(|(seen, _)| *seen == way)
            .map(|(_, len)| len + IP_UDP)
            .collect();
        println!(
            "{protocol:?} {way:?} annexes : {} datagrammes, {} o en tout, {:?}",
            lengths.len(),
            lengths.iter().sum::<usize>(),
            (!lengths.is_empty()).then(|| summary(lengths.clone())),
        );
    }
    println!("{protocol:?} plus grands datagrammes à l'ouverture (montée, descente) : {probes:?}");
    added
}

fn largest_up_and_down(sizes: &Sizes) -> (usize, usize) {
    let sizes = sizes.lock().expect("journal");
    let largest = |way| {
        sizes
            .iter()
            .filter(|(seen, _)| *seen == way)
            .map(|(_, len)| *len)
            .max()
            .unwrap_or(0)
    };
    (largest(relay::Way::Up), largest(relay::Way::Down))
}

#[test]
fn udp_adds_no_more_than_the_budget_reserves() {
    let (min, median, p99, max) = summary(udp_messages(Protocol::Udp));
    let reserve = reserve(Protocol::Udp);
    println!("udp : {min} / {median} / {p99} / {max}, réserve {reserve}");
    assert!(min > IP_UDP && max <= reserve, "{min} {max} {reserve}");
}

#[test]
fn quic_adds_a_median_within_the_budget_reserve() {
    let (min, median, p99, max) = summary(udp_messages(Protocol::Quic));
    let reserve = reserve(Protocol::Quic);
    println!("quic : {min} / {median} / {p99} / {max}, réserve {reserve}");
    // Un datagramme qui porte aussi un accusé dépasse la médiane.
    assert!(
        min > IP_UDP && median <= reserve,
        "{min} {median} {reserve}"
    );
}

/// Le relais TCP ne voit que des octets : on compte le total passé pour chaque trame, entretien
/// compris quand il tombe dans le même intervalle.
#[test]
fn tcp_adds_a_median_within_the_budget_reserve() {
    let (_, mut listener, (dialing, flow)) = listen(Protocol::Tcp, |address| {
        let (front, flow) = relay::tcp(address);
        let [listening, dialing] = ends(Protocol::Tcp, address, front);
        (listening, (dialing, flow))
    });
    let mut dialer = open(dialing);
    exchange(&mut dialer, &mut listener, b"pret");
    thread::sleep(Duration::from_millis(500));
    let added: Vec<usize> = (0..MESSAGES)
        .map(|i| {
            let mut frame = vec![0x55; FRAME];
            frame[0] = u8::try_from(i).expect("moins de 256 messages");
            let before = flow.up.load(Ordering::SeqCst);
            send(&mut dialer, frame.clone());
            receive(&mut listener, &frame);
            thread::sleep(Duration::from_millis(30));
            let passed = flow.up.load(Ordering::SeqCst) - before;
            usize::try_from(passed).expect("taille") - FRAME + IP_TCP
        })
        .collect();
    let (min, median, p99, max) = summary(added);
    let reserve = reserve(Protocol::Tcp);
    println!("tcp : {min} / {median} / {p99} / {max}, réserve {reserve}");
    assert!(
        min > IP_TCP && median <= reserve,
        "{min} {median} {reserve}"
    );
}

/// Zenoh ne fragmente pas une trame au budget : elle coûte sur le flux au plus un lot.
#[test]
fn a_tcp_frame_at_the_budget_is_not_fragmented_by_zenoh() {
    let (_, mut listener, (dialing, flow)) = listen(Protocol::Tcp, |address| {
        let (front, flow) = relay::tcp(address);
        let [listening, dialing] = ends(Protocol::Tcp, address, front);
        (listening, (dialing, flow))
    });
    let mut dialer = open(dialing);
    exchange(&mut dialer, &mut listener, b"pret");
    thread::sleep(Duration::from_millis(500));
    // Le plus petit de cinq envois : un message d'entretien peut tomber dans un intervalle.
    let passed = (0..5)
        .map(|i| {
            let mut frame = vec![0x55; dialer.budget().0];
            frame[0] = i;
            let before = flow.up.load(Ordering::SeqCst);
            send(&mut dialer, frame.clone());
            receive(&mut listener, &frame);
            thread::sleep(Duration::from_millis(30));
            usize::try_from(flow.up.load(Ordering::SeqCst) - before).expect("taille")
        })
        .min()
        .expect("cinq mesures");
    // 1 260 o de MTU sans réglage, moins les en-têtes. Fragmentée, la trame dépasserait.
    assert!(passed <= 1_260 - IP_TCP, "{passed}");
}

/// La découverte de MTU passée, une trame au budget part dans un seul datagramme.
#[test]
fn a_quic_frame_at_the_budget_leaves_in_one_datagram_within_the_mtu() {
    let (mut listener, mut dialer, sizes) = through_udp(Protocol::Quic);
    exchange(&mut dialer, &mut listener, b"pret");
    thread::sleep(Duration::from_secs(1));
    sizes.lock().expect("journal").clear();
    let frame = vec![0x55; dialer.budget().0];
    send(&mut dialer, frame.clone());
    receive(&mut listener, &frame);
    let large: Vec<usize> = sizes
        .lock()
        .expect("journal")
        .iter()
        .filter(|(way, len)| *way == relay::Way::Up && *len > 600)
        .map(|(_, len)| *len)
        .collect();
    assert_eq!(large.len(), 1, "{large:?}");
    assert!(large[0] <= 1_260 - IP_UDP, "{large:?}");
}
