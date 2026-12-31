//! [`Transport`] sur UDP : une instance et une socket par lien, synchrone et non bloquante.
#![forbid(unsafe_code)]

mod bucket;
mod budget;
mod datagrams;

use std::io::{self, ErrorKind};
use std::net::{SocketAddr, UdpSocket};

use mx_core::{Millis, NodeId};
use mx_ports::{Destination, Frame, Transport, TransportError};

pub use bucket::{BitsPerSecond, Bucket};
pub use budget::{
    ip_udp_headers, mx_budget, BudgetTooSmall, LinkBudget, Mtu, Overhead, MIN_BUDGET,
};
pub use datagrams::{Datagrams, MemSocket};
pub use mx_ports::ReleasedBytes;

/// Plus grand datagramme qu'UDP sache porter : un tampon de cette taille ne tronque rien.
const RECEIVE_BUFFER: usize = 65_535;

/// Charge UDP d'un lien sans MTU déclaré, en octets : le MTU minimal d'IPv6 (1 280 o) moins les
/// en-têtes IPv6 et UDP, sur les deux familles d'adresses.
pub const DEFAULT_PAYLOAD: usize = 1_232;

/// Lectures au plus par appel de `poll_recv`, pour qu'un flot d'intrus ne retienne pas l'appelant.
pub const MAX_READS_PER_POLL: usize = 64;

/// Compteurs depuis l'ouverture du lien.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LinkStats {
    /// Datagrammes écartés parce que leur source n'est pas le voisin.
    pub foreign_datagrams: u64,
    /// Trames pour lesquelles `send` a rendu `Ok` alors que le système ne les a pas prises.
    pub lost_sends: u64,
    /// Réceptions en erreur, hors « rien à lire ».
    pub receive_errors: u64,
}

fn count(counter: &mut u64) {
    *counter = counter.saturating_add(1);
}

/// Certains systèmes signalent sur l'appel suivant qu'un envoi a visé un port fermé : l'erreur
/// porte sur ce datagramme-là, pas sur la socket.
fn is_port_closed_report(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused
    )
}

/// Lien UDP vers un seul voisin, dont l'adresse et le [`NodeId`] sont fixés à la construction.
///
/// La source d'un datagramme n'est pas authentifiée : une adresse se falsifie. Un datagramme du
/// voisin plus long que le budget du lien est rendu entier.
///
/// [`Transport::send`] n'atteint que `Destination::Peer` du voisin ; toute autre destination,
/// diffusion comprise, est `Unreachable`. `Ok` ne garantit ni le départ ni l'arrivée de la trame,
/// et `Closed` n'est jamais rendu. [`Transport::poll_recv`] peut rendre `None` alors que des
/// datagrammes restent à lire, après [`MAX_READS_PER_POLL`] lectures infructueuses.
pub struct UdpTransport<S = UdpSocket> {
    datagrams: S,
    remote: SocketAddr,
    neighbor: NodeId,
    buffer: Vec<u8>,
    budget: LinkBudget,
    bucket: Option<Bucket>,
    stats: LinkStats,
}

impl<S: std::fmt::Debug> std::fmt::Debug for UdpTransport<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UdpTransport")
            .field("datagrams", &self.datagrams)
            .field("remote", &self.remote)
            .field("neighbor", &self.neighbor)
            .field("budget", &self.budget)
            .field("bucket", &self.bucket)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl UdpTransport {
    /// # Errors
    /// L'erreur du système si `local` ne peut pas être lié ; sinon celles de
    /// [`UdpTransport::from_socket`].
    pub fn bind(local: SocketAddr, remote: SocketAddr, neighbor: NodeId) -> io::Result<Self> {
        Self::from_socket(UdpSocket::bind(local)?, remote, neighbor)
    }

    /// Prend une socket déjà liée et la passe en mode non bloquant.
    ///
    /// # Errors
    /// [`ErrorKind::InvalidInput`] si l'adresse de `remote` est non spécifiée ; l'erreur du
    /// système si le mode non bloquant est refusé.
    pub fn from_socket(
        socket: UdpSocket,
        remote: SocketAddr,
        neighbor: NodeId,
    ) -> io::Result<Self> {
        if remote.ip().to_canonical().is_unspecified() {
            return Err(ErrorKind::InvalidInput.into());
        }
        socket.set_nonblocking(true)?;
        Ok(Self::with_datagrams(socket, remote, neighbor))
    }

    /// # Errors
    /// L'erreur du système si l'adresse liée ne peut pas être lue.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.datagrams.local_addr()
    }
}

impl<S: Datagrams> UdpTransport<S> {
    /// Lien au-dessus d'une source de datagrammes qui ne bloque jamais ; une [`UdpSocket`] passe
    /// par [`UdpTransport::from_socket`]. `remote` n'est pas vérifiée.
    #[must_use]
    pub fn with_datagrams(datagrams: S, remote: SocketAddr, neighbor: NodeId) -> Self {
        Self {
            datagrams,
            remote,
            neighbor,
            buffer: vec![0; RECEIVE_BUFFER],
            budget: LinkBudget(DEFAULT_PAYLOAD),
            bucket: None,
            stats: LinkStats::default(),
        }
    }

