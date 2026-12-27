//! Le client contre un faux serveur TLS, sur la boucle locale.

#[expect(
    dead_code,
    reason = "banc partagé avec `restart`, qui s'en sert en entier"
)]
mod common;
#[path = "common/pki.rs"]
mod pki;
#[path = "common/server.rs"]
mod server;

use std::num::NonZeroUsize;
use std::time::Duration;

use common::*;
use mx_adapter_cot::{
    ClientFailure, ClientStatus, ConnectionId, ConnectionState, CotAdapter, CotInput, CotLimits,
    CotType, EntityArea, Latitude, Longitude, StreamError,
};
use mx_adapter_cot::{CotObservation, Uid};
use mx_core::UnixMillis;
use mx_ports::Adapter;
use mx_store_mem::MemStore;
use pki::{Authority, Leaf};
use rustls::version::{TLS12, TLS13};
use server::*;

type Clock = fn() -> UnixMillis;

fn adapter() -> CotAdapter<Clock> {
    let area = EntityArea::new("t1", "c42").expect("espace");
    let clock: Clock = || UnixMillis(START);
    CotAdapter::new(area, clock, CotLimits::default(), &MemStore::new()).expect("adaptateur")
}

fn input() -> CotInput {
    adapter().input()
}

#[test]
fn an_event_received_over_tls_becomes_an_observation_at_a_second_node() {
    let authority = Authority::new();
    let server = Server::of(&authority);
    let (wire, peer_wire) = wires();
    let mut setup = Setup::new(&Journal::default());
    setup.wire = wire;
    let mut cot = setup.start();
    let mut peer = peer(Journal::default(), peer_wire);
    let client = start(
        client_config(&server.address(), &authority, None),
        cot.input.clone(),
    );
    let mut session = server.accept().expect("négociation");
    session.send(&xml("ANDROID-1", 0));
    let status = wait_for(&client, |status| status.events == 1);
    assert_eq!(status.state, ConnectionState::Connected);
    assert_eq!(status.connections, 1);
    assert_eq!((status.failures, status.last_failure), (0, None));

    exchange(&mut cot, &mut peer);
    let expected = CotObservation {
        uid: Uid::new("ANDROID-1").expect("UID"),
        connection: ConnectionId::new("tak").expect("connexion"),
        cot_type: CotType::new("a-f-G-U-C").expect("type"),
        time: UnixMillis(START),
        stale: UnixMillis(START + 3_600_000),
        lat: Latitude::from_e7(450_000_000).expect("latitude"),
        lon: Longitude::from_e7(50_000_000).expect("longitude"),
        hae: None,
        ce: None,
        le: None,
    };
    assert_eq!(
        peer.journal.present("ANDROID-1"),
        Some((node_of(COT), expected))
    );
}

/// Le client, qui ne croit que `trusted`, abandonne avant toute donnée. Rend son état.
fn refused(
    server: &Server,
    trusted: &Authority,
    identity: Option<&Leaf>,
    expected: &str,
) -> ClientStatus {
    let client = start(client_config(&server.address(), trusted, identity), input());
    let error = server
        .accept()
        .err()
        .expect("le serveur a fini de négocier");
    // Le serveur sait pourquoi : le client lui répond, ou c'est lui qui refuse le client.
    let reason = error.to_string();
    assert!(reason.contains(expected), "{reason}");
    let status = wait_for(&client, |status| status.failures >= 1);
    assert_eq!((status.events, status.rejected_events), (0, 0));
    status
}

#[test]
fn a_server_certificate_that_does_not_hold_is_refused_before_anything_is_read() {
    let authority = Authority::new();
    for (certificate, failure) in [
        (Authority::new().server(), ClientFailure::UnknownAuthority),
        (authority.expired_server(), ClientFailure::Expired),
        (
            authority.server_named("autre.test"),
            ClientFailure::WrongName,
        ),
        (authority.future_server(), ClientFailure::BadCertificate),
    ] {
        let server = Server::with(server_config(&certificate, None, &[&TLS13, &TLS12]));
        let status = refused(&server, &authority, None, "received fatal alert");
        assert_eq!(status.last_failure, Some(failure));
        assert_eq!(status.connections, 0, "{failure:?}");
    }
    // Le banc fonctionne avec le bon certificat.
    let server = Server::of(&authority);
    let client = start(client_config(&server.address(), &authority, None), input());
    server.accept().expect("négociation").send(&xml("a", 0));
    wait_for(&client, |status| status.events == 1);
}

#[test]
fn mtls_is_accepted_with_the_right_client_certificate() {
    let authority = Authority::new();
    let clients = Authority::new();
    let leaf = authority.server();
    for versions in [&[&TLS12], &[&TLS13]] {
        let server = Server::with(server_config(&leaf, Some(&clients), versions));
        let identity = clients.client();
        let client = start(
            client_config(&server.address(), &authority, Some(&identity)),
            input(),
        );
        let mut session = server.accept().expect("négociation");
        assert_eq!(
            session.tls.peer_certificates(),
            Some(&[identity.der.clone()][..])
        );
        session.send(&xml("a", 0));
        wait_for(&client, |status| status.events == 1);
    }
}

