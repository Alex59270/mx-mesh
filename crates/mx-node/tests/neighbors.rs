//! Un nœud à plusieurs voisins, lus de `[[link]]`, sur de vrais liens UDP en boucle locale.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[path = "common/ports.rs"]
mod ports;
#[cfg(target_os = "linux")]
#[path = "common/program.rs"]
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod program;

use std::cell::RefCell;
use std::collections::HashSet;
use std::io;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use common::{key, rights_text, seed, signed, signer, trial, write, ADMIN, NODE_A, NODE_B, PSK};
use matrix::mx_core::{EntityPrefix, Millis, NodeId, PublicKey, UnixMillis};
use matrix::ports::{Destination, Frame, Transport, TransportError};
use matrix::{mx_registry, HostTime, Notice};
use mx_adapter_cot::{ConnectionId, CotObservation, CotStream};
use mx_node::{Assembled, Config, Link, LinkCounters, LinkError, LinkRank};
use mx_store_redb::RedbStore;
use ports::free_port;

/// 2023-11-14T22:13:20Z.
const START: u64 = 1_700_000_000_000;

const NODE_C: u8 = 0x20;
const NODE_D: u8 = 0x40;
const NODE_E: u8 = 0x60;

fn hex_key(node: u8) -> String {
    common::hex(&key(node).0)
}

/// Remplace les liens de la configuration de `dir` : graine du voisin, port d'écoute, adresse
/// visée.
fn set_links(dir: &Path, links: &[(u8, u16, String)]) {
    let path = dir.join("node.toml");
    let text = std::fs::read_to_string(&path).expect("configuration");
    let mut text = text[..text.find("[link]").expect("section")].to_owned();
    for (neighbor, listen, remote) in links {
        text.push_str(&format!(
            "[[link]]\nneighbor = \"{}\"\nlisten = \"127.0.0.1:{listen}\"\nremote = \
             \"{remote}\"\n",
            hex_key(*neighbor)
        ));
    }
    write(&path, text);
}

fn local(port: u16) -> String {
    format!("127.0.0.1:{port}")
}

fn config(dir: &Path) -> Config {
    Config::from_file(dir.join("node.toml")).expect("configuration")
}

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

struct Running {
    assembled: Assembled<Shared, RedbStore, fn() -> UnixMillis>,
    link: Shared,
}

impl Running {
    fn counters(&self, neighbor: u8) -> LinkCounters {
        let link = self.link.0.borrow();
        link.counters(NodeId(key(neighbor).0)).expect("voisin")
    }

    fn write(&mut self, uid: &str) {
        let input = &self.assembled.input;
        input.offer(observation(uid)).expect("file");
    }

    /// Vrai si l'objet `uid`, offert de nouveau, est refusé comme déjà connu.
    fn knows(&mut self, uid: &str, nodes: &mut Clock) -> bool {
        let seen = self.assembled.input.refusals().not_newer;
        self.write(uid);
        nodes.run(&mut [self]);
        self.assembled.input.refusals().not_newer > seen
    }
}

fn clock() -> UnixMillis {
    UnixMillis(START)
}

fn start(dir: &Path) -> Running {
    let config = config(dir);
    let link = config.open_link(&mut io::sink()).expect("lien");
    let store = config.open_journal(&link).expect("journal");
    let link = Shared(Rc::new(RefCell::new(link)));
    let neighbors = config.neighbors();
    let assembled = config
        .assemble(link.clone(), store, neighbors, clock as _)
        .expect("assemblage");
    Running { assembled, link }
}

/// Le temps monotone des nœuds d'un essai, qui ne recule pas.
#[derive(Default)]
struct Clock(u64);

impl Clock {
    /// Trente pas de 100 ms de chaque nœud.
    fn run(&mut self, nodes: &mut [&mut Running]) {
        for _ in 0..30 {
            self.0 += 1;
            let elapsed = self.0 * 100;
            let at = HostTime::new(UnixMillis(START + elapsed), Millis(elapsed));
            for node in nodes.iter_mut() {
                for notice in node.assembled.node.step(at).expect("pas") {
                    assert!(
                        !matches!(notice, Notice::WriteRejected { .. }),
                        "{notice:?}"
                    );
                }
            }
            std::thread::yield_now();
        }
    }
}