    #[must_use]
    pub fn neighbor(&self) -> NodeId {
        self.neighbor
    }

    /// Déclare le MTU du lien, à l'ouverture : le budget devient ce MTU moins les en-têtes IP et
    /// UDP vers `remote`.
    ///
    /// # Errors
    /// [`BudgetTooSmall`] si ce budget est inférieur à [`MIN_BUDGET`] ; le lien est alors
    /// détruit, et sa socket fermée.
    pub fn with_mtu(mut self, mtu: Mtu) -> Result<Self, BudgetTooSmall> {
        let headers = ip_udp_headers(self.remote.ip());
        self.budget = mx_budget(mtu, headers, Overhead(0))?;
        Ok(self)
    }

    /// Déclare le débit du lien, à l'ouverture : [`UdpTransport::release`] rend alors les octets
    /// à ce rythme. À appeler avant le premier envoi.
    #[must_use]
    pub fn with_rate(mut self, rate: BitsPerSecond) -> Self {
        self.bucket = Some(Bucket::new(rate));
        self
    }

    /// Octets de trames que le débit déclaré a écoulés depuis l'appel précédent, à passer au
    /// moteur par `Event::LinkReady` ; toujours zéro sans débit déclaré.
    ///
    /// Compte toute trame remise à [`Transport::send`], perdue ou refusée comprise : ce n'est
    /// pas la preuve qu'elle est partie. `now` est un temps monotone ; un temps antérieur au
    /// plus grand déjà reçu compte comme lui.
    ///
    /// Appeler au début de chaque tour de boucle, avant tout envoi, file vide comprise. Appelé
    /// seulement après les envois, le lien compte le silence qui les précède comme du temps
    /// d'émission et rend leurs octets d'un coup. Une trame remise après l'appel qui a rendu les
    /// derniers octets s'écoule depuis cet appel-là ; après un appel sur un lien au repos, depuis
    /// l'appel suivant.
    ///
    /// `Engine::next_deadline` n'annonce pas le retour du crédit : un hôte réveillé par lui seul
    /// laisse les trames en file. Appeler à période courte et bornée. Le lien ignore `LinkDown`
    /// et `LinkUp` : les octets en attente sont rendus après la réouverture, pour un écart d'au
    /// plus un crédit.
    pub fn release(&mut self, now: Millis) -> ReleasedBytes {
        self.bucket
            .as_mut()
            .map_or(ReleasedBytes(0), |bucket| bucket.drain(now))
    }

    /// Taille maximale d'une trame émise, à passer au moteur comme budget de ce lien.
    #[must_use]
    pub fn budget(&self) -> LinkBudget {
        self.budget
    }

    #[must_use]
    pub fn stats(&self) -> LinkStats {
        self.stats
    }

    pub fn datagrams_mut(&mut self) -> &mut S {
        &mut self.datagrams
    }

    fn is_from_neighbor(&self, source: SocketAddr) -> bool {
        // Une même adresse de lien local désigne une machine différente sur chaque interface.
        let same_interface = match (source, self.remote) {
            (SocketAddr::V6(source), SocketAddr::V6(remote))
                if remote.ip().is_unicast_link_local() && remote.scope_id() != 0 =>
            {
                source.scope_id() == remote.scope_id()
            }
            _ => true,
        };
        same_interface
            && source.port() == self.remote.port()
            && source.ip().to_canonical() == self.remote.ip().to_canonical()
    }
}

impl<S: Datagrams> Transport for UdpTransport<S> {
    /// [`UdpTransport::release`] au nom du voisin : un seul des deux se sert, pas les deux.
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
        let mut sent = self.datagrams.send_to(&frame.bytes, self.remote);
        if matches!(&sent, Err(error) if is_port_closed_report(error.kind())) {
            sent = self.datagrams.send_to(&frame.bytes, self.remote);
        }
        match sent {
            Ok(()) => Ok(()),
            Err(error)
                if error.kind() == ErrorKind::WouldBlock || is_port_closed_report(error.kind()) =>
            {
                count(&mut self.stats.lost_sends);
                Ok(())
            }
            Err(_) => Err(TransportError::Unreachable),
        }
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        for _ in 0..MAX_READS_PER_POLL {
            match self.datagrams.receive(&mut self.buffer) {
                Ok((len, source)) if self.is_from_neighbor(source) => {
                    let bytes = self.buffer.get(..len)?.to_vec();
                    return Some((self.neighbor, Frame { bytes }));
                }
                Ok(_) => count(&mut self.stats.foreign_datagrams),
                Err(error) if error.kind() == ErrorKind::WouldBlock => return None,
                Err(_) => count(&mut self.stats.receive_errors),
            }
        }
        None
    }
}
