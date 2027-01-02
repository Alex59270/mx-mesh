//! Le lien ouvert depuis les fichiers de la commande de création : deux nœuds assemblés sur UDP
//! en boucle locale, redémarrage, démarrages refusés, mode `external`.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[path = "common/ports.rs"]
mod ports;

use std::cell::RefCell;
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use common::{hex, key, pem, seed, trial, write, NODE_A, NODE_B, PSK};
use matrix::mx_core::{Millis, NodeId, UnixMillis};
use matrix::ports::{Destination, Frame, LinkChange, SessionTransport, Transport, TransportError};
use matrix::{HostTime, Notice};
use mx_adapter_cot::{ConnectionId, CotObservation, CotStream};
use mx_crypto_link::{HandshakeError, LinkBudget, PacedTransport};
use mx_node::{Assembled, Config, EpochFileError, Link, LinkError};
use mx_store_redb::RedbStore;
use ports::free_port;

/// 2023-11-14T22:13:20Z.
const START: u64 = 1_700_000_000_000;

/// Le lien, que le test garde sous la main après l'avoir donné au nœud.
#[derive(Debug, Clone)]
struct Shared(Rc<RefCell<Link>>);

impl Transport for Shared {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.0.borrow_mut().send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.0.borrow_mut().poll_recv()
    }
}

impl SessionTransport for Shared {
    type Error = HandshakeError;

    fn is_up(&self, peer: &NodeId) -> bool {
        self.0.borrow().is_up(peer)
    }

    fn poll(&mut self, now: Millis) -> Result<(), HandshakeError> {
        self.0.borrow_mut().poll(now)
    }

    fn poll_event(&mut self) -> Option<(NodeId, LinkChange)> {
        self.0.borrow_mut().poll_event()
    }

    fn more_to_read(&self) -> bool {
        self.0.borrow().more_to_read()
    }

    fn close(&mut self, peer: &NodeId) {
        self.0.borrow_mut().close(peer);
    }

    fn reopen(&mut self, peer: &NodeId) {
        self.0.borrow_mut().reopen(peer);
    }
}

struct Running {
    assembled: Assembled<Shared, RedbStore, fn() -> UnixMillis>,
    link: Shared,
}

fn node_a() -> NodeId {
    NodeId(key(NODE_A).0)
}

fn node_b() -> NodeId {
    NodeId(key(NODE_B).0)
}

fn clock() -> UnixMillis {
    UnixMillis(START)
}

fn socket() -> UdpSocket {
    UdpSocket::bind("127.0.0.1:0").expect("socket")
}

/// Une socket dont le port peut être rendu puis repris.
fn reserved() -> UdpSocket {
    UdpSocket::bind(("127.0.0.1", free_port())).expect("socket")
}

fn address(socket: &UdpSocket) -> SocketAddr {
    socket.local_addr().expect("adresse")
}

/// Remplace dans `dir/node.toml` la ligne qui commence par `name` par `name = value`.
fn set(dir: &Path, name: &str, value: &str) {
    let path = dir.join("node.toml");
    let text = std::fs::read_to_string(&path).expect("configuration");
    let prefix = format!("{name} = ");
    assert!(text.lines().any(|line| line.starts_with(&prefix)), "{name}");
    let text: String = text
        .lines()
        .map(|line| match line.starts_with(&prefix) {
            true => format!("{prefix}{value}\n"),
            false => format!("{line}\n"),
        })
        .collect();
    write(&path, text);
}

/// Un essai dont chaque nœud vise la socket de l'autre.
fn connected() -> (PathBuf, UdpSocket, UdpSocket) {
    let essai = trial();
    let (a, b) = (reserved(), socket());
    set(&essai.join("a"), "remote", &format!("\"{}\"", address(&b)));
    set(&essai.join("b"), "remote", &format!("\"{}\"", address(&a)));
    (essai, a, b)
}

