use std::collections::HashSet;
use std::fs::{self, File};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::*;
use crate::epoch::{Disk, SystemDisk};

const STEPS: [&str; 4] = ["write", "sync", "rename", "syncdir"];

/// Dossier d'un essai créé par la commande, supprimé avec la valeur, et la configuration de `a`.
struct Node {
    essai: PathBuf,
    config: Config,
}

impl Node {
    fn new(external: bool) -> Self {
        static DIRS: AtomicUsize = AtomicUsize::new(0);
        let essai = std::env::temp_dir().join(format!(
            "mx-node-links-{}-{}",
            std::process::id(),
            DIRS.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&essai);
        // Octets qui se suivent : une clé aux octets tous égaux est refusée.
        let mut seeds = [0xa0_u8, 0xb0, 0xc0, 0xd0].into_iter().map(|first| {
            std::array::from_fn(|rank| first.wrapping_add(u8::try_from(rank).expect("rang")))
        });
        crate::create(&essai, "t1", "c1", || {
            seeds.next().ok_or_else(|| io::Error::other("épuisé"))
        })
        .expect("création");
        let file = essai.join("a").join("node.toml");
        if external {
            let text = fs::read_to_string(&file).expect("configuration");
            let from = "mode = \"aead_psk\"\nkey_file = \"link.key\"\nkey_id = 0\n\
                        epoch_file = \"link.epoch\"\n";
            assert!(text.contains(from));
            let to = "mode = \"external\"\nreason = \"VPN\"\n";
            fs::write(&file, text.replace(from, to)).expect("écriture");
        }
        let config = Config::from_file(file).expect("configuration");
        Self { essai, config }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.essai.join("a").join(name)
    }

    fn epoch_file(&self) -> PathBuf {
        self.file("link.epoch")
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        // Un échec ici ne doit pas masquer celui du test.
        let _ = fs::remove_dir_all(&self.essai);
    }
}

/// Quatre voisins, chacun avec la socket qui reçoit ce qui lui est envoyé.
struct Neighbors {
    addresses: Vec<Addresses>,
    sockets: Vec<UdpSocket>,
}

impl Neighbors {
    fn new() -> Self {
        let sockets: Vec<_> = (0..4)
            .map(|_| UdpSocket::bind("127.0.0.1:0").expect("socket"))
            .collect();
        let addresses = sockets
            .iter()
            .zip(11_u8..)
            .map(|(socket, id)| {
                socket
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .expect("délai");
                Addresses {
                    neighbor: NodeId([id; 32]),
                    listen: SocketAddr::from(([127, 0, 0, 1], 0)),
                    remote: socket.local_addr().expect("adresse"),
                }
            })
            .collect();
        Self { addresses, sockets }
    }

    /// Les sockets d'écoute, liées à mesure qu'elles sont demandées.
    fn listening(&self) -> impl Iterator<Item = io::Result<UdpSocket>> + '_ {
        self.addresses.iter().map(|it| UdpSocket::bind(it.listen))
    }

    fn open(&self, node: &Node) -> Result<Link, LinkError> {
        node.config
            .open_all(&self.addresses, self.listening(), &mut io::sink())
    }

    /// Émet une trame par lien et rend les positions (époque, compteur) reçues.
    fn emit(&self, link: &mut Link) -> Vec<[u8; 8]> {
        self.addresses
            .iter()
            .zip(&self.sockets)
            .map(|(address, socket)| {
                let to = Destination::Peer(address.neighbor);
                link.send(&to, Frame { bytes: vec![7] }).expect("envoi");
                let mut frame = [0; 64];
                let length = socket.recv(&mut frame).expect("trame");
                assert_eq!(length, 26);
                *frame[1..].first_chunk().expect("position")
            })
            .collect()
    }

    /// Ouvre les liens, émet sur chacun, les détruit.
    fn emit_once(&self, node: &Node) -> Vec<[u8; 8]> {
        self.emit(&mut self.open(node).expect("liens"))
    }

    fn received_nothing(&self) -> bool {
        self.sockets.iter().all(|socket| {
            socket.set_nonblocking(true).expect("mode");
            let nothing = socket.recv(&mut [0; 64]).is_err();
            socket.set_nonblocking(false).expect("mode");
            nothing
        })
    }
}