#[test]
fn mtls_is_refused_without_a_client_certificate_or_with_a_foreign_one() {
    let authority = Authority::new();
    let clients = Authority::new();
    let leaf = authority.server();
    let foreign = Authority::new().client();
    for versions in [&[&TLS12], &[&TLS13]] {
        for (identity, expected) in [
            (None, "peer sent no certificates"),
            (Some(&foreign), "UnknownIssuer"),
        ] {
            let server = Server::with(server_config(&leaf, Some(&clients), versions));
            let status = refused(&server, &authority, identity, expected);
            assert_eq!(status.last_failure, Some(ClientFailure::ServerAlert));
        }
    }
}

#[test]
fn a_server_that_offers_only_tls_1_2_or_only_tls_1_3_is_accepted() {
    let authority = Authority::new();
    for (versions, negotiated) in [
        ([&TLS12], rustls::ProtocolVersion::TLSv1_2),
        ([&TLS13], rustls::ProtocolVersion::TLSv1_3),
    ] {
        let server = Server::with(server_config(&authority.server(), None, &versions));
        let client = start(client_config(&server.address(), &authority, None), input());
        let mut session = server.accept().expect("négociation");
        assert_eq!(session.tls.protocol_version(), Some(negotiated));
        session.send(&xml("a", 0));
        wait_for(&client, |status| status.events == 1);
    }
}

#[test]
fn a_server_that_does_not_speak_tls_is_refused() {
    use std::io::Write;
    let authority = Authority::new();
    let server = Server::of(&authority);
    let client = start(client_config(&server.address(), &authority, None), input());
    let mut socket = server.accept_tcp();
    socket.write_all(&xml("a", 0)).expect("envoi");
    let status = wait_for(&client, |status| status.failures >= 1);
    assert_eq!(status.last_failure, Some(ClientFailure::Tls));
    assert_eq!((status.events, status.connections), (0, 0));
}

#[test]
fn a_cut_in_the_middle_of_an_event_drops_the_piece_and_the_resent_events_are_written_once() {
    let authority = Authority::new();
    let server = Server::of(&authority);
    let mut cot = Setup::new(&Journal::default()).start();
    let client = start(
        client_config(&server.address(), &authority, None),
        cot.input.clone(),
    );
    let (first, second) = (xml("a", 0), xml("a", 1));
    let mut session = server.accept().expect("négociation");
    session.send(&first);
    session.send(&second[..second.len() / 2]);
    session.cut();
    let status = wait_for(&client, |status| status.failures == 1);
    assert_eq!(status.last_failure, Some(ClientFailure::Closed));
    for _ in 0..3 {
        cot.step();
    }
    let mut session = server.accept().expect("reconnexion");
    session.send(&first);
    session.send(&second);
    let status = wait_for(&client, |status| status.events == 3);
    // Un morceau gardé gâterait l'événement renvoyé.
    assert_eq!((status.rejected_events, status.connections), (0, 2));
    for _ in 0..5 {
        cot.step();
    }
    assert_eq!(cot.journal.seen.borrow().len(), 2);
    assert_eq!(cot.input.refusals().not_newer, 1);
}

#[test]
fn a_close_notify_from_the_server_ends_the_connection_and_the_client_comes_back() {
    let authority = Authority::new();
    let server = Server::of(&authority);
    let client = start(client_config(&server.address(), &authority, None), input());
    let mut session = server.accept().expect("négociation");
    session.close_notify();
    let status = wait_for(&client, |status| status.failures == 1);
    assert_eq!(status.last_failure, Some(ClientFailure::Closed));
    assert_eq!(status.state, ConnectionState::Waiting);
    server.accept().expect("reconnexion").send(&xml("a", 0));
    wait_for(&client, |status| status.events == 1);
}

#[test]
fn an_oversized_event_is_counted_and_the_connection_goes_on() {
    let authority = Authority::new();
    let server = Server::of(&authority);
    let client = start(client_config(&server.address(), &authority, None), input());
    let mut session = server.accept().expect("négociation");
    let mut big = xml("a", 0);
    let detail = format!("<detail t=\"{}\"/></event>", "x".repeat(20_000));
    big.truncate(big.len() - "</event>".len());
    big.extend_from_slice(detail.as_bytes());
    session.send(&big);
    session.send(&xml("a", 1));
    let status = wait_for(&client, |status| status.events == 1);
    assert_eq!((status.rejected_events, status.failures), (1, 0));
    assert_eq!(status.connections, 1);
}

#[test]
fn a_refused_stream_closes_the_connection_and_the_next_one_starts_afresh() {
    let authority = Authority::new();
    let server = Server::of(&authority);
    let client = start(client_config(&server.address(), &authority, None), input());
    let mut session = server.accept().expect("négociation");
    session.send(b"<!DOCTYPE x>");
    let status = wait_for(&client, |status| status.failures == 1);
    assert_eq!(
        status.last_failure,
        Some(ClientFailure::Stream(StreamError::Dtd))
    );
    session.wait_closed();
    server.accept().expect("reconnexion").send(&xml("a", 0));
    let status = wait_for(&client, |status| status.events == 1);
    assert_eq!(status.rejected_events, 0);
}