fn config(dir: &Path) -> Config {
    Config::from_file(dir.join("node.toml")).expect("configuration")
}

fn start(dir: &Path, socket: UdpSocket) -> Running {
    start_by(dir, socket, Entry::Plain)
}

/// L'entrée par laquelle le nœud est assemblé.
#[derive(Clone, Copy)]
enum Entry {
    Plain,
    Session,
}

fn start_by(dir: &Path, socket: UdpSocket, entry: Entry) -> Running {
    let config = config(dir);
    let link = config.open_link_on(socket, &mut io::sink()).expect("lien");
    let store = config.open_journal(&link).expect("journal");
    let link = Shared(Rc::new(RefCell::new(link)));
    let neighbors = config.neighbors();
    let transport = link.clone();
    let assembled = match entry {
        Entry::Plain => config.assemble(transport, store, neighbors, clock as _),
        Entry::Session => config.assemble_session(transport, store, neighbors, clock as _),
    }
    .expect("assemblage");
    Running { assembled, link }
}

fn observation(uid: &str, connection: &str) -> CotObservation {
    let event = format!(
        "<event version=\"2.0\" uid=\"{uid}\" type=\"a-f-G\" time=\"2023-11-14T22:13:20Z\" \
         stale=\"2023-11-14T23:13:20Z\"><point lat=\"1\" lon=\"2\" hae=\"0\" ce=\"1\" \
         le=\"1\"/></event>"
    );
    let connection = ConnectionId::new(connection).expect("connexion");
    CotStream::new(connection)
        .push(event.as_bytes())
        .into_iter()
        .next()
        .expect("événement")
        .expect("lisible")
}

/// Fait avancer les deux nœuds jusqu'à ce que `done` soit vrai, 10 s au plus.
fn run_until(a: &mut Running, b: &mut Running, mut done: impl FnMut(&Running, &Running) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    for round in 0..100_000_u64 {
        let at = HostTime::new(UnixMillis(START + round * 100), Millis(round * 100));
        for running in [&mut *a, &mut *b] {
            for notice in running.assembled.node.step(at).expect("pas") {
                assert!(
                    !matches!(notice, Notice::WriteRejected { .. }),
                    "{notice:?}"
                );
            }
        }
        if round >= 20 && done(a, b) {
            return;
        }
        assert!(Instant::now() < deadline, "état jamais atteint");
        std::thread::yield_now();
    }
    panic!("état jamais atteint");
}

/// Écrit `uid` sur `from`, puis l'offre à `to` : reçu, `to` le refuse comme déjà connu.
fn carries(from: &mut Running, to: &mut Running, uid: &str) -> bool {
    let seen = to.assembled.input.refusals().not_newer;
    from.assembled
        .input
        .offer(observation(uid, "tak-a"))
        .expect("file");
    run_until(from, to, |_, _| true);
    to.assembled
        .input
        .offer(observation(uid, "tak-a"))
        .expect("file");
    run_until(from, to, |_, _| true);
    to.assembled.input.refusals().not_newer > seen
}

fn epoch(dir: &Path) -> String {
    let text = std::fs::read_to_string(dir.join("link.epoch")).expect("époque");
    text.split(' ').nth(2).expect("numéro").to_owned()
}

#[test]
fn two_nodes_made_by_the_command_exchange_cot_writes_over_udp_and_after_a_restart() {
    let (essai, first, second) = connected();
    let (dir_a, dir_b) = (essai.join("a"), essai.join("b"));
    let listen = address(&first);
    let mut a = start(&dir_a, first);
    let mut b = start(&dir_b, second);
    assert!(carries(&mut a, &mut b, "de-a"));
    assert!(carries(&mut b, &mut a, "de-b"));
    assert_eq!(epoch(&dir_a), "0");

    drop(a);
    let mut a = start(&dir_a, UdpSocket::bind(listen).expect("même port"));
    assert_eq!(epoch(&dir_a), "1");
    assert!(carries(&mut a, &mut b, "apres"));
    let counters = b.link.0.borrow().counters(node_a()).expect("voisin");
    let encrypted = counters.encrypted.expect("lien chiffré");
    assert_eq!((encrypted.replayed, encrypted.unauthenticated), (0, 0));
}

