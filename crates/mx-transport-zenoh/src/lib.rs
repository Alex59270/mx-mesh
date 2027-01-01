//! [`Transport`] sur Zenoh en UDP, TCP ou QUIC ([`Protocol`]) : une instance et une session Zenoh
//! par lien, en mode pair, sans routeur ni découverte.
//!
//! Les trames partent « au mieux », en congestion `drop`, à une seule priorité, sans horodatage
//! Zenoh, sous l'expression de clé exacte du lien ([`LinkKey`]). En TCP et en QUIC, le protocole
//! réémet quand même et retient les trames qui suivent une perte : à éviter sur un lien dégradé.
//! En UDP et en TCP, le lien ne chiffre rien ; en QUIC, il chiffre sans authentifier le bout qui
//! joint.
//!
//! Le runtime `tokio` est interne : [`Transport::send`] et [`Transport::poll_recv`] ne font que
//! passer par deux files bornées, et s'appellent de n'importe où, runtime asynchrone compris.
//! Le constructeur et la destruction, eux, bloquent l'appelant.
//!
//! # Déclaration perdue
//!
//! En UDP, chaque bout annonce son abonnement une fois, et Zenoh ne répète pas une annonce perdue.
//! Le voisin peut alors ne plus rien envoyer vers ce bout tant que la session dure, sans erreur ni
//! compteur. QUIC réémet l'annonce ; TCP n'a pas été essayé.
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
//! En QUIC, Zenoh rend le port d'écoute un instant après la destruction : rouvrir aussitôt au même
//! port rend [`OpenError::Session`].
//!
//! # Contre-pression
//!
//! Avec un débit déclaré ([`LinkConfig::rate`]), [`ZenohTransport::release`] rend au moteur son
//! crédit (`Event::LinkReady`) à ce rythme. Sans débit déclaré, il rend toujours zéro : l'hôte met
//! `EngineConfig::link_credit_frames` à `None`.
#![forbid(unsafe_code)]

mod budget;
mod key;
mod tls;
mod worker;

use std::net::SocketAddr;
use std::num::NonZeroUsize;

use mx_core::{Millis, NodeId};
use mx_ports::{Destination, Frame, Transport, TransportError};
use mx_transport_udp::Bucket;

pub use budget::{UdpPayload, DEFAULT_PAYLOAD, MAX_PAYLOAD};
pub use key::{KeyError, LinkKey, MAX_KEY_LEN};
pub use mx_transport_udp::{
    BitsPerSecond, BudgetTooSmall, LinkBudget, Mtu, Overhead, ReleasedBytes, MIN_BUDGET,
};
pub use tls::{Credential, QuicCredentials};

/// Profondeur de chaque file sans réglage, en trames.
pub const DEFAULT_QUEUE_FRAMES: NonZeroUsize = NonZeroUsize::new(64).unwrap();

/// Protocole qui porte le lien. Les deux bouts prennent le même.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Protocol {
    #[default]
    Udp,
    /// Réémet et livre dans l'ordre : une perte retient les trames qui suivent.
    Tcp,
    /// Chiffré, avec les certificats de [`LinkConfig::credentials`]. Un seul flux porte les
    /// trames : il réémet et livre dans l'ordre, comme TCP.
    Quic,
}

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
    /// [`Protocol::Udp`] sans réglage.
    pub protocol: Protocol,
    /// Lus en QUIC seulement.
    pub credentials: QuicCredentials,
    pub neighbor: NodeId,
    pub key: LinkKey,
    /// Sans MTU déclaré, la charge UDP est de [`DEFAULT_PAYLOAD`] ; TCP et QUIC retiennent le même
    /// MTU qu'UDP.
    pub mtu: Option<Mtu>,
    /// Profondeur de chacune des deux files, en trames.
    pub queue_frames: NonZeroUsize,
    /// Débit du lien : [`ZenohTransport::release`] rend alors les octets à ce rythme.
    pub rate: Option<BitsPerSecond>,
}

impl LinkConfig {
    #[must_use]
    pub fn new(endpoint: Endpoint, neighbor: NodeId, key: LinkKey) -> Self {
        Self {
            endpoint,
            protocol: Protocol::default(),
            credentials: QuicCredentials::default(),
            neighbor,
            key,
            mtu: None,
            queue_frames: DEFAULT_QUEUE_FRAMES,
            rate: None,
        }
    }
}