fn observation(uid: &str) -> CotObservation {
    let event = format!(
        "<event version=\"2.0\" uid=\"{uid}\" type=\"a-f-G\" time=\"2023-11-14T22:13:20Z\" \
         stale=\"2023-11-14T23:13:20Z\"><point lat=\"1\" lon=\"2\" hae=\"0\" ce=\"1\" \
         le=\"1\"/></event>"
    );
    let connection = ConnectionId::new("tak-a").expect("connexion");
    CotStream::new(connection)
        .push(event.as_bytes())
        .into_iter()
        .next()
        .expect("événement")
        .expect("lisible")
}

/// Un fichier de droits qui enrôle `nodes` et leur donne la cellule `c1`.
fn rights(nodes: &[u8]) -> String {
    let admin = signer(ADMIN);
    let prefix: EntityPrefix = "c1/obs".parse().expect("préfixe");
    let mut operations = Vec::new();
    for node in nodes {
        let node: PublicKey = key(*node);
        let enrolment = mx_registry::enrolment("t1", &node).expect("enrôlement");
        operations.push(signed(enrolment, &admin));
        let grant = mx_registry::acl_grant("t1", &node, &prefix).expect("droit");
        operations.push(signed(grant, &admin));
    }
    rights_text(&[key(ADMIN)], &operations)
}

/// Une copie du dossier `from`, avec l'identité `node` et la clé partagée `psk`.
fn other_node(from: &Path, node: u8, psk: u8) -> PathBuf {
    let dir = from.with_file_name("e");
    std::fs::create_dir(&dir).expect("dossier");
    for name in ["node.toml", "rights.toml", "identity.key", "link.key"] {
        std::fs::copy(from.join(name), dir.join(name)).expect("copie");
    }
    write(&dir.join("identity.key"), seed(node));
    write(&dir.join("link.key"), seed(psk));
    dir
}

/// `a` relié à C absent, D muet, E à la mauvaise clé et, en dernier, B sain.
#[test]
fn an_absent_a_mute_and_a_wrongly_keyed_neighbor_do_not_hinder_a_healthy_one() {
    let essai = trial();
    let (dir_a, dir_b) = (essai.join("a"), essai.join("b"));
    let everyone = rights(&[NODE_A, NODE_B, NODE_E]);
    write(&dir_a.join("rights.toml"), &everyone);
    write(&dir_b.join("rights.toml"), &everyone);
    let dir_e = other_node(&dir_b, NODE_E, PSK.wrapping_add(1));
    let mute = UdpSocket::bind("127.0.0.1:0").expect("socket");
    let [to_c, to_d, to_e, to_b] = [(); 4].map(|()| free_port());
    let [c, b, e] = [(); 3].map(|()| free_port());
    let d = mute.local_addr().expect("adresse").to_string();
    set_links(
        &dir_a,
        &[
            (NODE_C, to_c, local(c)),
            (NODE_D, to_d, d),
            (NODE_E, to_e, local(e)),
            (NODE_B, to_b, local(b)),
        ],
    );
    set_links(&dir_b, &[(NODE_A, b, local(to_b))]);
    set_links(&dir_e, &[(NODE_A, e, local(to_e))]);
    let (mut a, mut b, mut e) = (start(&dir_a), start(&dir_b), start(&dir_e));
    let mut time = Clock::default();

    a.write("de-a");
    b.write("de-b");
    e.write("de-e");
    let deadline = Instant::now() + Duration::from_secs(10);
    while a
        .counters(NODE_E)
        .encrypted
        .expect("chiffré")
        .unauthenticated
        == 0
    {
        assert!(Instant::now() < deadline, "rien reçu de E");
        time.run(&mut [&mut a, &mut b, &mut e]);
    }
    time.run(&mut [&mut a, &mut b, &mut e]);

    assert!(b.knows("de-a", &mut time), "de a vers b");
    assert!(a.knows("de-b", &mut time), "de b vers a");
    assert!(!a.knows("de-e", &mut time), "de e, à la mauvaise clé");
    let healthy = a.counters(NODE_B).encrypted.expect("chiffré");
    assert_eq!((healthy.unauthenticated, healthy.replayed), (0, 0));
    for silent in [NODE_C, NODE_D] {
        let counters = a.counters(silent).encrypted.expect("chiffré");
        assert_eq!(counters.unauthenticated, 0, "{silent}");
    }
    mute.set_nonblocking(true).expect("mode");
    assert!(mute.recv(&mut [0; 2_048]).is_ok(), "a n'émet plus vers D");
}