fn epoch_of(position: &[u8; 8]) -> u32 {
    let [a, b, c, d, ..] = *position;
    u32::from_be_bytes([a, b, c, d])
}

fn all_distinct(positions: &[[u8; 8]]) -> bool {
    positions.iter().collect::<HashSet<_>>().len() == positions.len()
}

#[test]
fn links_open_together_never_share_an_epoch_and_counter() {
    let (node, neighbors) = (Node::new(false), Neighbors::new());
    let positions = neighbors.emit_once(&node);
    assert_eq!(positions.len(), 4);
    assert!(all_distinct(&positions), "{positions:?}");
}

#[test]
fn no_epoch_and_counter_comes_back_when_the_links_are_reopened() {
    let (node, neighbors) = (Node::new(false), Neighbors::new());
    let mut positions = neighbors.emit_once(&node);
    positions.extend(neighbors.emit_once(&node));
    fs::write(node.file("journal.redb"), b"journal").expect("journal");
    positions.extend(neighbors.emit_once(&node));
    assert_eq!(positions.len(), 12);
    assert!(all_distinct(&positions), "{positions:?}");
}

/// Le vrai disque, dont l'étape `step` échoue à sa troisième fois.
#[derive(Debug)]
struct ThirdFails {
    step: &'static str,
    seen: usize,
}

impl ThirdFails {
    fn step(&mut self, name: &'static str) -> io::Result<()> {
        if name == self.step {
            self.seen += 1;
            if self.seen == 3 {
                return Err(io::ErrorKind::StorageFull.into());
            }
        }
        Ok(())
    }
}

impl Disk for ThirdFails {
    fn write(&mut self, path: &Path, content: &[u8], mode: u32) -> io::Result<File> {
        self.step("write")?;
        SystemDisk.write(path, content, mode)
    }

    fn sync(&mut self, file: &File) -> io::Result<()> {
        self.step("sync")?;
        SystemDisk.sync(file)
    }

    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        self.step("rename")?;
        SystemDisk.rename(from, to)
    }

    fn sync_parent(&mut self, path: &Path) -> io::Result<()> {
        self.step("syncdir")?;
        SystemDisk.sync_parent(path)
    }
}

/// Prend les époques sur un disque dont `step` échoue pour le troisième lien, et vérifie
/// qu'aucun lien n'est rendu et que rien n'est émis.
fn refuse_the_third_epoch(node: &Node, neighbors: &Neighbors, step: &'static str) {
    let Mode::AeadPsk {
        psk,
        key_id,
        epoch_file,
    } = &node.config.mode
    else {
        panic!("mode");
    };
    let bound = bind(&neighbors.addresses, neighbors.listening()).expect("sockets");
    let journal_exists = node.file("journal.redb").exists();
    let mut epochs = FileEpochStore::open(epoch_file, journal_exists)
        .expect("magasin")
        .with_disk(ThirdFails { step, seen: 0 });
    let local = NodeId(node.config.public_key().0);
    let refused = encrypted(&mut epochs, bound, local, *key_id, psk).map(drop);
    let not_written = EpochFileError::NotWritten {
        path: epoch_file.clone(),
        cause: crate::Cause(io::ErrorKind::StorageFull),
    };
    assert_eq!(refused, Err(LinkError::Epoch(not_written)), "{step}");
    assert!(neighbors.received_nothing(), "{step}");
}

#[test]
fn a_first_start_that_fails_between_two_links_only_gives_later_epochs() {
    for step in STEPS {
        let (node, neighbors) = (Node::new(false), Neighbors::new());
        // Les époques 0 et 1 sont prises avant la panne.
        refuse_the_third_epoch(&node, &neighbors, step);
        assert!(!node.file("journal.redb").exists());
        let positions = neighbors.emit_once(&node);
        assert!(
            positions.iter().all(|it| epoch_of(it) > 1),
            "{step} : {positions:?}"
        );
    }
}

#[test]
fn an_epoch_that_cannot_be_written_for_one_link_opens_none() {
    for step in STEPS {
        let (node, neighbors) = (Node::new(false), Neighbors::new());
        let before = neighbors.emit_once(&node);
        let highest = before.iter().map(epoch_of).max().expect("époque");
        fs::write(node.file("journal.redb"), b"journal").expect("journal");
        refuse_the_third_epoch(&node, &neighbors, step);
        let after = neighbors.emit_once(&node);
        // Deux époques ont été prises puis perdues avec la panne.
        assert!(
            after.iter().all(|it| epoch_of(it) > highest + 2),
            "{step} : {after:?}"
        );
    }
}

