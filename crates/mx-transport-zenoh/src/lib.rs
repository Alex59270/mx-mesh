//! [`Transport`] sur Zenoh en UDP : une instance et une session Zenoh par lien, en mode pair,
//! sans routeur ni découverte.
//!
//! Les trames partent « au mieux », en congestion `drop`, à une seule priorité, sans horodatage
//! Zenoh, sous l'expression de clé exacte du lien ([`LinkKey`]). Le lien ne chiffre rien.
//!
//! Le runtime `tokio` est interne : [`Transport::send`] et [`Transport::poll_recv`] ne font que
//! passer par deux files bornées, et s'appellent de n'importe où, runtime asynchrone compris.
//! Le constructeur et la destruction, eux, bloquent l'appelant.
//!
//! # Déclaration perdue
//!
//! Chaque bout annonce son abonnement une fois, et Zenoh ne répète pas une annonce perdue. Le
//! voisin peut alors ne plus rien envoyer vers ce bout tant que la session dure, sans erreur ni
//! compteur.
//!
//! # Threads
//!
//! La destruction abandonne les trames encore en file, attend la publication en cours, que Zenoh
//! abandonne faute de tampon libre au bout de 2 s, ferme la session, fermeture que Zenoh borne à
//! 10 s, et arrête les threads de l'adaptateur.
//!
//! Elle n'arrête **pas** ceux de Zenoh : ses sessions tournent sur un pool commun à
//! tout le processus (6 threads de travail par défaut dans Zenoh 1.10.2), créé à la première
//! session et gardé jusqu'à la fin du processus.
//!
//! # Contre-pression
//!
//! Le lien ne rend aucun crédit (`Event::LinkReady`) : l'hôte met
//! `EngineConfig::link_credit_frames` à `None`.
#![forbid(unsafe_code)]

mod budget;
mod key;
mod worker;

use std::net::SocketAddr;
use std::num::NonZeroUsize;

use mx_core::NodeId;
use mx_ports::{Destination, Frame, Transport, TransportError};

pub use budget::{
    BudgetTooSmall, LinkBudget, Mtu, UdpPayload, ZenohHeader, DEFAULT_PAYLOAD, MAX_PAYLOAD,
    MIN_BUDGET,
};
pub use key::{KeyError, LinkKey, MAX_KEY_LEN};

/// Profondeur de chaque file sans réglage, en trames.
pub const DEFAULT_QUEUE_FRAMES: NonZeroUsize = NonZeroUsize::new(64).unwrap();

/// Le bout du lien que tient ce nœud. Un bout écoute, l'autre le joint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Endpoint {
    /// Écoute à cette adresse. La première session Zenoh qui s'y présente prend le lien, et
    /// aucune autre n'est admise tant qu'elle dure : la source n'est pas authentifiée.
    Listen(SocketAddr),
    /// Joint le voisin à cette adresse, et réessaie tant qu'il n'y est pas.
    Connect(SocketAddr),
}

/// Réglages d'un lien. Les deux bouts prennent la même clé et le même MTU : Zenoh retient le plus
/// petit des deux datagrammes, et un voisin réglé plus bas fragmente les grandes trames.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct LinkConfig {
    pub endpoint: Endpoint,
    pub neighbor: NodeId,
    pub key: LinkKey,
    /// Sans MTU déclaré, la charge UDP est de [`DEFAULT_PAYLOAD`].
    pub mtu: Option<Mtu>,
    /// Profondeur de chacune des deux files, en trames.
    pub queue_frames: NonZeroUsize,
}

impl LinkConfig {
    #[must_use]
    pub fn new(endpoint: Endpoint, neighbor: NodeId, key: LinkKey) -> Self {
        Self {
            endpoint,
            neighbor,
            key,
            mtu: None,
            queue_frames: DEFAULT_QUEUE_FRAMES,
        }
    }
}

