//! Liens vers les voisins : UDP, sous une session `noise`, chiffré par une clé partagée ou protégé
//! ailleurs.

use std::fmt;
use std::io::{self, Write};
use std::net::{SocketAddr, UdpSocket};
use std::path::Path;

use matrix::mx_core::{Millis, NodeId};
use matrix::ports::{Destination, Frame, LinkChange, SessionTransport, Transport, TransportError};
use mx_crypto_link::{
    AeadPskLink, Entropy, EntropyError, ExternalLink, HandshakeError, HandshakeTiming, KeyId,
    LinkBudget, LinkKey, LinkPeers, NoiseIdentity, NoiseLink, OpenError, PacedTransport, Psk,
    ReleasedBytes, MAX_DISCARDS_PER_POLL,
};
use mx_store_redb::{RedbOpenError, RedbStore};
use mx_transport_udp::{UdpTransport, MAX_READS_PER_POLL};

use crate::config::{signer, Mode};
use crate::epoch::{self, EpochFileError, FileEpochStore};
use crate::group::Group;
use crate::settings::Addresses;
use crate::{Config, ConfigError};

/// Compteurs d'un lien depuis son ouverture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LinkCounters {
    /// `None` sur un lien `external`.
    pub encrypted: Option<mx_crypto_link::LinkStats>,
    pub udp: mx_transport_udp::LinkStats,
}

/// Rang d'un lien parmi ceux du nœud, à partir de 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkRank(pub usize);

impl fmt::Display for LinkRank {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// « lien », suivi de son rang quand le nœud en a plusieurs.
pub(crate) fn link_name(rank: Option<LinkRank>) -> String {
    rank.map_or_else(|| "lien".to_owned(), |rank| format!("lien {rank}"))
}

/// Lien non ouvert.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LinkError {
    /// `link` vaut `None` quand le nœud n'a qu'un lien. `listen` est l'adresse configurée :
    /// [`Config::open_link_on`] reçoit une socket déjà liée, qui peut en avoir une autre.
    #[error("{} : socket UDP sur {listen} impossible : {cause}", link_name(*link))]
    Socket {
        link: Option<LinkRank>,
        listen: SocketAddr,
        cause: io::ErrorKind,
    },
    /// Aucune époque n'a été prise.
    #[error("une socket par voisin est attendue : avec plusieurs voisins, employer open_link")]
    SocketPerNeighbor,
    #[error(transparent)]
    Epoch(#[from] EpochFileError),
    #[error(transparent)]
    Open(#[from] OpenError),
    /// En `noise` : l'identité, relue pour signer la clé de lien, est refusée.
    #[error(transparent)]
    Identity(Box<ConfigError>),
    /// En `noise` : pas d'aléa pour tirer la clé de lien.
    #[error("clé de lien `noise` impossible à tirer : {0} ; vérifier que /dev/urandom se lit")]
    LinkKey(EntropyError),
    /// Ne se produit pas : X25519 est toujours disponible.
    #[error("clé de lien `noise` impossible à attester")]
    Attestation,
}

/// Aléa du mode `noise`, demandé à la source à chaque tirage : ni graine gardée, ni repli.
#[derive(Debug, Clone, Copy)]
struct Random(fn(&mut [u8]) -> io::Result<()>);

impl Random {
    const SYSTEM: Self = Self(urandom);
}

impl Entropy for Random {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        (self.0)(dest).map_err(|_| EntropyError)
    }
}

/// Remplit `dest` depuis `/dev/urandom`, ou échoue hors d'Unix.
fn urandom(dest: &mut [u8]) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")?.read_exact(dest)
    }
    #[cfg(not(unix))]
    {
        let _ = dest;
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// UDP, et l'heure qui lui parvient sous le chiffrement.
#[derive(Debug)]
struct Udp {
    udp: UdpTransport,
    /// Lectures arrêtées à [`MAX_READS_PER_POLL`] datagrammes écartés : le lien UDP ne le dit pas,
    /// ses compteurs si. Des erreurs de réception sans fin en sont : `more_to_read` reste alors
    /// vrai et l'hôte tourne sans pause.
    stops: u64,
}

impl Udp {
    fn new(udp: UdpTransport) -> Self {
        Self { udp, stops: 0 }
    }

    fn discarded(&self) -> u64 {
        let stats = self.udp.stats();
        stats.foreign_datagrams.saturating_add(stats.receive_errors)
    }
}

/// Trames que le chiffrement a écartées.
fn refused(stats: mx_crypto_link::LinkStats) -> u64 {
    [
        stats.malformed,
        stats.foreign_peer,
        stats.unknown_key,
        stats.old_epoch,
        stats.replayed,
        stats.unauthenticated,
    ]
    .into_iter()
    .fold(0, u64::saturating_add)
}

fn reached(before: u64, after: u64, bound: usize) -> bool {
    usize::try_from(after.saturating_sub(before)).map_or(true, |read| read >= bound)
}

impl Transport for Udp {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.udp.send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let before = self.discarded();
        let received = self.udp.poll_recv();
        if reached(before, self.discarded(), MAX_READS_PER_POLL) {
            self.stops = self.stops.saturating_add(1);
        }
        received
    }

    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        self.udp.poll_released(now)
    }
}

