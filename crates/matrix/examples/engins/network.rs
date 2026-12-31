//! Clés, registre et liens chiffrés de la flotte : deux engins et un poste.

use std::cell::Cell;
use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use matrix::mx_core::{
    EntityName, EntityPrefix, Hlc, Millis, NodeId, Operation, Priority, VerifiedOp,
};
use matrix::mx_crypto::{open, seal, Ed25519Signer};
use matrix::mx_registry::{self, Registry};
use matrix::ports::{Destination, Frame, ReleasedBytes, Signer as _, Transport, TransportError};
use mx_crypto_link::{Entropy, EntropyError, KeyId, LinkBudget, LinkPeers, Psk, XChaChaPskLink};
use mx_transport_udp::DEFAULT_PAYLOAD;

pub(crate) type AppResult<T> = Result<T, Box<dyn Error>>;

pub(crate) const THEATRE: &str = "t1";
/// Le plus grand contenu émis, un segment de trace de 5 s (808 octets), y tient ; et le budget
/// reste sous la charge UDP d'un lien sans MTU déclaré, surcoût du chiffrement retiré.
pub(crate) const FRAME_BYTES: usize = 1_100;

/// L'aléa du système. Il faut `/dev/urandom` : Linux, comme tout Unix.
#[derive(Debug)]
pub(crate) struct Urandom;

impl Entropy for Urandom {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        File::open("/dev/urandom")
            .and_then(|mut file| file.read_exact(dest))
            .map_err(|_| EntropyError)
    }
}

/// `N` octets tirés de l'aléa du système.
pub(crate) fn random<const N: usize>() -> AppResult<[u8; N]> {
    let mut bytes = [0; N];
    Urandom.fill(&mut bytes).map_err(|_| "aléa indisponible")?;
    Ok(bytes)
}

/// Un nœud : sa clé (fichier de 32 octets, comme en production) et son journal.
#[derive(Debug, Clone)]
pub(crate) struct Identity {
    pub(crate) name: &'static str,
    pub(crate) id: NodeId,
    pub(crate) key: PathBuf,
    pub(crate) journal: PathBuf,
}

/// Ce que la mise en service distribue : les identités, le registre et une clé par lien.
#[derive(Clone)]
pub(crate) struct Fleet {
    pub(crate) vehicles: [Identity; 2],
    pub(crate) station: Identity,
    pub(crate) registry: Registry,
    link_keys: [[u8; 32]; 2],
}

/// Les clés de lien sont des secrets : un affichage ne les montre pas.
impl fmt::Debug for Fleet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fleet")
            .field("vehicles", &self.vehicles)
            .field("station", &self.station)
            .field("registry", &self.registry)
            .finish_non_exhaustive()
    }
}

impl Fleet {
    /// Tire les clés, et écrit dans `dir` la seule clé d'identité de chaque nœud ; son journal y
    /// est créé à son assemblage. Les clés de lien et le registre restent en mémoire : la
    /// démonstration et le banc relancent un nœud dans le même processus. Un vrai nœud qui
    /// redémarre doit les garder aussi : la clé de chacun de ses liens, le théâtre, les clés
    /// publiques d'administration, et les enrôlements et octrois signés. La clé privée
    /// d'administration signe le registre puis est jetée : aucun nœud ne la détient.
    pub(crate) fn provision(dir: &Path, now_ms: u64) -> AppResult<Self> {
        let admin = Ed25519Signer::from_seed(random()?);
        let mut registry = Registry::new(THEATRE, [admin.public_key()])?;
        let everything: EntityPrefix = "".parse()?;
        let date = Hlc::from_raw(now_ms << 16);
        let mut identity = |name: &'static str| -> AppResult<Identity> {
            let seed = random()?;
            let key = dir.join(format!("{name}.key"));
            write_private(&key, &seed)?;
            let public = Ed25519Signer::from_seed(seed).public_key();
            for payload in [
                mx_registry::enrolment(THEATRE, &public)?,
                mx_registry::acl_grant(THEATRE, &public, &everything)?,
            ] {
                registry.admit(&sign(payload, &admin, date)?)?;
            }
            Ok(Identity {
                name,
                id: NodeId(public.0),
                key,
                journal: dir.join(format!("{name}.redb")),
            })
        };
        let vehicles = [identity("a")?, identity("b")?];
        let station = identity("poste")?;
        Ok(Self {
            vehicles,
            station,
            registry,
            link_keys: [random()?, random()?],
        })
    }

    /// Le lien chiffré entre l'engin `vehicle` (0 ou 1) et le poste, vu de `local`.
    pub(crate) fn encrypt<T: Transport>(
        &self,
        vehicle: usize,
        local: NodeId,
        neighbor: NodeId,
        raw: T,
    ) -> AppResult<XChaChaPskLink<T>> {
        let key = self.link_keys.get(vehicle).ok_or("engin inconnu")?;
        Ok(XChaChaPskLink::open(
            raw,
            LinkPeers { local, neighbor },
            KeyId::try_from(1)?,
            &Psk::new(*key),
            LinkBudget(DEFAULT_PAYLOAD),
            &mut Urandom,
        )?)
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> AppResult<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(path)?, bytes)?;
    Ok(())
}