/// Un arrêt borné : bien moins que les délais de connexion et de négociation, de 10 s.
const PROMPT: Duration = Duration::from_secs(2);

fn assert_prompt(took: Duration) {
    assert!(took < PROMPT, "{took:?}");
}

#[test]
fn a_server_silent_on_tcp_blocks_neither_poll_write_nor_the_stop() {
    let authority = Authority::new();
    let server = Server::of(&authority);
    let mut adapter = adapter();
    let client = start(
        client_config(&server.address(), &authority, None),
        adapter.input(),
    );
    let mut socket = server.accept_tcp();
    let status = wait_for(&client, |status| {
        status.state == ConnectionState::Negotiating
    });
    assert_eq!((status.connections, status.failures), (0, 0));
    assert_eq!(adapter.poll_write(), None);
    assert_prompt(client.stop());
    wait_closed(&mut socket);
}

#[test]
fn a_server_silent_after_tls_blocks_neither_poll_write_nor_the_stop() {
    let authority = Authority::new();
    let server = Server::of(&authority);
    let mut adapter = adapter();
    let client = start(
        client_config(&server.address(), &authority, None),
        adapter.input(),
    );
    let session = server.accept().expect("négociation");
    wait_for(&client, |status| status.state == ConnectionState::Connected);
    assert_eq!(adapter.poll_write(), None);
    assert_prompt(client.abandon());
    session.wait_closed();
}

#[test]
fn a_stop_during_the_wait_returns_at_once() {
    let authority = Authority::new();
    let server = Server::of(&authority);
    let client = start(client_config(&server.address(), &authority, None), input());
    server.accept().expect("négociation").cut();
    wait_for(&client, |status| status.state == ConnectionState::Waiting);
    assert_prompt(client.stop());
}

#[test]
fn a_flooding_server_leaves_the_queue_bounded_and_the_losses_counted() {
    let authority = Authority::new();
    let server = Server::of(&authority);
    let mut limits = CotLimits::default();
    limits.queued = NonZeroUsize::new(4).expect("borne");
    let area = EntityArea::new("t1", "c42").expect("espace");
    let clock: Clock = || UnixMillis(START);
    let mut adapter = CotAdapter::new(area, clock, limits, &MemStore::new()).expect("adaptateur");
    let input = adapter.input();
    let client = start(
        client_config(&server.address(), &authority, None),
        input.clone(),
    );
    let mut session = server.accept().expect("négociation");
    let burst: Vec<u8> = (0..1_000).flat_map(|n| xml(&format!("u{n}"), 0)).collect();
    session.send(&burst);
    wait_for(&client, |status| status.events == 1_000);
    assert_eq!(input.refusals().queue_full, 996);
    let written = std::iter::from_fn(|| adapter.poll_write()).count();
    assert_eq!(written, 4);
    assert_prompt(client.stop());
    session.wait_closed();
}

#[test]
fn an_absent_server_is_reported_and_waited_for() {
    let authority = Authority::new();
    // Port réservé : aucun port choisi par le système, donc aucun autre test, ne le prend.
    let client = start(client_config("127.0.0.1:1", &authority, None), input());
    let status = wait_for(&client, |status| status.failures >= 1);
    assert_eq!(
        status.last_failure,
        Some(ClientFailure::Connect(
            std::io::ErrorKind::ConnectionRefused
        ))
    );
    assert_eq!(status.connections, 0);
}

#[test]
fn the_silence_limit_of_the_configuration_closes_a_quiet_connection() {
    let authority = Authority::new();
    let server = Server::of(&authority);
    let config = client_config(&server.address(), &authority, None)
        .with_silence_limit(Duration::from_millis(100))
        .expect("délai");
    let client = start(config, input());
    let session = server.accept().expect("négociation");
    let status = wait_for(&client, |status| status.failures >= 1);
    assert_eq!(status.last_failure, Some(ClientFailure::Silent));
    session.wait_closed();
}

#[test]
fn the_client_says_close_notify_when_it_is_the_one_to_close() {
    let authority = Authority::new();
    let server = Server::of(&authority);
    let connect = |limit| {
        let config = client_config(&server.address(), &authority, None)
            .with_silence_limit(limit)
            .expect("délai");
        let client = start(config, input());
        let session = server.accept().expect("négociation");
        wait_for(&client, |status| status.connections == 1);
        (client, session)
    };
    // Arrêt.
    let (client, session) = connect(LIMIT);
    assert_prompt(client.stop());
    session.wait_close_notify();
    // Flux refusé.
    let (_client, mut session) = connect(LIMIT);
    session.send(b"<!DOCTYPE x>");
    session.wait_close_notify();
    // Silence.
    let (_client, session) = connect(Duration::from_millis(100));
    session.wait_close_notify();
}