impl PacedTransport for Udp {
    fn released(&mut self, now: Millis) -> ReleasedBytes {
        ReleasedBytes(self.udp.release(now).0)
    }
}

/// Un lien vers un voisin. Le booléen dit que sa dernière lecture s'est arrêtée à une borne.
#[derive(Debug)]
enum Kind {
    /// Le booléen dit que la dernière lecture de l'UDP s'est arrêtée à sa borne ; le lien `noise`
    /// dit lui-même les siennes.
    Noise(Box<NoiseLink<Udp, Random>>, bool),
    Encrypted(Box<AeadPskLink<Udp>>, bool),
    External(Box<ExternalLink<Udp>>, bool),
}

impl Kind {
    fn budget(&self) -> LinkBudget {
        match self {
            Self::Noise(link, _) => link.budget(),
            Self::Encrypted(link, _) => link.budget(),
            Self::External(link, _) => link.budget(),
        }
    }

    fn counters(&self) -> LinkCounters {
        match self {
            Self::Noise(link, _) => LinkCounters {
                encrypted: Some(link.stats()),
                udp: link.inner().udp.stats(),
            },
            Self::Encrypted(link, _) => LinkCounters {
                encrypted: Some(link.stats()),
                udp: link.inner().udp.stats(),
            },
            Self::External(link, _) => LinkCounters {
                encrypted: None,
                udp: link.inner().udp.stats(),
            },
        }
    }
}

impl Transport for Kind {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        match self {
            Self::Noise(link, _) => link.send(to, frame),
            Self::Encrypted(link, _) => link.send(to, frame),
            Self::External(link, _) => link.send(to, frame),
        }
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        match self {
            Self::Noise(link, stopped) => {
                let stops = link.inner().stops;
                let received = link.poll_recv();
                *stopped = link.inner().stops != stops;
                received
            }
            Self::Encrypted(link, stopped) => {
                let (stops, before) = (link.inner().stops, refused(link.stats()));
                let received = link.poll_recv();
                *stopped = link.inner().stops != stops
                    || reached(before, refused(link.stats()), MAX_DISCARDS_PER_POLL);
                received
            }
            Self::External(link, stopped) => {
                let stops = link.inner().stops;
                let received = link.poll_recv();
                *stopped = link.inner().stops != stops;
                received
            }
        }
    }

    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        match self {
            Self::Noise(link, _) => link.poll_released(now),
            Self::Encrypted(link, _) => link.poll_released(now),
            Self::External(link, _) => link.poll_released(now),
        }
    }
}

impl PacedTransport for Kind {
    fn released(&mut self, now: Millis) -> ReleasedBytes {
        match self {
            Self::Noise(link, _) => link.release(now),
            Self::Encrypted(link, _) => link.release(now),
            Self::External(link, _) => link.release(now),
        }
    }
}

/// En `noise`, la session de lien est celle du [`NoiseLink`]. Ni la clé partagée ni `external`
/// n'en ont : leur lien est ouvert d'office, et rien n'est mené, fermé ni annoncé. `is_up` reste
/// vrai même sur un lien `aead_psk` épuisé, dont `send` rend `Closed`.
impl SessionTransport for Kind {
    type Error = HandshakeError;

    fn is_up(&self, peer: &NodeId) -> bool {
        match self {
            Self::Noise(link, _) => link.is_up(peer),
            Self::Encrypted(..) | Self::External(..) => true,
        }
    }

    fn poll(&mut self, now: Millis) -> Result<(), HandshakeError> {
        match self {
            Self::Noise(link, _) => SessionTransport::poll(link.as_mut(), now),
            Self::Encrypted(..) | Self::External(..) => Ok(()),
        }
    }

    fn poll_event(&mut self) -> Option<(NodeId, LinkChange)> {
        match self {
            Self::Noise(link, _) => SessionTransport::poll_event(link.as_mut()),
            Self::Encrypted(..) | Self::External(..) => None,
        }
    }

