//! L'aide qui ouvre un bout qui écoute : ce qu'elle fait d'un port pris entre son choix et
//! l'ouverture.

mod common;

use std::any::Any;
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Barrier;
use std::thread;
use std::time::Duration;

use common::*;
use mx_transport_zenoh::{Endpoint, Protocol};

const PROTOCOLS: [Protocol; 3] = [Protocol::Udp, Protocol::Tcp, Protocol::Quic];

/// Un autre socket du protocole de transport de `protocol`, sur `address`.
fn bind(protocol: Protocol, address: SocketAddr) -> std::io::Result<Box<dyn Any>> {
    Ok(match protocol {
        Protocol::Tcp => Box::new(TcpListener::bind(address)?),
        _ => Box::new(UdpSocket::bind(address)?),
    })
}

fn take(protocol: Protocol, address: SocketAddr) -> Box<dyn Any> {
    bind(protocol, address).expect("preneur")
}

#[test]
fn a_port_taken_before_the_opening_is_replaced_by_another() {
    for protocol in PROTOCOLS {
        let mut thieves = Vec::new();
        let mut tried = Vec::new();
        let (mut listener, mut dialer) = on_free_port(
            protocol,
            |address| ends(protocol, address, address),
            |address, [listening, dialing]| {
                if tried.is_empty() {
                    thieves.push(take(protocol, address));
                }
                tried.push(address);
                try_open(listening).map(|listener| (listener, open(dialing)))
            },
        );
        assert_eq!(tried.len(), 2, "{protocol:?}");
        assert_ne!(tried[0], tried[1], "{protocol:?}");
        exchange(&mut dialer, &mut listener, b"aller");
    }
}

/// Le message de la panique de `run`.
fn failure(run: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(run)).expect_err("échec attendu");
    payload.downcast_ref::<String>().cloned().expect("message")
}

/// Ouvre un bout qui écoute en UDP alors que les `taken` premiers ports choisis sont pris, et
/// compte les essais dans `attempts`.
fn listen_after(taken: usize, attempts: &mut usize) {
    let mut thieves = Vec::new();
    on_free_port(
        Protocol::Udp,
        |address| config(Endpoint::Listen(address), B),
        |address, listening| {
            if *attempts < taken {
                thieves.push(take(Protocol::Udp, address));
            }
            *attempts += 1;
            try_open(listening)
        },
    );
}

#[test]
fn the_fifth_port_is_the_last_one_tried() {
    let mut attempts = 0;
    listen_after(4, &mut attempts);
    assert_eq!(attempts, 5);

    let mut attempts = 0;
    let said = failure(|| listen_after(5, &mut attempts));
    assert_eq!(attempts, 5);
    assert!(said.contains("pris à chacun des 5 essais"), "{said}");
}

/// Une clé qui ne va pas avec le certificat rend `Session` sur un port que personne ne tient.
#[test]
fn a_session_refused_on_a_free_port_fails_at_once() {
    let authority = certs::Authority::new();
    let mut attempts = 0;
    let said = failure(|| {
        on_free_port(
            Protocol::Quic,
            |address| {
                let [mut listening, _] = ends(Protocol::Quic, address, address);
                listening.credentials.private_key = authority.issue("127.0.0.1", 4000).private_key;
                listening
            },
            |_, listening| {
                attempts += 1;
                try_open(listening)
            },
        );
    });
    assert_eq!(attempts, 1, "{said}");
    assert!(said.contains("port non pris"), "{said}");
}

/// Un relais créé pendant la préparation ne peut pas recevoir le port de celui qu'il relaie.
#[test]
fn the_port_stays_held_until_the_preparation_is_done() {
    for protocol in PROTOCOLS {
        on_free_port(
            protocol,
            |address| {
                let second = bind(protocol, address).map(drop);
                assert_eq!(
                    second.map_err(|error| error.kind()),
                    Err(ErrorKind::AddrInUse),
                    "{protocol:?} : port lâché trop tôt"
                );
            },
            // Lâché, il peut être pris par un autre : l'aide en essaie alors un autre.
            |address, ()| {
                bind(protocol, address)
                    .map(drop)
                    .map_err(|error| format!("{protocol:?} : {error}"))
            },
        );
    }
}

/// Sans quoi un autre essai du même programme pourrait recevoir le port lâché avant qu'`open`
/// le lie, puis le rendre avant la sonde.
#[test]
fn two_openings_of_the_same_program_never_run_at_once() {
    let start = Barrier::new(2);
    let (running, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                start.wait();
                on_free_port(
                    Protocol::Udp,
                    |_| (),
                    |_, ()| {
                        most.fetch_max(
                            running.fetch_add(1, Ordering::SeqCst) + 1,
                            Ordering::SeqCst,
                        );
                        thread::sleep(Duration::from_millis(200));
                        running.fetch_sub(1, Ordering::SeqCst);
                        Ok(())
                    },
                );
            });
        }
    });
    assert_eq!(most.load(Ordering::SeqCst), 1);
}

/// Un pair Zenoh nu qui écoute refuse aussi un port pris.
#[test]
fn a_bare_peer_whose_port_is_taken_listens_on_another() {
    let mut thieves = Vec::new();
    let mut attempts = 0;
    on_free_port(
        Protocol::Udp,
        |_| (),
        |address, ()| {
            if attempts == 0 {
                thieves.push(take(Protocol::Udp, address));
            }
            attempts += 1;
            try_raw_peer(Some(address), None)
        },
    );
    assert_eq!(attempts, 2);
}