#[test]
fn a_shared_key_node_assembled_by_the_session_entry_exchanges_writes_as_by_assemble() {
    let (essai, first, second) = connected();
    let (dir_a, dir_b) = (essai.join("a"), essai.join("b"));
    let listen = address(&first);
    let mut a = start_by(&dir_a, first, Entry::Session);
    let mut b = start(&dir_b, second);
    assert!(carries(&mut a, &mut b, "de-a"));
    assert!(carries(&mut b, &mut a, "de-b"));

    drop(a);
    let socket = UdpSocket::bind(listen).expect("même port");
    let mut a = start_by(&dir_a, socket, Entry::Session);
    assert!(carries(&mut a, &mut b, "apres-a"));
    assert!(carries(&mut b, &mut a, "apres-b"));
}

#[test]
fn without_frame_bytes_the_frames_have_the_size_of_the_link() {
    let (essai, first, second) = connected();
    let (dir_a, dir_b) = (essai.join("a"), essai.join("b"));
    for dir in [&dir_a, &dir_b] {
        let path = dir.join("node.toml");
        let text = std::fs::read_to_string(&path).expect("configuration");
        assert!(text.contains("frame_bytes = 1200\n"));
        write(&path, text.replace("frame_bytes = 1200\n", ""));
    }
    let mut a = start(&dir_a, first);
    let mut b = start(&dir_b, second);
    // Avec les 200 o par défaut du moteur, l'objet serait refusé à l'écriture.
    assert!(carries(&mut a, &mut b, &"a".repeat(64)));
}

#[test]
fn with_two_different_keys_nothing_passes_and_the_counter_says_it() {
    let (essai, first, second) = connected();
    write(&essai.join("b/link.key"), seed(PSK.wrapping_add(1)));
    let mut a = start(&essai.join("a"), first);
    let mut b = start(&essai.join("b"), second);
    assert!(!carries(&mut a, &mut b, "de-a"));
    let counters = b.link.0.borrow().counters(node_a()).expect("voisin");
    assert!(counters.encrypted.expect("lien chiffré").unauthenticated > 0);
}

#[test]
fn the_opened_link_gives_the_budget_that_the_configuration_allows() {
    let (essai, first, _second) = connected();
    let dir = essai.join("a");
    let link = config(&dir)
        .open_link_on(first, &mut io::sink())
        .expect("lien");
    assert_eq!(link.budget(), LinkBudget(1_207));
}

/// Le lien est ouvert sur une socket neuve ; rend ce qui est arrivé chez le voisin.
fn refused_opening(dir: &Path) -> (LinkError, Option<usize>) {
    let neighbor = socket();
    neighbor.set_nonblocking(true).expect("mode");
    set(dir, "remote", &format!("\"{}\"", address(&neighbor)));
    let refused = config(dir)
        .open_link_on(socket(), &mut io::sink())
        .expect_err("refus");
    let received = neighbor.recv(&mut [0; 2_048]).ok();
    (refused, received)
}

#[test]
fn a_journal_without_its_epoch_file_opens_no_link() {
    let dir = trial().join("a");
    write(&dir.join("journal.redb"), b"journal");
    let (refused, received) = refused_opening(&dir);
    let path = dir.join("link.epoch");
    assert_eq!(refused, LinkError::Epoch(EpochFileError::Missing { path }));
    assert_eq!(received, None);
    assert!(!dir.join("link.epoch").exists());
}