    fn more_to_read(&self) -> bool {
        match self {
            Self::Noise(link, stopped) => *stopped || link.more_to_read(),
            Self::Encrypted(_, stopped) | Self::External(_, stopped) => *stopped,
        }
    }

    fn close(&mut self, peer: &NodeId) {
        match self {
            Self::Noise(link, _) => link.close(peer),
            Self::Encrypted(..) | Self::External(..) => {}
        }
    }

    fn reopen(&mut self, peer: &NodeId) {
        match self {
            Self::Noise(link, _) => link.reopen(peer),
            Self::Encrypted(..) | Self::External(..) => {}
        }
    }
}

/// Les liens vers les voisins, à donner à [`Config::assemble`] ou à
/// [`Config::assemble_session`], tels quels ou enveloppés.
///
/// L'ordre du port [`SessionTransport`] vaut voisin par voisin : des trames d'un voisin peuvent
/// sortir alors que l'événement d'un autre attend.
///
/// Quand [`Transport::send`] rend `Closed`, rien ne le rouvre : l'hôte le détruit, avec le nœud
/// qui le porte, avant d'en ouvrir un autre.
#[derive(Debug)]
pub struct Link {
    /// Déclaré avant `_epochs` : les liens sont détruits avant que le verrou soit rendu.
    links: Group<Kind>,
    /// Tient le verrou du fichier d'époque tant que les liens vivent. `None` hors d'`aead_psk`.
    _epochs: Option<FileEpochStore>,
}

impl Link {
    /// Taille maximale d'une trame mx sur ce lien : le plus petit budget de ses liens.
    #[must_use]
    pub fn budget(&self) -> LinkBudget {
        self.links
            .links()
            .map(|(_, link)| link.budget())
            .min_by_key(|budget| budget.0)
            .unwrap_or(LinkBudget(0))
    }

    /// Compteurs du lien vers `neighbor` seul, `None` si ce n'est pas un voisin.
    #[must_use]
    pub fn counters(&self, neighbor: NodeId) -> Option<LinkCounters> {
        self.each_counters()
            .find(|(id, _)| *id == neighbor)
            .map(|(_, counters)| counters)
    }

    /// Les compteurs de chaque lien, avec son voisin.
    pub(crate) fn each_counters(&self) -> impl Iterator<Item = (NodeId, LinkCounters)> + '_ {
        self.links
            .links()
            .map(|(neighbor, link)| (neighbor, link.counters()))
    }
}

impl Transport for Link {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.links.send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.links.poll_recv()
    }

    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        self.links.poll_released(now)
    }
}

/// Avec un lien par voisin : une file et une borne de lecture par voisin.
impl SessionTransport for Link {
    type Error = HandshakeError;

    fn is_up(&self, peer: &NodeId) -> bool {
        self.links.is_up(peer)
    }

    fn poll(&mut self, now: Millis) -> Result<(), HandshakeError> {
        self.links.poll(now)
    }

    fn poll_event(&mut self) -> Option<(NodeId, LinkChange)> {
        self.links.poll_event()
    }

    fn more_to_read(&self) -> bool {
        self.links.more_to_read()
    }

    fn close(&mut self, peer: &NodeId) {
        self.links.close(peer);
    }

    fn reopen(&mut self, peer: &NodeId) {
        self.links.reopen(peer);
    }
}

impl PacedTransport for Link {
    fn released(&mut self, now: Millis) -> ReleasedBytes {
        self.links.released(now)
    }
}

/// Socket liée et son voisin, sans lien encore.
type Bound = (NodeId, Udp, LinkBudget);

/// Lie les sockets, prises dans `sockets` dans l'ordre de `neighbors`, une par voisin : une de
/// moins ou de trop refuse tout.
fn bind(
    neighbors: &[Addresses],
    sockets: impl IntoIterator<Item = io::Result<UdpSocket>>,
) -> Result<Vec<Bound>, LinkError> {
    let mut sockets = sockets.into_iter();
    let bound = neighbors
        .iter()
        .zip(1..)
        .map(|(it, rank)| {
            let socket = sockets.next().ok_or(LinkError::SocketPerNeighbor)?;
            let unusable = |error: io::Error| LinkError::Socket {
                link: (neighbors.len() > 1).then_some(LinkRank(rank)),
                listen: it.listen,
                cause: error.kind(),
            };
            let socket = socket.map_err(unusable)?;
            let udp =
                UdpTransport::from_socket(socket, it.remote, it.neighbor).map_err(unusable)?;
            let budget = LinkBudget(udp.budget().0);
            Ok((it.neighbor, Udp::new(udp), budget))
        })
        .collect::<Result<_, LinkError>>()?;
    match sockets.next() {
        None => Ok(bound),
        Some(_) => Err(LinkError::SocketPerNeighbor),
    }
}