#[test]
fn a_taken_socket_takes_no_epoch_and_leaves_the_file_free() {
    for already_started in [false, true] {
        let (node, mut neighbors) = (Node::new(false), Neighbors::new());
        if already_started {
            neighbors.emit_once(&node);
        }
        let before = fs::read(node.epoch_file()).ok();
        assert_eq!(before.is_some(), already_started);
        let taken = UdpSocket::bind("127.0.0.1:0").expect("socket");
        neighbors.addresses[2].listen = taken.local_addr().expect("adresse");
        let refused = neighbors.open(&node).map(drop);
        let expected = LinkError::Socket {
            link: Some(LinkRank(3)),
            listen: neighbors.addresses[2].listen,
            cause: io::ErrorKind::AddrInUse,
        };
        assert_eq!(refused, Err(expected));
        assert_eq!(fs::read(node.epoch_file()).ok(), before);
        drop(taken);
        // Un port neuf : un test en parallèle peut avoir pris celui qui vient d'être rendu.
        neighbors.addresses[2].listen.set_port(0);
        neighbors.open(&node).expect("liens");
    }
}

#[test]
fn the_links_hold_the_epoch_file_until_they_are_dropped() {
    let (node, neighbors) = (Node::new(false), Neighbors::new());
    let first = neighbors.open(&node).expect("liens");
    let locked = EpochFileError::Locked {
        path: node.epoch_file(),
    };
    let refused = neighbors.open(&node).map(drop);
    assert_eq!(refused, Err(LinkError::Epoch(locked.clone())));
    assert_eq!(node.config.reset_epoch(), Err(locked));
    drop(first);
    neighbors.open(&node).expect("liens");
}

#[test]
fn several_external_links_warn_once() {
    let (node, neighbors) = (Node::new(true), Neighbors::new());
    let mut warnings = Vec::new();
    let mut link = node
        .config
        .open_all(&neighbors.addresses, neighbors.listening(), &mut warnings)
        .expect("liens");
    for (address, socket) in neighbors.addresses.iter().zip(&neighbors.sockets) {
        let to = Destination::Peer(address.neighbor);
        link.send(&to, Frame { bytes: vec![7] }).expect("envoi");
        let mut frame = [0; 64];
        let length = socket.recv(&mut frame).expect("trame");
        assert_eq!(frame.get(..length), Some(&[7][..]));
    }
    let warnings = String::from_utf8(warnings).expect("texte");
    assert_eq!(warnings.lines().count(), 1, "{warnings}");
    assert!(!node.epoch_file().exists());
}

