//! Deux moteurs complets reliés par de vraies sockets, avec la boucle de l'exemple.

#[path = "../examples/deux_noeuds/node.rs"]
mod node;

use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::thread;
use std::time::{Duration, Instant};

use node::{AppResult, Node, Role};

const DEADLINE: Duration = Duration::from_secs(20);

/// Port fermé, sur une adresse de boucle propre à ce processus : le système ne peut le redonner
/// ni à un test voisin, qui lie `127.0.0.1`, ni à une autre exécution de ce binaire.
fn closed_port() -> SocketAddr {
    let [_, high, middle, low] = std::process::id().to_be_bytes();
    let loopback = Ipv4Addr::new(127, high | 0x80, middle, low);
    let socket = UdpSocket::bind((loopback, 0)).expect("port libre");
    socket.local_addr().expect("adresse")
}

fn socket() -> (UdpSocket, SocketAddr) {
    let socket = UdpSocket::bind("127.0.0.1:0").expect("port libre");
    let address = socket.local_addr().expect("adresse");
    (socket, address)
}

/// Fait tourner les deux nœuds jusqu'à ce que `to` publie `value`, que `from` réécrit à
/// intervalle régulier.
fn publishes(from: &mut Node, to: &mut Node, entity: &str, value: &[u8]) -> AppResult<bool> {
    let start = Instant::now();
    let mut written: Option<Instant> = None;
    while start.elapsed() < DEADLINE {
        if written.is_none_or(|at| at.elapsed() > Duration::from_millis(500)) {
            from.write(entity, value)?;
            written = Some(Instant::now());
        }
        from.step()?;
        let updates = to.step()?;
        if updates
            .iter()
            .any(|update| update.entity.as_str() == entity && update.value == value)
        {
            return Ok(true);
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(false)
}

#[test]
fn a_write_on_one_node_is_published_by_the_other_both_ways() -> AppResult<()> {
    let (first, first_address) = socket();
    let (second, second_address) = socket();
    let mut a = Node::open(Role::A, first, second_address)?;
    let mut b = Node::open(Role::B, second, first_address)?;
    assert!(publishes(&mut a, &mut b, "/t1/c42/obs/track/a", b"de a")?);
    assert!(publishes(&mut b, &mut a, "/t1/c42/obs/track/b", b"de b")?);
    Ok(())
}

#[test]
fn a_node_started_before_its_neighbor_keeps_running_then_reaches_it() -> AppResult<()> {
    let (first, first_address) = socket();
    let second_address = closed_port();
    let mut a = Node::open(Role::A, first, second_address)?;
    for turn in 0..50 {
        a.write("/t1/c42/obs/track/a", &[turn])?;
        a.step()?;
        thread::sleep(Duration::from_millis(5));
    }
    let late = UdpSocket::bind(second_address)?;
    let mut b = Node::open(Role::B, late, first_address)?;
    assert!(publishes(&mut a, &mut b, "/t1/c42/obs/track/a", b"enfin")?);
    Ok(())
}

#[test]
fn emission_goes_on_past_the_engine_default_credit_of_four_frames() -> AppResult<()> {
    let (first, first_address) = socket();
    let (second, second_address) = socket();
    let mut a = Node::open(Role::A, first, second_address)?;
    let mut b = Node::open(Role::B, second, first_address)?;
    assert!(publishes(&mut a, &mut b, "/t1/c42/obs/track/a", b"ouvert")?);
    let entities: BTreeSet<String> = (0..12).map(|n| format!("/t1/c42/obs/track/{n}")).collect();
    for entity in &entities {
        a.write(entity, &[0x33; 100])?;
    }
    let mut missing = entities;
    let start = Instant::now();
    while !missing.is_empty() && start.elapsed() < DEADLINE {
        a.step()?;
        for update in b.step()? {
            missing.remove(update.entity.as_str());
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(missing, BTreeSet::new());
    Ok(())
}