/// Chiffre chaque lien, avec une époque à lui prise dans `epochs`.
fn encrypted(
    epochs: &mut FileEpochStore,
    bound: Vec<Bound>,
    local: NodeId,
    key_id: KeyId,
    psk: &Psk,
) -> Result<Vec<(NodeId, Kind)>, LinkError> {
    bound
        .into_iter()
        .map(|(neighbor, udp, budget)| {
            let peers = LinkPeers { local, neighbor };
            let link = AeadPskLink::open(udp, peers, key_id, psk, budget, epochs)
                .map_err(|error| epochs.explain(error))?;
            Ok((neighbor, Kind::Encrypted(Box::new(link), false)))
        })
        .collect()
}

/// Met chaque lien sous une session `noise`, avec une seule clé de lien, tirée ici et gardée en
/// mémoire. `identity` est relu ici pour l'attester, puis oublié.
fn sessions(
    bound: Vec<Bound>,
    identity: &Path,
    mut random: Random,
) -> Result<Vec<(NodeId, Kind)>, LinkError> {
    let signer = signer(identity).map_err(|error| LinkError::Identity(Box::new(error)))?;
    let mut key = [0; 32];
    random.fill(&mut key).map_err(LinkError::LinkKey)?;
    let own = NoiseIdentity::new(LinkKey::new(key), &signer).ok_or(LinkError::Attestation)?;
    bound
        .into_iter()
        .map(|(neighbor, udp, budget)| {
            let timing = HandshakeTiming::default();
            let link = NoiseLink::open(udp, own.clone(), neighbor, timing, random, budget)
                .map_err(OpenError::from)?;
            Ok((neighbor, Kind::Noise(Box::new(link), false)))
        })
        .collect()
}

/// Tout sauf « absent » compte, un lien symbolique pendant aussi : dans le doute, le journal
/// existe.
fn exists(journal: &Path) -> bool {
    !matches!(
        std::fs::symlink_metadata(journal),
        Err(error) if error.kind() == io::ErrorKind::NotFound
    )
}

impl Config {
    /// Vrai si le fichier d'époque est là sans le journal : un nœud qui a déjà tourné a perdu
    /// le sien, ou son premier démarrage s'est arrêté entre les deux. Jamais vrai hors
    /// d'`aead_psk`.
    #[cfg(target_os = "linux")]
    pub(crate) fn lacks_its_journal(&self) -> bool {
        matches!(&self.mode, Mode::AeadPsk { epoch_file, .. }
            if exists(epoch_file) && !exists(self.journal()))
    }

    /// Comme [`Config::open_link_on`], avec un lien par voisin, chacun sur une socket liée à son
    /// `listen`. Une seule socket refusée et aucun lien n'est rendu.
    ///
    /// # Errors
    ///
    /// Une variante de [`LinkError`].
    pub fn open_link(&self, warnings: &mut dyn Write) -> Result<Link, LinkError> {
        let sockets = self
            .addresses
            .iter()
            .map(|link| UdpSocket::bind(link.listen));
        self.open_all(&self.addresses, sockets, warnings)
    }

    /// Ouvre le lien d'un nœud à un voisin sur `socket`, déjà liée ; `link.listen` est alors sans
    /// effet. En `aead_psk`, une époque neuve est écrite sur disque avant que le lien existe, et le
    /// fichier d'époque reste verrouillé tant que le lien vit. En `noise`, la clé de lien est
    /// tirée et l'identité relue ; aucun fichier n'est écrit. En `external`, un avertissement avec
    /// la raison est écrit dans `warnings`, la sortie d'erreur d'un programme ; son échec est
    /// ignoré. Hors d'Unix, la durabilité du renommage de l'époque n'est pas assurée.
    ///
    /// À appeler avant [`Config::open_journal`] : en `aead_psk`, un journal sans fichier d'époque
    /// fait refuser le lien.
    ///
    /// `Ok` ne dit ni qu'un voisin répond, ni qu'il a la même clé partagée ou, en `noise`, la clé
    /// attendue : cela ne se voit qu'aux [compteurs](Link::counters). En `noise`, rien ne part
    /// avant que l'hôte mène les sessions ([`Config::assemble_session`]).
    ///
    /// # Errors
    ///
    /// Une variante de [`LinkError`]. Aucune trame n'a alors été émise. À plusieurs voisins,
    /// [`LinkError::SocketPerNeighbor`], sans toucher au fichier d'époque.
    pub fn open_link_on(
        &self,
        socket: UdpSocket,
        warnings: &mut dyn Write,
    ) -> Result<Link, LinkError> {
        match self.addresses.as_slice() {
            [link] => self.open_all(&[*link], [Ok(socket)], warnings),
            _ => Err(LinkError::SocketPerNeighbor),
        }
    }

