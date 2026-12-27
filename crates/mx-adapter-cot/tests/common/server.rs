//! Faux serveur CoT sur la boucle locale, mené par le fil du test. Chaque attente est bornée.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use mx_adapter_cot::{
    ClientIdentity, ClientStatus, ConnectionId, CotClient, CotClientConfig, CotInput,
};
use rustls::server::WebPkiClientVerifier;
use rustls::version::{TLS12, TLS13};
use rustls::{RootCertStore, ServerConfig, ServerConnection, SupportedProtocolVersion};

use crate::pki::{Authority, Leaf, SERVER_NAME};

/// Au-delà, le test échoue : aucun ne reste figé.
pub(crate) const LIMIT: Duration = Duration::from_secs(10);

pub(crate) fn server_config(
    certificate: &Leaf,
    clients: Option<&Authority>,
    versions: &[&'static SupportedProtocolVersion],
) -> ServerConfig {
    #[expect(deprecated, reason = "`ring` seul est admis")]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = ServerConfig::builder_with_provider(Arc::clone(&provider))
        .with_protocol_versions(versions)
        .expect("versions");
    let builder = match clients {
        None => builder.with_no_client_auth(),
        Some(authority) => {
            let mut roots = RootCertStore::empty();
            roots.add(authority.der.clone()).expect("autorité");
            let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider)
                .build()
                .expect("vérificateur");
            builder.with_client_cert_verifier(verifier)
        }
    };
    builder
        .with_single_cert(vec![certificate.der.clone()], certificate.key())
        .expect("certificat serveur")
}

pub(crate) struct Server {
    listener: TcpListener,
    config: Arc<ServerConfig>,
}

impl Server {
    pub(crate) fn with(config: ServerConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("écoute");
        listener.set_nonblocking(true).expect("mode");
        Self {
            listener,
            config: Arc::new(config),
        }
    }

    /// Serveur valide d'`authority`, TLS 1.2 et 1.3, sans mTLS.
    pub(crate) fn of(authority: &Authority) -> Self {
        Self::with(server_config(&authority.server(), None, &[&TLS13, &TLS12]))
    }

    pub(crate) fn address(&self) -> String {
        self.listener.local_addr().expect("adresse").to_string()
    }

    pub(crate) fn accept_tcp(&self) -> TcpStream {
        let deadline = Instant::now() + LIMIT;
        loop {
            match self.listener.accept() {
                Ok((socket, _)) => {
                    socket.set_nonblocking(false).expect("mode");
                    socket.set_read_timeout(Some(LIMIT)).expect("borne");
                    socket.set_write_timeout(Some(LIMIT)).expect("borne");
                    return socket;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "aucune connexion");
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("accept : {error}"),
            }
        }
    }

    /// La seule attente fixe : prouver qu'il ne se passe rien.
    pub(crate) fn assert_no_connection_for(&self, duration: Duration) {
        thread::sleep(duration);
        let pending = self.listener.accept().map(|(_, from)| from);
        assert!(
            matches!(&pending, Err(error) if error.kind() == io::ErrorKind::WouldBlock),
            "{pending:?}"
        );
    }

    /// Accepte et négocie.
    pub(crate) fn accept(&self) -> io::Result<Session> {
        let mut socket = self.accept_tcp();
        let mut tls = ServerConnection::new(Arc::clone(&self.config)).expect("session");
        while tls.is_handshaking() {
            tls.complete_io(&mut socket)?;
        }
        Ok(Session { tls, socket })
    }
}

pub(crate) struct Session {
    pub(crate) tls: ServerConnection,
    socket: TcpStream,
}

impl Session {
    pub(crate) fn send(&mut self, bytes: &[u8]) {
        let mut stream = rustls::Stream::new(&mut self.tls, &mut self.socket);
        stream.write_all(bytes).expect("envoi");
        stream.flush().expect("envoi");
    }

    /// Ferme proprement la session TLS, puis le TCP.
    pub(crate) fn close_notify(&mut self) {
        self.tls.send_close_notify();
        self.tls.complete_io(&mut self.socket).expect("fermeture");
        self.socket.shutdown(Shutdown::Both).expect("coupure");
    }

    /// Coupe le TCP sans `close_notify`.
    pub(crate) fn cut(self) {
        self.socket.shutdown(Shutdown::Both).expect("coupure");
    }

    /// Attend que le client ferme.
    pub(crate) fn wait_closed(mut self) {
        wait_closed(&mut self.socket);
    }
}

pub(crate) fn wait_closed(socket: &mut TcpStream) {
    let mut buffer = [0_u8; 4096];
    loop {
        match socket.read(&mut buffer) {
            Ok(0) => return,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::ConnectionReset => return,
            Err(error) => panic!("le client n'a pas fermé : {error}"),
        }
    }
}

/// Événement valide de `uid`, `second` secondes après le départ du banc.
pub(crate) fn xml(uid: &str, second: u32) -> Vec<u8> {
    format!(
        "<event version=\"2.0\" uid=\"{uid}\" type=\"a-f-G-U-C\" \
         time=\"2023-11-14T22:13:{}Z\" stale=\"2023-11-14T23:13:20Z\">\
         <point lat=\"45\" lon=\"5\" hae=\"9999999\" ce=\"9999999\" le=\"9999999\"/></event>",
        20 + second
    )
    .into_bytes()
}

pub(crate) fn client_config(
    address: &str,
    authority: &Authority,
    identity: Option<&Leaf>,
) -> CotClientConfig {
    let pem = identity.map(|leaf| (leaf.cert_pem(), leaf.key_pem()));
    let identity = pem
        .as_ref()
        .map(|(certificates, key)| ClientIdentity { certificates, key });
    let connection = ConnectionId::new("tak").expect("connexion");
    CotClientConfig::new(
        address,
        SERVER_NAME,
        &authority.cert_pem(),
        identity,
        connection,
    )
    .expect("configuration")
}

pub(crate) fn start(config: CotClientConfig, input: CotInput) -> CotClient {
    CotClient::start(config, input).expect("fil")
}

/// Attend que l'état du client remplisse `done`.
pub(crate) fn wait_for(client: &CotClient, done: impl Fn(&ClientStatus) -> bool) -> ClientStatus {
    let deadline = Instant::now() + LIMIT;
    loop {
        let status = client.status();
        if done(&status) {
            return status;
        }
        assert!(
            Instant::now() < deadline,
            "état jamais atteint : {status:?}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}