/// Compteurs depuis l'ouverture du lien.
///
/// Ne sont comptées nulle part les trames : que Zenoh jette parce qu'aucun tampon ne s'est libéré
/// en 2 s, puis sans attendre tant qu'aucun ne se libère (lien trop lent ou bloqué) ; dont le
/// système refuse le datagramme ; perdues sur le réseau, ou avec une connexion TCP ou QUIC qui se
/// ferme ; émises sans voisin joint ; encore en file à la destruction.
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
    #[error("adresse avec zone, que Zenoh ne sait pas vérifier en QUIC : {0}")]
    ZonedAddress(SocketAddr),
    #[error("fichier QUIC non fourni : {0:?}")]
    MissingCredential(Credential),
    #[error("fichier QUIC inutilisable : {element:?}")]
    UnreadableCredential {
        element: Credential,
        #[source]
        source: std::io::Error,
    },
    #[error("le thread ou le runtime de l'adaptateur n'a pas démarré")]
    Runtime(#[source] std::io::Error),
    /// Zenoh n'a pas répondu dans les 15 s.
    #[error("la session Zenoh n'a pas répondu à temps")]
    Timeout,
    /// Zenoh a refusé la session : port d'écoute déjà pris, ou en QUIC un certificat et une clé
    /// qu'il ne sait pas lire ou qui ne vont pas ensemble. Aussi rendue, au lieu de
    /// [`OpenError::Runtime`], si le système refuse son thread au runtime `tokio`.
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
    bucket: Option<Bucket>,
    worker: worker::Worker,
}

impl ZenohTransport {
    /// Ouvre le lien et sa session. Ne demande pas que le voisin soit là.
    ///
    /// `Ok` ne dit pas que le voisin sera joint : en QUIC, un certificat refusé n'établit aucune
    /// session, sans erreur ni compteur. Une adresse de lien local (`fe80::`) n'y est joignable
    /// sous aucune forme : avec zone elle est refusée ; à joindre sans zone, le lien s'ouvre et reste
    /// muet. En UDP et en TCP, une adresse `fe80::` se joint avec sa zone ; à joindre sans zone, le
    /// lien s'ouvre et reste muet ; à écouter sans zone, `open` échoue (essai sous Linux).
    ///
    /// # Errors
    /// [`OpenError::BudgetTooSmall`] si une trame de [`MIN_BUDGET`] serait fragmentée, ses
    /// en-têtes de transport comptant IP, ceux du protocole et ceux de Zenoh ;
    /// [`OpenError::UnusableAddress`] pour un port nul ou une adresse à joindre non spécifiée ;
    /// [`OpenError::ZonedAddress`] pour une adresse IPv6 à joindre en QUIC avec une zone ;
    /// [`OpenError::MissingCredential`] ou [`OpenError::UnreadableCredential`] en QUIC, si un
    /// fichier de [`QuicCredentials`] que ce bout doit fournir manque ou est illisible, si son
    /// chemin n'est pas de l'UTF-8 ou porte `;` ou `?`, ou s'il ne porte pas un en-tête PEM du type
    /// attendu, chaque en-tête seul et complet sur sa ligne ;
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
        if let (Protocol::Quic, Endpoint::Connect(SocketAddr::V6(remote))) =
            (config.protocol, config.endpoint)
        {
            if remote.scope_id() != 0 {
                return Err(OpenError::ZonedAddress(address));
            }
        }
        let sizes = budget::sizes(
            config.protocol,
            config.mtu,
            address.ip(),
            config.key.as_str().len(),
        )?;
        let worker = worker::Worker::start(&config, sizes.batch)?;
        Ok(Self {
            neighbor: config.neighbor,
            budget: sizes.budget,
            bucket: config.rate.map(Bucket::new),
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

    /// Octets de trames que le débit déclaré ([`LinkConfig::rate`]) a écoulés depuis l'appel
    /// précédent, à passer au moteur par `Event::LinkReady` ; toujours zéro sans débit déclaré.
    ///
    /// Compte les octets des trames, sans l'en-tête Zenoh, de toute trame remise à
    /// [`Transport::send`], refusée ou perdue comprise : ce n'est pas la preuve qu'elle est
    /// partie. `now` est un temps monotone ; un temps antérieur au plus grand déjà reçu compte
    /// comme lui.
    ///
    /// Appeler au début de chaque tour de boucle, avant tout envoi, file vide comprise, à période
    /// courte et bornée : `Engine::next_deadline` n'annonce pas le retour du crédit. Appelé
    /// seulement après les envois, le lien compte le silence qui les précède comme du temps
    /// d'émission.
    pub fn release(&mut self, now: Millis) -> ReleasedBytes {
        self.bucket
            .as_mut()
            .map_or(ReleasedBytes(0), |bucket| bucket.drain(now))
    }

    #[must_use]
    pub fn stats(&self) -> LinkStats {
        self.worker.stats()
    }
}

impl Transport for ZenohTransport {
    /// [`ZenohTransport::release`] au nom du voisin : un seul des deux se sert, pas les deux.
    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        let bytes = self.release(now);
        (bytes.0 > 0).then_some((self.neighbor, bytes))
    }

    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        if let Some(bucket) = &mut self.bucket {
            bucket.fill(frame.bytes.len());
        }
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