    /// Un lien par voisin. `sockets` en rend une par voisin, dans le même ordre. En `aead_psk`,
    /// le fichier d'époque est ouvert une fois, toutes les sockets sont liées, puis chaque lien
    /// prend son époque : une socket refusée n'en consomme aucune.
    fn open_all(
        &self,
        neighbors: &[Addresses],
        sockets: impl IntoIterator<Item = io::Result<UdpSocket>>,
        warnings: &mut dyn Write,
    ) -> Result<Link, LinkError> {
        self.open_all_with(neighbors, sockets, warnings, Random::SYSTEM)
    }

    /// [`Config::open_all`], l'aléa du mode `noise` pris à `random`.
    fn open_all_with(
        &self,
        neighbors: &[Addresses],
        sockets: impl IntoIterator<Item = io::Result<UdpSocket>>,
        warnings: &mut dyn Write,
        random: Random,
    ) -> Result<Link, LinkError> {
        let (links, epochs) = match &self.mode {
            Mode::Noise { identity } => {
                (sessions(bind(neighbors, sockets)?, identity, random)?, None)
            }
            Mode::AeadPsk {
                psk,
                key_id,
                epoch_file,
            } => {
                let mut epochs = FileEpochStore::open(epoch_file, exists(self.journal()))?;
                let bound = bind(neighbors, sockets)?;
                let local = NodeId(self.public_key().0);
                let links = encrypted(&mut epochs, bound, local, *key_id, psk)?;
                (links, Some(epochs))
            }
            Mode::External { reason } => {
                let links = bind(neighbors, sockets)?
                    .into_iter()
                    .map(|(neighbor, udp, budget)| {
                        let link = ExternalLink::new(udp, reason.clone(), budget)
                            .map_err(OpenError::from)?;
                        Ok((neighbor, Kind::External(Box::new(link), false)))
                    })
                    .collect::<Result<_, LinkError>>()?;
                // `{:?}` : un saut de ligne dans la raison n'imite pas une autre ligne.
                let _ = writeln!(
                    warnings,
                    "WARN mx-node : lien « external », mx ne chiffre pas ce lien ; raison : {:?}",
                    reason.as_str()
                );
                (links, None)
            }
        };
        Ok(Link {
            links: Group::new(links),
            _epochs: epochs,
        })
    }

    /// Ouvre le journal de [`Config::journal`], ou le crée. `_link`, le lien déjà ouvert, impose
    /// l'ordre : au premier démarrage en `aead_psk`, l'époque est écrite avant que le journal
    /// existe.
    ///
    /// `Ok` ne garantit pas plus que [`RedbStore::open`].
    ///
    /// # Errors
    ///
    /// Une variante de [`RedbOpenError`].
    pub fn open_journal(&self, _link: &Link) -> Result<RedbStore, RedbOpenError> {
        RedbStore::open(self.journal(), self.rights().theatre(), self.public_key())
    }

    /// Recrée le fichier d'époque absent alors que le journal existe, ou abîmé. N'ouvre pas le
    /// journal et n'écrit que le fichier d'époque et ses compagnons `.new` et `.lock`.
    ///
    /// La lecture de la configuration refuse un fichier d'époque qui est un autre fichier du nœud,
    /// aux limites dites par [`Config::from_toml`]. En particulier, `from_toml` ne connaît pas son
    /// fichier : un fichier d'époque qui le désigne est écrasé ici.
    ///
    /// **La clé partagée doit être neuve**, sur tous les nœuds qui la partagent : recréer
    /// l'époque sous une clé déjà utilisée en répète et fait perdre la confidentialité. Rien ici ne
    /// peut le vérifier : l'hôte ne l'appelle que sur une confirmation de l'opérateur.
    ///
    /// # Errors
    ///
    /// Une variante de [`EpochFileError`], dont [`Healthy`](EpochFileError::Healthy) pour un
    /// fichier intact, qui n'est pas réécrit.
    pub fn reset_epoch(&self) -> Result<(), EpochFileError> {
        match &self.mode {
            Mode::AeadPsk { epoch_file, .. } => epoch::reset(epoch_file, exists(self.journal())),
            Mode::Noise { .. } | Mode::External { .. } => Err(EpochFileError::NoEpochFile),
        }
    }
}

#[cfg(test)]
mod tests;