#[test]
fn an_epoch_that_cannot_be_written_names_the_file_and_the_cause() {
    let dir = trial().join("a");
    // Un dossier à la place du fichier écrit à part : l'écriture échoue.
    std::fs::create_dir_all(dir.join("link.epoch.new/plein")).expect("dossier");
    let (refused, received) = refused_opening(&dir);
    let path = dir.join("link.epoch");
    // Retirer un dossier comme un fichier : Windows répond « accès refusé ».
    let cause = if cfg!(windows) {
        "accès refusé"
    } else {
        "est un dossier"
    };
    assert_eq!(
        refused.to_string(),
        format!(
            "fichier d'époque {path:?} : écriture impossible ({cause}), le lien ne s'ouvre pas ; \
             vérifier la place libre et les droits du dossier"
        )
    );
    assert_eq!(received, None);
    assert!(!dir.join("link.epoch").exists());
}

#[cfg(unix)]
#[test]
fn a_named_pipe_as_epoch_lock_is_refused() {
    let dir = trial().join("a");
    let lock = dir.join("link.epoch.lock");
    let made = std::process::Command::new("mkfifo").arg(&lock).status();
    assert!(made.expect("mkfifo").success());
    // Sans le refus, l'ouverture attendrait un lecteur : l'attente est bornée.
    let (done, result) = std::sync::mpsc::channel();
    let file = dir.join("node.toml");
    std::thread::spawn(move || {
        let config = Config::from_file(file).expect("configuration");
        let opened = config.open_link_on(socket(), &mut Vec::new()).map(drop);
        let _ = done.send((opened, config.reset_epoch()));
    });
    let (opened, reset) = result
        .recv_timeout(Duration::from_secs(5))
        .expect("bloqué sur le tube");
    let refusal = EpochFileError::NotAFile { path: lock.clone() };
    assert_eq!(
        refusal.to_string(),
        format!("{lock:?} n'est pas un fichier ordinaire")
    );
    assert_eq!(opened, Err(LinkError::Epoch(refusal.clone())));
    assert_eq!(reset, Err(refusal));
}

#[test]
fn a_first_start_stopped_before_the_journal_starts_again() {
    let dir = trial().join("a");
    for expected in ["0", "1"] {
        let link = config(&dir)
            .open_link_on(socket(), &mut io::sink())
            .expect("lien");
        assert_eq!(epoch(&dir), expected);
        assert!(!dir.join("journal.redb").exists());
        drop(link);
    }
}

#[test]
fn two_links_of_one_node_are_never_open_together() {
    let dir = trial().join("a");
    let config = config(&dir);
    let first = config
        .open_link_on(socket(), &mut io::sink())
        .expect("lien");
    let refused = config
        .open_link_on(socket(), &mut io::sink())
        .expect_err("refus");
    assert!(
        matches!(refused, LinkError::Epoch(EpochFileError::Locked { .. })),
        "{refused:?}"
    );
    drop(first);
    config
        .open_link_on(socket(), &mut io::sink())
        .expect("lien");
}

#[test]
fn open_link_binds_the_listen_address() {
    let dir = trial().join("a");
    let taken = reserved();
    set(&dir, "listen", &format!("\"{}\"", address(&taken)));
    let refused = config(&dir).open_link(&mut io::sink()).expect_err("refus");
    let expected = LinkError::Socket {
        link: None,
        listen: address(&taken),
        cause: io::ErrorKind::AddrInUse,
    };
    assert_eq!(refused, expected);
    assert_eq!(
        refused.to_string(),
        format!(
            "lien : socket UDP sur {} impossible : {}",
            address(&taken),
            io::ErrorKind::AddrInUse
        )
    );
    drop(taken);
    config(&dir).open_link(&mut io::sink()).expect("lien");
}

fn external(dir: &Path, reason: &str) {
    let path = dir.join("node.toml");
    let text = std::fs::read_to_string(&path).expect("configuration");
    let from = "mode = \"aead_psk\"\nkey_file = \"link.key\"\nkey_id = 0\n\
                epoch_file = \"link.epoch\"\n";
    assert!(text.contains(from));
    let to = format!("mode = \"external\"\nreason = {reason}\n");
    write(&path, text.replace(from, &to));
}

