#![allow(
    dead_code,
    reason = "module partagé : chaque binaire de test n'en prend qu'une partie"
)]

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use mx_console::Server;

/// Trois nœuds, une coupure, quelques écritures : s'exécute en une fraction de seconde.
pub(crate) const PETIT: &str = r#"
format_version = 1
name = "petit"
seeds = [1]
duration_ms = 120_000
probe_ms = 1_000

[engine]
reconcile = true
sync_period_ms = 10_000

[[nodes]]
name = "relais"
[[nodes]]
name = "a"
[[nodes]]
name = "c"

[[links]]
name = "a-relais"
a = "a"
b = "relais"
latency_ms = 50
[[links]]
name = "relais-c"
a = "relais"
b = "c"
latency_ms = 50

[[events]]
kind = "cut"
at_ms = 5_000
link = "relais-c"
[[events]]
kind = "write"
at_ms = 10_000
node = "a"
entity = "/t1/c42/state/track/r1"
priority = "flash"
payload_o = 16
count = 3
every_ms = 1_000
[[events]]
kind = "restore"
at_ms = 60_000
link = "relais-c"
"#;

/// Dossier neuf contenant `petit.toml` et `sous/autre.toml`.
pub(crate) fn scenarios() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "scenarios-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(dir.join("sous")).expect("dossier");
    fs::write(dir.join("petit.toml"), PETIT).expect("scénario");
    fs::write(dir.join("sous/autre.toml"), PETIT).expect("scénario");
    fs::write(dir.join("notes.md"), "pas un scénario").expect("fichier");
    dir
}

pub(crate) fn start() -> SocketAddr {
    let server = Server::bind(0, &scenarios()).expect("écoute");
    let address = server.local_addr().expect("adresse");
    thread::spawn(move || server.serve());
    address
}

#[derive(Debug)]
pub(crate) struct Response {
    pub(crate) status: u16,
    pub(crate) head: String,
    pub(crate) body: String,
}

/// Envoie `request` telle quelle et lit la réponse jusqu'à la fermeture.
/// Bien au-delà des délais du serveur : son expiration est un échec, jamais une attente sans fin.
const PATIENCE: Duration = Duration::from_secs(30);

pub(crate) fn connect(address: SocketAddr) -> TcpStream {
    let stream = TcpStream::connect_timeout(&address, PATIENCE).expect("connexion");
    stream.set_read_timeout(Some(PATIENCE)).expect("délai");
    stream.set_write_timeout(Some(PATIENCE)).expect("délai");
    stream
}

pub(crate) fn send(address: SocketAddr, request: &[u8]) -> Response {
    let mut stream = connect(address);
    stream.write_all(request).expect("envoi");
    read(stream)
}

pub(crate) fn read(mut stream: TcpStream) -> Response {
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .expect("réponse du serveur, pas d'attente sans fin");
    let text = String::from_utf8(raw).expect("UTF-8");
    let (head, body) = text.split_once("\r\n\r\n").expect("en-têtes");
    Response {
        status: head.split(' ').nth(1).expect("code").parse().expect("code"),
        head: head.to_owned(),
        body: body.to_owned(),
    }
}

pub(crate) fn get(address: SocketAddr, target: &str) -> Response {
    send(
        address,
        format!("GET {target} HTTP/1.1\r\nHost: localhost:1\r\n\r\n").as_bytes(),
    )
}
