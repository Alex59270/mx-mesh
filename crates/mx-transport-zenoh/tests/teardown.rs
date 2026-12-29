//! La destruction du lien. Binaire à part, à un seul test : il compte les threads du processus.

mod common;

use std::net::UdpSocket;
use std::time::{Duration, Instant};

use common::*;
use mx_transport_zenoh::{Endpoint, Protocol};
use zenoh::Wait;

/// Threads nommés par l'adaptateur ; `None` hors de Linux.
fn adapter_threads() -> Option<usize> {
    let tasks = std::fs::read_dir("/proc/self/task").ok()?;
    Some(
        tasks
            .filter_map(|task| std::fs::read_to_string(task.ok()?.path().join("comm")).ok())
            .filter(|name| name.trim_end() == "mx-zenoh")
            .count(),
    )
}

#[test]
fn dropping_a_link_stops_its_threads_and_closes_its_session_in_bounded_time() {
    let (address, peer, listener) = on_free_port(
        Protocol::Udp,
        |_| (),
        |address, ()| {
            let peer = raw_peer(None, Some(address));
            try_open(config(Endpoint::Listen(address), B)).map(|listener| (address, peer, listener))
        },
    );
    let alone = open(config(Endpoint::Connect(free_address()), A));
    assert_ne!(adapter_threads(), Some(0));
    until("le pair joint", || peer.info().peers_zid().wait().next());

    let start = Instant::now();
    drop((listener, alone));
    assert!(
        start.elapsed() < Duration::from_secs(12),
        "{:?}",
        start.elapsed()
    );

    // `join` rendu, le noyau peut encore lister la tâche un instant.
    until("plus de thread de l'adaptateur", || {
        matches!(adapter_threads(), None | Some(0)).then_some(())
    });
    until("le port rendu", || UdpSocket::bind(address).ok());
    // Bien avant le bail de 10 s : le pair a été prévenu de la fermeture.
    until("le pair sans voisin", || {
        peer.info()
            .peers_zid()
            .wait()
            .next()
            .is_none()
            .then_some(())
    });
    assert!(
        start.elapsed() < Duration::from_secs(9),
        "{:?}",
        start.elapsed()
    );
}
