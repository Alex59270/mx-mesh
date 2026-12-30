//! Plusieurs liens, chacun vers un voisin, derrière un seul [`Transport`].

use matrix::mx_core::{Millis, NodeId};
use matrix::ports::{Destination, Frame, Transport, TransportError};
use mx_crypto_link::{PacedTransport, ReleasedBytes};

/// Les liens d'un nœud, un par voisin.
///
/// Une trame pour un voisin ne part que par son lien. Toute autre destination, diffusion
/// comprise, est `Unreachable`. `Ok` ne garantit pas plus que le lien qui l'a prise, et l'échec
/// d'un lien ne dit rien des autres.
#[derive(Debug)]
pub(crate) struct Group<T> {
    links: Vec<(NodeId, T)>,
    /// Rang du prochain lien lu.
    next: usize,
    /// Octets des trames qu'aucun lien n'a reçues, à rendre au prochain [`released`].
    ///
    /// [`released`]: PacedTransport::released
    refused: usize,
}

impl<T> Group<T> {
    pub(crate) fn new(links: Vec<(NodeId, T)>) -> Self {
        Self {
            links,
            next: 0,
            refused: 0,
        }
    }

    pub(crate) fn links(&self) -> impl Iterator<Item = (NodeId, &T)> {
        self.links.iter().map(|(neighbor, link)| (*neighbor, link))
    }
}

impl<T: Transport> Transport for Group<T> {
    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        self.links
            .iter_mut()
            .find_map(|(_, link)| link.poll_released(now))
    }

    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        if let Destination::Peer(peer) = to {
            if let Some((_, link)) = self.links.iter_mut().find(|(id, _)| id == peer) {
                return link.send(to, frame);
            }
        }
        self.refused = self.refused.saturating_add(frame.bytes.len());
        Err(TransportError::Unreachable)
    }

    /// Un essai par lien au plus, chacun à son tour : un lien qui a toujours une trame ne
    /// retient pas celles des autres. `None` : aucun n'en a rendu.
    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        for _ in 0..self.links.len() {
            let rank = self.next;
            self.next = rank.saturating_add(1) % self.links.len();
            let received = self
                .links
                .get_mut(rank)
                .and_then(|(_, link)| link.poll_recv());
            if received.is_some() {
                return received;
            }
        }
        None
    }
}

impl<T: PacedTransport> PacedTransport for Group<T> {
    fn released(&mut self, now: Millis) -> ReleasedBytes {
        let refused = std::mem::take(&mut self.refused);
        ReleasedBytes(self.links.iter_mut().fold(refused, |sum, (_, link)| {
            sum.saturating_add(link.released(now).0)
        }))
    }
}

#[cfg(test)]
mod tests;