fn sign(
    (entity, payload): (EntityName, Vec<u8>),
    admin: &Ed25519Signer,
    date: Hlc,
) -> AppResult<VerifiedOp> {
    let op = Operation::new(
        entity,
        Vec::new(),
        date,
        admin.public_key(),
        Priority::Flash,
        payload,
    )?;
    Ok(open(seal(&op, admin)?)?)
}

/// Les liens d'un nœud, un par voisin : `matrix::Node` ne prend qu'un `Transport`.
#[derive(Debug)]
pub(crate) struct Links<T> {
    links: Vec<(NodeId, T)>,
    turn: usize,
}

impl<T> Links<T> {
    pub(crate) fn new(links: Vec<(NodeId, T)>) -> Self {
        Self { links, turn: 0 }
    }

    pub(crate) fn neighbors(&self) -> Vec<NodeId> {
        self.links.iter().map(|(id, _)| *id).collect()
    }
}

impl<T: Transport> Transport for Links<T> {
    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        self.links
            .iter_mut()
            .find_map(|(_, link)| link.poll_released(now))
    }

    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.links
            .iter_mut()
            .find(|(id, _)| *to == Destination::Peer(*id))
            .ok_or(TransportError::Unreachable)?
            .1
            .send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        for _ in 0..self.links.len() {
            self.turn = (self.turn + 1) % self.links.len();
            if let Some(received) = self.links.get_mut(self.turn)?.1.poll_recv() {
                return Some(received);
            }
        }
        None
    }
}

/// Une coupure provoquée par l'essai : tant qu'elle dure, rien ne part et rien n'arrive. Les
/// trames avalées sont annoncées comme écoulées, sinon un crédit de lien ne reviendrait pas.
#[derive(Debug)]
pub(crate) struct Cuttable<T> {
    pub(crate) link: T,
    pub(crate) cut: Rc<Cell<bool>>,
    swallowed: Option<(NodeId, ReleasedBytes)>,
}

impl<T> Cuttable<T> {
    pub(crate) fn new(link: T, cut: Rc<Cell<bool>>) -> Self {
        Self {
            link,
            cut,
            swallowed: None,
        }
    }
}

impl<T: Transport> Transport for Cuttable<T> {
    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        self.swallowed
            .take()
            .or_else(|| self.link.poll_released(now))
    }

    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        if self.cut.get() {
            if let Destination::Peer(peer) = to {
                let before = self.swallowed.map_or(0, |(_, bytes)| bytes.0);
                let bytes = ReleasedBytes(before.saturating_add(frame.bytes.len()));
                self.swallowed = Some((*peer, bytes));
            }
            return Ok(());
        }
        self.link.send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        while let Some(received) = self.link.poll_recv() {
            if !self.cut.get() {
                return Some(received);
            }
        }
        None
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    /// Lien qui accepte tout et annonce ce que l'essai lui donne.
    #[derive(Default)]
    struct Announcing(VecDeque<(NodeId, ReleasedBytes)>);

    impl Transport for Announcing {
        fn poll_released(&mut self, _now: Millis) -> Option<(NodeId, ReleasedBytes)> {
            self.0.pop_front()
        }

        fn send(&mut self, _to: &Destination, _frame: Frame) -> Result<(), TransportError> {
            Ok(())
        }

        fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
            None
        }
    }

    fn announced(link: &mut impl Transport) -> Vec<(NodeId, usize)> {
        std::iter::from_fn(|| link.poll_released(Millis(0)))
            .map(|(peer, bytes)| (peer, bytes.0))
            .collect()
    }

    #[test]
    fn each_link_announces_until_none_is_left() {
        let (a, b) = (NodeId([1; 32]), NodeId([2; 32]));
        let link = |peer, bytes| Announcing(VecDeque::from([(peer, ReleasedBytes(bytes))]));
        let mut links = Links::new(vec![(a, link(a, 3)), (b, link(b, 5))]);
        assert_eq!(announced(&mut links), [(a, 3), (b, 5)]);
    }

    #[test]
    fn a_cut_link_announces_what_it_swallows() -> AppResult<()> {
        let peer = NodeId([1; 32]);
        let cut = Rc::new(Cell::new(true));
        let inner = Announcing(VecDeque::from([(peer, ReleasedBytes(7))]));
        let mut link = Cuttable::new(inner, Rc::clone(&cut));
        for len in [100, 20] {
            let frame = Frame {
                bytes: vec![0; len],
            };
            link.send(&Destination::Peer(peer), frame)?;
        }
        assert_eq!(announced(&mut link), [(peer, 120), (peer, 7)]);
        assert_eq!(announced(&mut link), []);
        Ok(())
    }

    #[test]
    fn printing_the_fleet_shows_no_link_key() -> AppResult<()> {
        let dir = std::env::temp_dir().join(format!("mx-engins-{}-debug", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let fleet = Fleet::provision(&dir, 1_800_000_000_000);
        let _ = std::fs::remove_dir_all(&dir);
        let fleet = fleet?;
        let printed = format!("{fleet:?}");
        for key in fleet.link_keys {
            assert!(!printed.contains(&format!("{key:?}")), "{printed}");
        }
        Ok(())
    }
}