#[test]
fn an_external_link_warns_once_at_each_opening_with_its_reason() {
    let dir = trial().join("a");
    external(&dir, "\"radio\\nWARN faux\"");
    for _ in 0..2 {
        let mut warnings = Vec::new();
        let link = config(&dir)
            .open_link_on(socket(), &mut warnings)
            .expect("lien");
        assert_eq!(
            String::from_utf8(warnings).expect("texte"),
            "WARN mx-node : lien « external », mx ne chiffre pas ce lien ; raison : \
             \"radio\\nWARN faux\"\n"
        );
        assert_eq!(link.budget(), LinkBudget(1_232));
        let counters = link.counters(node_b()).expect("voisin");
        assert_eq!(counters.encrypted, None);
        assert_eq!(config(&dir).encryption(), "external");
    }
    assert!(!dir.join("link.epoch").exists());
}

#[test]
fn an_encrypted_link_warns_of_nothing() {
    let dir = trial().join("a");
    let mut warnings = Vec::new();
    config(&dir)
        .open_link_on(socket(), &mut warnings)
        .expect("lien");
    assert!(warnings.is_empty());
}

#[derive(Debug)]
struct Closed;

impl io::Write for Closed {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_warning_that_cannot_be_written_does_not_stop_the_link() {
    let dir = trial().join("a");
    external(&dir, "\"VPN\"");
    config(&dir)
        .open_link_on(socket(), &mut Closed)
        .expect("lien");
}

/// Envoie au voisin du lien une trame de `length` octets.
fn send(link: &mut Link, length: usize) -> Result<(), TransportError> {
    let frame = Frame {
        bytes: vec![7; length],
    };
    link.send(&Destination::Peer(NodeId(key(NODE_B).0)), frame)
}

#[test]
fn both_links_send_receive_and_count() {
    for (chooses_external, on_the_wire) in [(false, 125), (true, 100)] {
        let dir = trial().join("a");
        if chooses_external {
            external(&dir, "\"VPN\"");
        }
        let neighbor = socket();
        set(&dir, "remote", &format!("\"{}\"", address(&neighbor)));
        let own = socket();
        let listen = address(&own);
        let mut link = config(&dir)
            .open_link_on(own, &mut io::sink())
            .expect("lien");
        send(&mut link, 100).expect("envoi");
        neighbor
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("délai");
        assert_eq!(neighbor.recv(&mut [0; 2_048]).expect("trame"), on_the_wire);
        assert!(send(&mut link, 1_233).is_err());
        // Sans débit déclaré, seule une trame refusée avant UDP est comptée.
        let expected = if chooses_external { 0 } else { 1_233 };
        assert_eq!(link.released(Millis(0)).0, expected);

        // Un intrus, puis une trame du voisin : en clair, écartée par le lien chiffré.
        socket().send_to(b"intrus", listen).expect("envoi");
        neighbor.send_to(&[0; 50], listen).expect("envoi");
        let deadline = Instant::now() + Duration::from_secs(10);
        let received = loop {
            let received = link.poll_recv().map(|(_, frame)| frame.bytes.len());
            let counters = link.counters(node_b()).expect("voisin");
            let discarded = counters.encrypted.map_or(0, |c| c.unauthenticated);
            if received.is_some() || discarded > 0 {
                break received;
            }
            assert!(Instant::now() < deadline, "rien reçu");
        };
        assert_eq!(received, chooses_external.then_some(50));
        let counters = link.counters(node_b()).expect("voisin");
        assert_eq!(counters.udp.foreign_datagrams, 1);
    }
}

/// Toutes les écritures usuelles de `bytes`.
fn spellings(bytes: &[u8]) -> [String; 4] {
    let base64 = pem("X", bytes);
    let base64 = base64.lines().nth(1).expect("ligne").to_owned();
    let list = format!("{bytes:?}");
    [
        String::from_utf8_lossy(bytes).into_owned(),
        hex(bytes),
        base64,
        list.trim_matches(['[', ']']).to_owned(),
    ]
}

#[test]
fn the_shared_key_is_in_no_debug_output_and_its_file_is_private() {
    let dir = trial().join("a");
    let config = config(&dir);
    let link = config
        .open_link_on(socket(), &mut io::sink())
        .expect("lien");
    // Une clé d'un octet de trop : le refus n'en montre rien.
    let long = trial().join("a");
    write(&long.join("link.key"), [&seed(PSK)[..], &[0]].concat());
    let refused = Config::from_file(long.join("node.toml")).expect_err("refus");
    let shown = format!("{config:?} {link:?} {refused} {refused:?}");
    for secret in spellings(&seed(PSK)) {
        assert!(!shown.contains(&secret), "{secret} : {shown}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in ["link.key", "link.epoch", "link.epoch.lock"] {
            let metadata = std::fs::metadata(dir.join(name)).expect("fichier");
            assert_eq!(metadata.permissions().mode() & 0o077, 0, "{name}");
        }
    }
}

#[test]
fn a_reset_recreates_the_epoch_file_and_leaves_the_journal() {
    let dir = trial().join("a");
    write(&dir.join("journal.redb"), b"journal");
    config(&dir).reset_epoch().expect("reprise");
    assert_eq!(
        std::fs::read(dir.join("journal.redb")).expect("journal"),
        b"journal"
    );
    assert_eq!(epoch(&dir), "0");
    assert!(matches!(
        config(&dir).reset_epoch(),
        Err(EpochFileError::Healthy { .. })
    ));
    external(&dir, "\"VPN\"");
    assert_eq!(config(&dir).reset_epoch(), Err(EpochFileError::NoEpochFile));
}

#[cfg(unix)]
#[test]
fn a_journal_that_is_a_dangling_symbolic_link_counts_as_existing() {
    let dir = trial().join("a");
    // Posé après la lecture, qui le refuserait.
    let config = config(&dir);
    std::os::unix::fs::symlink("ailleurs/journal.redb", dir.join("journal.redb")).expect("lien");
    let refused = config
        .open_link_on(socket(), &mut io::sink())
        .expect_err("refus");
    let missing = EpochFileError::Missing {
        path: dir.join("link.epoch"),
    };
    assert_eq!(refused, LinkError::Epoch(missing));
    assert!(!dir.join("link.epoch").exists());
}

/// Le journal se crée en effaçant `<journal>.new` : un fichier d'époque de ce nom disparaît, et le
/// journal effacé seul fait repartir l'époque.
#[test]
fn an_epoch_is_not_issued_twice_after_the_journal_is_removed() {
    let dir = trial().join("a");
    let file = dir.join("node.toml");
    let text = std::fs::read_to_string(&file).expect("configuration");
    write(
        &file,
        text.replace("\"link.epoch\"", "\"journal.redb.new\""),
    );
    // Un démarrage, et l'époque qu'il a prise ; `None` s'il est refusé.
    let start = || {
        let config = Config::from_file(&file).ok()?;
        let link = config
            .open_link_on(socket(), &mut io::sink())
            .expect("lien");
        let issued = std::fs::read(dir.join("journal.redb.new")).expect("époque");
        config.open_journal(&link).expect("journal");
        Some(issued)
    };
    let first = start();
    if first.is_some() {
        std::fs::remove_file(dir.join("journal.redb")).expect("retrait");
    }
    let second = start();
    assert!(
        first.is_none() || first != second,
        "époque répétée : {first:?}"
    );
    let refused = Config::from_file(&file).expect_err("refus").to_string();
    assert!(refused.contains("autre fichier du nœud"), "{refused}");
}