/// Le dossier de `a`, réglé sur trois voisins : les sockets qu'il vise et ses ports d'écoute.
fn three_neighbors() -> (PathBuf, [UdpSocket; 3], [u16; 3]) {
    let dir = trial().join("a");
    let remotes = [(); 3].map(|()| {
        let socket = UdpSocket::bind("127.0.0.1:0").expect("socket");
        let patience = Some(Duration::from_secs(10));
        socket.set_read_timeout(patience).expect("délai");
        socket
    });
    let listens = [(); 3].map(|()| free_port());
    let at = |rank: usize| remotes[rank].local_addr().expect("adresse").to_string();
    set_links(
        &dir,
        &[
            (NODE_B, listens[0], at(0)),
            (NODE_C, listens[1], at(1)),
            (NODE_D, listens[2], at(2)),
        ],
    );
    (dir, remotes, listens)
}

/// L'époque et le compteur sont aux octets 1 à 8 d'une trame chiffrée.
#[test]
fn no_epoch_and_counter_is_shared_between_the_neighbors_or_after_a_reopening() {
    let (dir, remotes, _) = three_neighbors();
    let mut positions = Vec::new();
    for _ in 0..3 {
        let mut link = config(&dir).open_link(&mut io::sink()).expect("liens");
        for (neighbor, socket) in [NODE_B, NODE_C, NODE_D].into_iter().zip(&remotes) {
            let to = Destination::Peer(NodeId(key(neighbor).0));
            link.send(&to, Frame { bytes: vec![7] }).expect("envoi");
            let mut frame = [0; 64];
            let length = socket.recv(&mut frame).expect("trame");
            assert_eq!(length, 26);
            positions.push(*frame[1..].first_chunk::<8>().expect("position"));
        }
    }
    let distinct: HashSet<_> = positions.iter().collect();
    assert_eq!(distinct.len(), 9, "{positions:?}");
}

#[test]
fn a_port_taken_for_the_second_link_refuses_all_and_takes_no_epoch() {
    let (dir, _, listens) = three_neighbors();
    let taken = UdpSocket::bind(("127.0.0.1", listens[1])).expect("socket");
    let refused = config(&dir).open_link(&mut io::sink()).expect_err("refus");
    let expected = LinkError::Socket {
        link: Some(LinkRank(2)),
        listen: taken.local_addr().expect("adresse"),
        cause: io::ErrorKind::AddrInUse,
    };
    assert_eq!(refused, expected);
    assert!(!dir.join("link.epoch").exists());
}

#[test]
fn a_single_given_socket_is_refused_when_there_are_several_neighbors() {
    let (dir, _, _) = three_neighbors();
    let socket = UdpSocket::bind("127.0.0.1:0").expect("socket");
    let refused = config(&dir)
        .open_link_on(socket, &mut io::sink())
        .expect_err("refus");
    assert_eq!(refused, LinkError::SocketPerNeighbor);
    assert!(!dir.join("link.epoch").exists());
    assert!(!dir.join("link.epoch.lock").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn the_program_says_one_line_for_each_neighbor() {
    let (dir, _, _) = three_neighbors();
    let mut program = program::Program::run(&dir.join("node.toml"));
    for neighbor in [NODE_B, NODE_C, NODE_D] {
        let line = format!("voisin {} : rien reçu", &hex_key(neighbor)[..8]);
        program.wait_for(&line);
    }
    let ended = program.stop(rustix::process::Signal::TERM);
    assert_eq!(ended.code, Some(0), "{}", ended.said);
}

#[cfg(target_os = "linux")]
#[test]
fn the_program_does_not_start_when_a_port_is_taken_and_names_it() {
    let (dir, _, listens) = three_neighbors();
    let _taken = UdpSocket::bind(("127.0.0.1", listens[1])).expect("socket");
    let ended = program::Program::run(&dir.join("node.toml")).end();
    assert_eq!(ended.code, Some(1), "{}", ended.said);
    let start = format!(
        "mx-node : lien 2 : écoute sur 127.0.0.1:{} impossible : adresse déjà employée ; \
         vérifier `listen` du lien 2 (`[[link]]`)",
        listens[1]
    );
    assert!(ended.said.starts_with(&start), "{}", ended.said);
}