#[test]
fn each_neighbor_has_its_own_counters() {
    let (node, neighbors) = (Node::new(false), Neighbors::new());
    let listening: Vec<_> = neighbors
        .listening()
        .map(|it| it.expect("socket"))
        .collect();
    let listen = listening[1].local_addr().expect("adresse");
    let sockets = listening.into_iter().map(Ok);
    let mut link = node
        .config
        .open_all(&neighbors.addresses, sockets, &mut io::sink())
        .expect("liens");
    // Une trame d'un octet du deuxième voisin : mal formée pour son seul lien.
    neighbors.sockets[1].send_to(&[0], listen).expect("envoi");
    let second = neighbors.addresses[1].neighbor;
    let malformed = |link: &Link, neighbor| {
        let counters = link.counters(neighbor).expect("voisin");
        counters.encrypted.expect("chiffré").malformed
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while malformed(&link, second) == 0 {
        assert!(link.poll_recv().is_none());
        assert!(Instant::now() < deadline, "rien reçu");
    }
    for (rank, address) in neighbors.addresses.iter().enumerate() {
        let expected = u64::from(rank == 1);
        assert_eq!(malformed(&link, address.neighbor), expected, "{rank}");
    }
    assert_eq!(link.counters(NodeId([99; 32])), None);
}

#[cfg(target_os = "linux")]
#[test]
fn the_status_reads_the_counters_of_every_link() {
    let (node, neighbors) = (Node::new(false), Neighbors::new());
    let link = neighbors.open(&node).expect("liens");
    let read: Vec<_> = crate::status::Counted::each_counters(&link)
        .map(|(neighbor, _)| neighbor)
        .collect();
    let declared: Vec<_> = neighbors.addresses.iter().map(|it| it.neighbor).collect();
    assert_eq!(read, declared);
}

/// Ouvre les quatre liens sur `count` sockets : refus attendu, sans époque prise.
fn refused_with_sockets(count: usize) {
    let (node, neighbors) = (Node::new(false), Neighbors::new());
    let sockets = (0..count).map(|_| UdpSocket::bind("127.0.0.1:0"));
    let opened = node
        .config
        .open_all(&neighbors.addresses, sockets, &mut io::sink())
        .map(drop);
    assert_eq!(opened, Err(LinkError::SocketPerNeighbor), "{count}");
    assert!(!node.epoch_file().exists(), "{count}");
}

#[test]
fn a_neighbor_without_a_socket_is_refused() {
    refused_with_sockets(3);
}

#[test]
fn a_socket_without_a_neighbor_is_refused() {
    refused_with_sockets(5);
}

#[test]
fn the_budget_of_the_links_is_the_smallest_one() {
    let neighbors = Neighbors::new();
    let bound = bind(&neighbors.addresses[..3], neighbors.listening().take(3)).expect("sockets");
    let reason = mx_crypto_link::Reason::parse("VPN").expect("raison");
    let links = bound
        .into_iter()
        .zip([900, 700, 800])
        .map(|((neighbor, udp, _), budget)| {
            let link = ExternalLink::new(udp, reason.clone(), LinkBudget(budget)).expect("lien");
            (neighbor, Kind::External(Box::new(link), false))
        })
        .collect();
    let link = Link {
        links: Group::new(links),
        _epochs: None,
    };
    assert_eq!(link.budget(), LinkBudget(700));
}

/// Chaque voisin reçoit une trame du budget entier, et aucune plus grande ne part.
#[test]
fn every_neighbor_gets_frames_as_large_as_the_budget() {
    let (node, neighbors) = (Node::new(false), Neighbors::new());
    let mut link = neighbors.open(&node).expect("liens");
    assert_eq!(link.budget(), LinkBudget(1_207));
    for (address, socket) in neighbors.addresses.iter().zip(&neighbors.sockets) {
        let to = Destination::Peer(address.neighbor);
        let full = Frame {
            bytes: vec![7; 1_207],
        };
        link.send(&to, full).expect("envoi");
        assert_eq!(socket.recv(&mut [0; 2_048]).expect("trame"), 1_232);
        let over = Frame {
            bytes: vec![7; 1_208],
        };
        assert!(link.send(&to, over).is_err());
    }
    assert!(neighbors.received_nothing());
}

/// Annonce des octets écoulés par les liens du nœud.
mod announcements {
    use std::num::NonZeroU64;

    use mx_crypto_link::{Epoch, EpochError, EpochStore, Reason};
    use mx_transport_udp::BitsPerSecond;

    use super::super::*;

    const A: NodeId = NodeId([1; 32]);
    const B: NodeId = NodeId([2; 32]);

    struct First;

    impl EpochStore for First {
        fn next_epoch(&mut self) -> Result<Epoch, EpochError> {
            Ok(Epoch(1))
        }
    }

    /// Lien UDP à débit déclaré vers `neighbor`, qui n'a pas besoin d'écouter.
    fn udp(neighbor: NodeId) -> Udp {
        let socket = UdpSocket::bind("127.0.0.1:0").expect("socket");
        let remote: SocketAddr = "127.0.0.1:9".parse().expect("adresse");
        let udp = UdpTransport::from_socket(socket, remote, neighbor).expect("lien");
        let rate = NonZeroU64::new(8_000_000).expect("débit");
        Udp::new(udp.with_rate(BitsPerSecond(rate)))
    }

    #[test]
    fn every_kind_of_link_announces_what_its_rate_drained() {
        let budget = LinkBudget(1_232);
        let peers = LinkPeers {
            local: A,
            neighbor: B,
        };
        let key = KeyId::try_from(1).expect("clé");
        let encrypted =
            AeadPskLink::open(udp(B), peers, key, &Psk::new([3; 32]), budget, &mut First)
                .expect("chiffré");
        let reason = Reason::parse("essai").expect("raison");
        let external = ExternalLink::new(udp(A), reason, budget).expect("external");
        let mut link = Link {
            links: Group::new(vec![
                (B, Kind::Encrypted(Box::new(encrypted), false)),
                (A, Kind::External(Box::new(external), false)),
            ]),
            _epochs: None,
        };
        for peer in [A, B] {
            let frame = Frame {
                bytes: vec![0; 100],
            };
            link.send(&Destination::Peer(peer), frame).expect("émise");
        }
        assert_eq!(link.poll_released(Millis(0)), None);
        let announced: Vec<_> = std::iter::from_fn(|| link.poll_released(Millis(1_000))).collect();
        assert_eq!(
            announced,
            [(B, ReleasedBytes(100)), (A, ReleasedBytes(100))]
        );
    }
}

#[test]
fn a_link_without_a_session_is_up_for_its_neighbors_and_closing_it_does_nothing() {
    for external in [false, true] {
        let (node, neighbors) = (Node::new(external), Neighbors::new());
        let mut link = neighbors.open(&node).expect("liens");
        let neighbor = neighbors.addresses[0].neighbor;
        assert!(!link.is_up(&NodeId([9; 32])));
        link.close(&neighbor);
        assert!(link.is_up(&neighbor));
        assert_eq!(link.poll(Millis(0)), Ok(()));
        assert_eq!(link.poll_event(), None);
        assert!(!link.more_to_read());
        link.reopen(&neighbor);
        let to = Destination::Peer(neighbor);
        assert_eq!(
            link.send(&to, Frame { bytes: vec![7] }),
            Ok(()),
            "{external}"
        );
    }
}

/// Lien du nœud et son premier voisin, qui chiffre comme lui hors `external`.
struct Facing {
    link: Link,
    node: SocketAddr,
    neighbor: NodeId,
    socket: UdpSocket,
    sealed: Option<AeadPskLink<Udp>>,
    _node: Node,
    neighbors: Neighbors,
}

impl Facing {
    fn new(external: bool) -> Self {
        let (node, neighbors) = (Node::new(external), Neighbors::new());
        let mut link = neighbors.open(&node).expect("liens");
        let neighbor = neighbors.addresses[0].neighbor;
        let socket = neighbors.sockets[0].try_clone().expect("socket");
        let hello = Frame { bytes: vec![0] };
        link.send(&Destination::Peer(neighbor), hello)
            .expect("envoi");
        let (_, address) = socket.recv_from(&mut [0; 64]).expect("adresse");
        let sealed = match &node.config.mode {
            Mode::AeadPsk { psk, key_id, .. } => {
                let local = NodeId(node.config.public_key().0);
                let udp = socket.try_clone().expect("socket");
                let udp = UdpTransport::from_socket(udp, address, local).expect("lien");
                let peers = LinkPeers {
                    local: neighbor,
                    neighbor: local,
                };
                let budget = LinkBudget(1_232);
                let sealed =
                    AeadPskLink::open(Udp::new(udp), peers, *key_id, psk, budget, &mut Late);
                Some(sealed.expect("chiffré"))
            }
            Mode::External { .. } | Mode::Noise { .. } => None,
        };
        Self {
            link,
            node: address,
            neighbor,
            socket,
            sealed,
            _node: node,
            neighbors,
        }
    }

    /// 64 datagrammes que le lien écarte, venus du voisin ou d'un étranger, puis sa trame.
    fn flood(&mut self, from_neighbor: bool) {
        let stranger = UdpSocket::bind("127.0.0.1:0").expect("socket");
        let from = if from_neighbor {
            &self.socket
        } else {
            &stranger
        };
        for _ in 0..64 {
            from.send_to(&[0], self.node).expect("datagramme");
        }
        match &mut self.sealed {
            Some(link) => {
                let to = Destination::Peer(NodeId(self._node.config.public_key().0));
                link.send(&to, Frame { bytes: vec![9] }).expect("envoi");
            }
            None => {
                self.socket.send_to(&[9], self.node).expect("envoi");
            }
        }
    }

    /// La lecture s'arrête à la borne, le dit, puis rend la trame.
    fn read_past_the_bound(&mut self) {
        assert_eq!(self.link.poll_recv(), None);
        assert!(self.link.more_to_read(), "arrêtée à la borne");
        let expected = (self.neighbor, Frame { bytes: vec![9] });
        assert_eq!(self.link.poll_recv(), Some(expected));
        assert!(!self.link.more_to_read());
    }
}

struct Late;

impl mx_crypto_link::EpochStore for Late {
    fn next_epoch(&mut self) -> Result<mx_crypto_link::Epoch, mx_crypto_link::EpochError> {
        Ok(mx_crypto_link::Epoch(1))
    }
}

#[test]
fn a_read_stopped_by_datagrams_from_a_stranger_says_there_is_more() {
    for external in [false, true] {
        let mut facing = Facing::new(external);
        facing.flood(false);
        facing.read_past_the_bound();
    }
}

#[test]
fn a_read_stopped_by_refused_frames_of_the_neighbor_says_there_is_more() {
    let mut facing = Facing::new(false);
    facing.flood(true);
    facing.read_past_the_bound();
}

/// Sans session, `poll` n'est jamais appelé : la borne par `poll` ne retient rien.
#[test]
fn a_link_that_is_never_polled_keeps_being_read_past_the_bound() {
    let mut facing = Facing::new(true);
    for _ in 0..6 {
        facing.flood(false);
        facing.read_past_the_bound();
    }
}

#[test]
fn a_neighbor_held_until_the_next_poll_is_then_read_and_the_others_are_not_held() {
    let mut facing = Facing::new(true);
    facing.link.poll(Millis(0)).expect("poll");
    for _ in 0..3 {
        facing.flood(false);
        facing.read_past_the_bound();
    }
    // Quatrième borne depuis `poll` : la trame du voisin attend, un autre voisin est lu.
    facing.flood(false);
    assert_eq!(facing.link.poll_recv(), None);
    assert!(facing.link.more_to_read());
    let other = &facing.neighbors.sockets[1];
    let to = Destination::Peer(facing.neighbors.addresses[1].neighbor);
    facing
        .link
        .send(&to, Frame { bytes: vec![0] })
        .expect("envoi");
    let (_, address) = other.recv_from(&mut [0; 64]).expect("adresse");
    other.send_to(&[8], address).expect("envoi");
    let expected = (
        facing.neighbors.addresses[1].neighbor,
        Frame { bytes: vec![8] },
    );
    assert_eq!(facing.link.poll_recv(), Some(expected));
    assert_eq!(facing.link.poll_recv(), None, "retenu");
    facing.link.poll(Millis(1)).expect("poll");
    let expected = (facing.neighbor, Frame { bytes: vec![9] });
    assert_eq!(facing.link.poll_recv(), Some(expected));
}

/// `noise` tire son aléa de `/dev/urandom`.
#[cfg(unix)]
mod noise {
    use super::*;

    /// Les configurations en `noise` de `a` et de `b`, chacune avec une socket liée, et `a` avec les
    /// voisins `b` puis `silent`, une socket que rien ne lit.
    struct Noise {
        node: Node,
        a: Config,
        b: Config,
        sockets: [UdpSocket; 2],
        silent: UdpSocket,
    }

    const SILENT: NodeId = NodeId([9; 32]);

    impl Noise {
        fn new() -> Self {
            let node = Node::new(false);
            let load = |name: &str| {
                let file = node.essai.join(name).join("node.toml");
                let text = fs::read_to_string(&file).expect("configuration");
                let from = "mode = \"aead_psk\"\nkey_file = \"link.key\"\nkey_id = 0\n\
                            epoch_file = \"link.epoch\"\n";
                assert!(text.contains(from));
                fs::write(&file, text.replace(from, "mode = \"noise\"\n")).expect("écriture");
                Config::from_file(file).expect("configuration")
            };
            let (a, b) = (load("a"), load("b"));
            let bound = || UdpSocket::bind("127.0.0.1:0").expect("socket");
            Self {
                node,
                a,
                b,
                sockets: [bound(), bound()],
                silent: bound(),
            }
        }

        fn id(config: &Config) -> NodeId {
            NodeId(config.public_key().0)
        }

        fn to(socket: &UdpSocket, neighbor: NodeId) -> Addresses {
            Addresses {
                neighbor,
                listen: SocketAddr::from(([127, 0, 0, 1], 0)),
                remote: socket.local_addr().expect("adresse"),
            }
        }

        /// Les liens de `a`, vers `b` et `SILENT`.
        fn open_a(&self, random: Random) -> Link {
            let neighbors = [
                Self::to(&self.sockets[1], Self::id(&self.b)),
                Self::to(&self.silent, SILENT),
            ];
            let sockets = [self.sockets[0].try_clone(), UdpSocket::bind("127.0.0.1:0")];
            self.a
                .open_all_with(&neighbors, sockets, &mut Vec::new(), random)
                .expect("liens de a")
        }

        fn open_b(&self) -> Link {
            let neighbors = [Self::to(&self.sockets[0], Self::id(&self.a))];
            self.b
                .open_all(&neighbors, [self.sockets[1].try_clone()], &mut Vec::new())
                .expect("liens de b")
        }
    }

    type Turned = (Vec<(NodeId, Frame)>, Vec<(NodeId, LinkChange)>);

    /// Mène `link` d'un tour à l'heure `now` : lecture, sessions. Rend les trames et les événements.
    fn turn(link: &mut Link, now: u64) -> Turned {
        let (mut frames, mut events) = (Vec::new(), Vec::new());
        for _ in 0..200 {
            match link.poll_recv() {
                Some(received) => frames.push(received),
                None => match link.poll_event() {
                    Some(event) => events.push(event),
                    None if link.more_to_read() => {}
                    None => break,
                },
            }
            while let Some(event) = link.poll_event() {
                events.push(event);
            }
        }
        link.poll(Millis(now)).expect("sessions");
        (frames, events)
    }

    /// Fait tourner les deux bouts jusqu'à ce que `a` ait un événement de `b` et que `b` le tienne
    /// ouvert. Rend les événements de `a`.
    fn opened(a: &mut Link, b: &mut Link, peers: [NodeId; 2]) -> Vec<LinkChange> {
        let mut said = Vec::new();
        for now in (1..).map(|round| round * 100).take(100) {
            said.extend(turn(a, now).1.into_iter().map(|(_, change)| change));
            turn(b, now);
            if !said.is_empty() && a.is_up(&peers[1]) && b.is_up(&peers[0]) {
                // La confirmation encore en route.
                turn(b, now + 1);
                turn(a, now + 1);
                return said;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("session non ouverte : {said:?}");
    }

    fn received(link: &mut Link, now: u64) -> Vec<Frame> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let frames = turn(link, now).0;
            if !frames.is_empty() {
                return frames.into_iter().map(|(_, frame)| frame).collect();
            }
            assert!(Instant::now() < deadline, "rien reçu");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_noise_link_opens_closes_and_reopens_its_session() {
        let noise = Noise::new();
        let peers = [Noise::id(&noise.a), Noise::id(&noise.b)];
        let (mut a, mut b) = (noise.open_a(Random::SYSTEM), noise.open_b());
        assert!(!a.is_up(&peers[1]));
        assert_eq!(opened(&mut a, &mut b, peers), [LinkChange::Opened]);
        let frame = Frame { bytes: vec![7; 3] };
        a.send(&Destination::Peer(peers[1]), frame.clone())
            .expect("envoi");
        assert_eq!(received(&mut b, 100_000), std::slice::from_ref(&frame));

        a.close(&peers[1]);
        assert!(!a.is_up(&peers[1]));
        assert_eq!(
            a.send(&Destination::Peer(peers[1]), frame.clone()),
            Err(TransportError::Unreachable)
        );
        a.reopen(&peers[1]);
        // `b` tient encore sa session : la demande neuve de `a` la remplace.
        assert_eq!(opened(&mut a, &mut b, peers), [LinkChange::Opened]);
        a.send(&Destination::Peer(peers[1]), frame.clone())
            .expect("envoi");
        assert_eq!(received(&mut b, 200_000), [frame]);
    }

    #[test]
    fn a_closed_noise_link_with_datagrams_waiting_leaves_the_other_whole() {
        let noise = Noise::new();
        let peers = [Noise::id(&noise.a), Noise::id(&noise.b)];
        let (mut a, mut b) = (noise.open_a(Random::SYSTEM), noise.open_b());
        opened(&mut a, &mut b, peers);
        let silent = a
            .links
            .links()
            .find_map(|(id, link)| match link {
                Kind::Noise(link, _) if id == SILENT => Some(link.inner().udp.local_addr()),
                _ => None,
            })
            .expect("lien")
            .expect("adresse");
        a.close(&SILENT);
        for round in 0..100_u8 {
            for _ in 0..20 {
                noise.silent.send_to(&[1; 40], silent).expect("envoi");
            }
            let frame = Frame { bytes: vec![round] };
            b.send(&Destination::Peer(peers[0]), frame.clone())
                .expect("envoi");
            assert_eq!(received(&mut a, 100_000), [frame], "{round}");
        }
        turn(&mut a, 100_001);
        assert!(!a.more_to_read());
        let closed = a.counters(SILENT).expect("voisin");
        assert_eq!(closed.encrypted, Some(mx_crypto_link::LinkStats::default()));
    }

    static NO_ENTROPY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    fn switchable(dest: &mut [u8]) -> io::Result<()> {
        if NO_ENTROPY.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::Other.into());
        }
        urandom(dest)
    }

    #[test]
    fn without_entropy_the_sessions_say_so_and_open_once_it_is_back() {
        let noise = Noise::new();
        let peers = [Noise::id(&noise.a), Noise::id(&noise.b)];
        let mut a = noise.open_a(Random(switchable));
        let mut b = noise.open_b();
        NO_ENTROPY.store(true, Ordering::SeqCst);
        for now in [100, 200] {
            assert_eq!(
                a.poll(Millis(now)),
                Err(HandshakeError::Entropy(EntropyError))
            );
        }
        assert!(!a.is_up(&peers[1]));
        NO_ENTROPY.store(false, Ordering::SeqCst);
        assert_eq!(opened(&mut a, &mut b, peers), [LinkChange::Opened]);
    }

    #[test]
    fn without_entropy_at_the_opening_no_link_is_given() {
        let noise = Noise::new();
        let neighbors = [Noise::to(&noise.silent, SILENT)];
        let refused = noise
            .a
            .open_all_with(
                &neighbors,
                [noise.sockets[0].try_clone()],
                &mut Vec::new(),
                Random(|_| Err(io::ErrorKind::Other.into())),
            )
            .expect_err("refus");
        assert_eq!(refused, LinkError::LinkKey(EntropyError));
    }

    /// L'aléa rend ici toujours le même octet, clé de lien comprise : il ne doit se lire nulle part.
    #[test]
    fn neither_the_link_key_nor_the_entropy_shows_in_a_debug_text() {
        let noise = Noise::new();
        let mut a = noise.open_a(Random(|dest| {
            dest.fill(0x5b);
            Ok(())
        }));
        a.poll(Millis(1)).expect("sessions");
        let identity = fs::read(noise.node.file("identity.key")).expect("identité");
        let text = format!("{a:?} {:?}", noise.a);
        for secret in [vec![0x5b_u8; 32], identity] {
            let listed = format!("{secret:?}");
            let hex: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
            for shown in [&listed[1..24], &hex[..16]] {
                assert!(!text.contains(shown), "{shown} : {text}");
            }
        }
    }

    /// L'un des deux suffit : l'UDP arrêté sur des datagrammes d'inconnus, ou le lien `noise` arrêté
    /// après un message de poignée de main.
    #[test]
    fn a_noise_link_says_there_is_more_for_either_of_its_two_bounds() {
        let noise = Noise::new();
        let (mut a, mut b) = (noise.open_a(Random::SYSTEM), noise.open_b());
        a.poll(Millis(1)).expect("sessions");
        b.poll(Millis(1)).expect("sessions");
        assert_eq!(a.poll_recv(), None);
        assert!(a.more_to_read(), "message de poignée de main");

        let mut a = noise.open_a(Random::SYSTEM);
        a.poll(Millis(1)).expect("sessions");
        while a.poll_recv().is_some() || a.more_to_read() {}
        let address = noise.sockets[0].local_addr().expect("adresse");
        let stranger = UdpSocket::bind("127.0.0.1:0").expect("socket");
        for _ in 0..MAX_READS_PER_POLL {
            stranger.send_to(&[0], address).expect("datagramme");
        }
        assert_eq!(a.poll_recv(), None);
        assert!(a.more_to_read(), "datagrammes d'inconnus");
    }

    #[test]
    fn only_noise_makes_the_node_run_sessions() {
        assert!(Noise::new().a.runs_sessions());
        for external in [false, true] {
            assert!(!Node::new(external).config.runs_sessions(), "{external}");
        }
    }
}
