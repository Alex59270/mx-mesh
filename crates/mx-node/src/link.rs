//! Lien vers le voisin : UDP, chiffré par une clé partagée ou protégé ailleurs.

use std::io::{self, Write};
use std::net::UdpSocket;
use std::path::Path;

use matrix::mx_core::{Millis, NodeId};
use matrix::ports::{Destination, Frame, Transport, TransportError};
use mx_crypto_link::{
    AeadPskLink, ExternalLink, LinkBudget, LinkPeers, OpenError, PacedTransport, ReleasedBytes,
};
use mx_store_redb::{RedbOpenError, RedbStore};
use mx_transport_udp::UdpTransport;

use crate::config::Mode;
use crate::epoch::{self, EpochFileError, FileEpochStore};
use crate::Config;

/// Compteurs d'un lien depuis son ouverture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LinkCounters {
    /// `None` sur un lien `external`.
    pub encrypted: Option<mx_crypto_link::LinkStats>,
    pub udp: mx_transport_udp::LinkStats,
}

/// Lien non ouvert.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LinkError {
    #[error("socket UDP impossible : {0}")]
    Socket(io::ErrorKind),
    #[error(transparent)]
    Epoch(#[from] EpochFileError),
    #[error(transparent)]
    Open(#[from] OpenError),
}

/// UDP, et l'heure qui lui parvient sous le chiffrement.
#[derive(Debug)]
struct Udp(UdpTransport);

impl Transport for Udp {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.0.send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.0.poll_recv()
    }
}

impl PacedTransport for Udp {
    fn released(&mut self, now: Millis) -> ReleasedBytes {
        ReleasedBytes(self.0.release(now).0)
    }
}

#[derive(Debug)]
enum Kind {
    Encrypted {
        link: Box<AeadPskLink<Udp>>,
        /// Tient le verrou du fichier d'époque tant que le lien vit.
        _epochs: FileEpochStore,
    },
    External(ExternalLink<Udp>),
}

/// Lien vers le voisin, à donner à [`Config::assemble`], tel quel ou enveloppé.
///
/// Quand [`Transport::send`] rend `Closed`, rien ne le rouvre : l'hôte le détruit, avec le nœud
/// qui le porte, avant d'en ouvrir un autre.
#[derive(Debug)]
pub struct Link(Kind);

impl Link {
    /// Taille maximale d'une trame mx sur ce lien.
    #[must_use]
    pub fn budget(&self) -> LinkBudget {
        match &self.0 {
            Kind::Encrypted { link, .. } => link.budget(),
            Kind::External(link) => link.budget(),
        }
    }

    #[must_use]
    pub fn counters(&self) -> LinkCounters {
        match &self.0 {
            Kind::Encrypted { link, .. } => LinkCounters {
                encrypted: Some(link.stats()),
                udp: link.inner().0.stats(),
            },
            Kind::External(link) => LinkCounters {
                encrypted: None,
                udp: link.inner().0.stats(),
            },
        }
    }
}

impl Transport for Link {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        match &mut self.0 {
            Kind::Encrypted { link, .. } => link.send(to, frame),
            Kind::External(link) => link.send(to, frame),
        }
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        match &mut self.0 {
            Kind::Encrypted { link, .. } => link.poll_recv(),
            Kind::External(link) => link.poll_recv(),
        }
    }
}

impl PacedTransport for Link {
    fn released(&mut self, now: Millis) -> ReleasedBytes {
        match &mut self.0 {
            Kind::Encrypted { link, .. } => link.release(now),
            Kind::External(link) => link.release(now),
        }
    }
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
    /// le sien, ou son premier démarrage s'est arrêté entre les deux. Jamais vrai en `external`.
    #[cfg(target_os = "linux")]
    pub(crate) fn lacks_its_journal(&self) -> bool {
        matches!(&self.mode, Mode::AeadPsk { epoch_file, .. }
            if exists(epoch_file) && !exists(self.journal()))
    }