/// Compteurs depuis l'ouverture du lien.
///
/// Ne sont comptées nulle part les trames : que Zenoh jette parce qu'aucun tampon ne s'est libéré
/// en 2 s, puis sans attendre tant qu'aucun ne se libère (lien trop lent ou bloqué) ; dont le
/// système refuse le datagramme ; perdues sur le réseau ; émises sans voisin joint ; encore en
/// file à la destruction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LinkStats {
    /// Trames pour lesquelles `send` a rendu `Ok` et que la file d'émission pleine a perdues.
    pub dropped_outbound: u64,
    /// Trames reçues que la file de réception pleine a perdues.
    pub dropped_inbound: u64,
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    #[error(transparent)]
    BudgetTooSmall(#[from] BudgetTooSmall),
    #[error("adresse inutilisable : {0}")]
    UnusableAddress(SocketAddr),
    #[error("le thread ou le runtime de l'adaptateur n'a pas démarré")]
    Runtime(#[source] std::io::Error),
    /// Zenoh n'a pas répondu dans les 15 s.
    #[error("la session Zenoh n'a pas répondu à temps")]
    Timeout,
    /// Zenoh a refusé la session, port d'écoute déjà pris compris.
    #[error("la session Zenoh n'a pas pu s'ouvrir")]
    Session,
}

/// Lien Zenoh vers un seul voisin.
///
/// [`Transport::send`] n'atteint que `Destination::Peer` du voisin ; toute autre destination,
/// diffusion comprise, est `Unreachable`. `Ok` ne garantit ni le départ ni l'arrivée de la trame.
/// `Closed` ne sort que si le thread de l'adaptateur est mort.
///
/// Un message reçu de plus de 65 536 o est écarté par Zenoh, sans compteur ; sous cette borne,
/// une trame plus longue que le budget est rendue entière.
#[derive(Debug)]
pub struct ZenohTransport {
    neighbor: NodeId,
    budget: LinkBudget,
    worker: worker::Worker,
}

impl ZenohTransport {
    /// Ouvre le lien et sa session. Ne demande pas que le voisin soit là.
    ///
    /// # Errors
    /// [`OpenError::BudgetTooSmall`] si une trame de [`MIN_BUDGET`] serait fragmentée ;
    /// [`OpenError::UnusableAddress`] pour un port nul, ou une adresse à joindre non spécifiée ;
    /// [`OpenError::Runtime`], [`OpenError::Session`] ou [`OpenError::Timeout`] si l'adaptateur
    /// ne démarre pas.
    pub fn open(config: LinkConfig) -> Result<Self, OpenError> {
        let (address, unusable) = match config.endpoint {
            Endpoint::Listen(local) => (local, local.port() == 0),
            Endpoint::Connect(remote) => (
                remote,
                remote.port() == 0 || remote.ip().to_canonical().is_unspecified(),
            ),
        };
        if unusable {
            return Err(OpenError::UnusableAddress(address));
        }
        let sizes = budget::sizes(config.mtu, address.ip(), config.key.as_str().len())?;
        let worker = worker::Worker::start(&config, sizes.payload)?;
        Ok(Self {
            neighbor: config.neighbor,
            budget: sizes.budget,
            worker,
        })
    }

    #[must_use]
    pub fn neighbor(&self) -> NodeId {
        self.neighbor
    }

    /// Taille maximale d'une trame émise, à passer au moteur comme budget de ce lien.
    #[must_use]
    pub fn budget(&self) -> LinkBudget {
        self.budget
    }

    #[must_use]
    pub fn stats(&self) -> LinkStats {
        self.worker.stats()
    }
}

impl Transport for ZenohTransport {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        if *to != Destination::Peer(self.neighbor) {
            return Err(TransportError::Unreachable);
        }
        let len = frame.bytes.len();
        let max = self.budget.0;
        if len > max {
            return Err(TransportError::FrameTooLarge { len, max });
        }
        self.worker.offer(frame.bytes)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let bytes = self.worker.take()?;
        Some((self.neighbor, Frame { bytes }))
    }
}