    /// Comme [`Config::open_link_on`], sur une socket liée à `link.listen`.
    ///
    /// # Errors
    ///
    /// Une variante de [`LinkError`].
    pub fn open_link(&self, warnings: &mut dyn Write) -> Result<Link, LinkError> {
        self.open(|| UdpSocket::bind(self.addresses.listen), warnings)
    }

    /// Ouvre le lien sur `socket`, déjà liée ; `link.listen` est alors sans effet. En
    /// `aead_psk`, une époque neuve est écrite sur disque avant que le lien existe, et le fichier
    /// d'époque reste verrouillé tant que le lien vit. En `external`, un avertissement avec la
    /// raison est écrit dans `warnings`, la sortie d'erreur d'un programme ; son échec est
    /// ignoré. Hors d'Unix, la durabilité du renommage de l'époque n'est pas assurée.
    ///
    /// À appeler avant [`Config::open_journal`] : un journal sans fichier d'époque fait refuser
    /// le lien.
    ///
    /// `Ok` ne dit ni que le voisin répond, ni qu'il a la même clé partagée : une clé différente
    /// ne se voit qu'aux [compteurs](Link::counters).
    ///
    /// # Errors
    ///
    /// Une variante de [`LinkError`]. Aucune trame n'a alors été émise.
    pub fn open_link_on(
        &self,
        socket: UdpSocket,
        warnings: &mut dyn Write,
    ) -> Result<Link, LinkError> {
        self.open(|| Ok(socket), warnings)
    }

    fn open(
        &self,
        socket: impl FnOnce() -> io::Result<UdpSocket>,
        warnings: &mut dyn Write,
    ) -> Result<Link, LinkError> {
        let unusable = |error: io::Error| LinkError::Socket(error.kind());
        let neighbor = self.addresses.neighbor;
        let udp = || {
            let socket = socket().map_err(unusable)?;
            let udp = UdpTransport::from_socket(socket, self.addresses.remote, neighbor)
                .map_err(unusable)?;
            let budget = LinkBudget(udp.budget().0);
            Ok::<_, LinkError>((Udp(udp), budget))
        };
        Ok(Link(match &self.mode {
            Mode::AeadPsk {
                psk,
                key_id,
                epoch_file,
            } => {
                let mut epochs = FileEpochStore::open(epoch_file, exists(self.journal()))?;
                let (udp, budget) = udp()?;
                let peers = LinkPeers {
                    local: NodeId(self.public_key().0),
                    neighbor,
                };
                let link = AeadPskLink::open(udp, peers, *key_id, psk, budget, &mut epochs)
                    .map_err(|error| epochs.explain(error))?;
                Kind::Encrypted {
                    link: Box::new(link),
                    _epochs: epochs,
                }
            }
            Mode::External { reason } => {
                let (udp, budget) = udp()?;
                let link =
                    ExternalLink::new(udp, reason.clone(), budget).map_err(OpenError::from)?;
                // `{:?}` : un saut de ligne dans la raison n'imite pas une autre ligne.
                let _ = writeln!(
                    warnings,
                    "WARN mx-node : lien « external », mx ne chiffre pas ce lien ; raison : {:?}",
                    reason.as_str()
                );
                Kind::External(link)
            }
        }))
    }

    /// Ouvre le journal de [`Config::journal`], ou le crée. `_link`, le lien déjà ouvert, impose
    /// l'ordre : au premier démarrage, l'époque est écrite avant que le journal existe.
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
    /// **La clé partagée doit être neuve**, sur les deux nœuds : recréer l'époque sous une clé
    /// déjà utilisée en répète et fait perdre la confidentialité. Rien ici ne peut le vérifier :
    /// l'hôte ne l'appelle que sur une confirmation de l'opérateur.
    ///
    /// # Errors
    ///
    /// Une variante de [`EpochFileError`], dont [`Healthy`](EpochFileError::Healthy) pour un
    /// fichier intact, qui n'est pas réécrit.
    pub fn reset_epoch(&self) -> Result<(), EpochFileError> {
        match &self.mode {
            Mode::AeadPsk { epoch_file, .. } => epoch::reset(epoch_file, exists(self.journal())),
            Mode::External { .. } => Err(EpochFileError::NoEpochFile),
        }
    }
}
