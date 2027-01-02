//! Plusieurs liens, chacun vers un voisin, derrière un seul [`Transport`].

use matrix::mx_core::{Millis, NodeId};
use matrix::ports::{Destination, Frame, LinkChange, SessionTransport, Transport, TransportError};
use mx_crypto_link::{PacedTransport, ReleasedBytes};

/// Lectures d'un lien, entre deux [`poll`](SessionTransport::poll), qui ne rendent pas de trame
/// alors qu'il reste à lire. Au-delà, le lien attend le `poll` suivant : borne le travail d'un pas.
/// Sans effet avant le premier `poll` : un hôte qui n'emploie que [`Transport`] ne l'appelle pas.
const IDLE_READS_PER_POLL: usize = 4;

/// Les liens d'un nœud, un par voisin.
///
/// Une trame pour un voisin ne part que par son lien. Toute autre destination, diffusion
/// comprise, est `Unreachable`. `Ok` ne garantit pas plus que le lien qui l'a prise, et l'échec
/// d'un lien ne dit rien des autres.
///
/// Chaque voisin a son propre lien, donc sa file et sa borne de lecture. Des trames d'un lien
/// peuvent sortir alors que l'événement d'un autre attend : l'ordre du port vaut voisin par voisin.
#[derive(Debug)]
pub(crate) struct Group<T> {
    links: Vec<(NodeId, T)>,
    /// Lectures sans trame de chaque lien depuis le dernier `poll`, au même rang. `None` avant le
    /// premier : la borne ne vaut pas encore.
    idle: Option<Vec<usize>>,
    /// Rang du prochain lien lu.
    next: usize,
    /// Rang du prochain lien dont l'événement est retiré.
    next_event: usize,
    /// Octets des trames qu'aucun lien n'a reçues, à rendre au prochain [`released`].
    ///
    /// [`released`]: PacedTransport::released
    refused: usize,
}

impl<T> Group<T> {
    pub(crate) fn new(links: Vec<(NodeId, T)>) -> Self {
        Self {
            idle: None,
            links,
            next: 0,
            next_event: 0,
            refused: 0,
        }
    }

    fn link(&self, peer: &NodeId) -> Option<&T> {
        self.links
            .iter()
            .find_map(|(id, link)| (id == peer).then_some(link))
    }

    fn link_mut(&mut self, peer: &NodeId) -> Option<&mut T> {
        self.links
            .iter_mut()
            .find_map(|(id, link)| (id == peer).then_some(link))
    }

    pub(crate) fn links(&self) -> impl Iterator<Item = (NodeId, &T)> {
        self.links.iter().map(|(neighbor, link)| (*neighbor, link))
    }
}

impl<T: SessionTransport> Transport for Group<T> {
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
    /// retient pas celles des autres. Un lien qui a épuisé ses lectures sans trame est sauté
    /// jusqu'au `poll` suivant. `None` : aucun n'en a rendu.
    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        for _ in 0..self.links.len() {
            let rank = self.next;
            self.next = rank.saturating_add(1) % self.links.len();
            let Some((_, link)) = self.links.get_mut(rank) else {
                continue;
            };
            let idle = self.idle.as_mut().and_then(|idle| idle.get_mut(rank));
            if idle
                .as_ref()
                .is_some_and(|idle| **idle >= IDLE_READS_PER_POLL)
            {
                continue;
            }
            let received = link.poll_recv();
            if received.is_some() {
                return received;
            }
            // Un lien vide reste lu, au prix d'un appel système : une trame peut arriver pendant
            // le pas.
            if let Some(idle) = idle.filter(|_| link.more_to_read()) {
                *idle = idle.saturating_add(1);
            }
        }
        None
    }
}

impl<T: SessionTransport> SessionTransport for Group<T> {
    type Error = T::Error;

    fn is_up(&self, peer: &NodeId) -> bool {
        self.link(peer).is_some_and(|link| link.is_up(peer))
    }

    fn poll(&mut self, now: Millis) -> Result<(), T::Error> {
        let idle = self.idle.get_or_insert_with(Vec::new);
        idle.clear();
        idle.resize(self.links.len(), 0);
        // Pas de `?` : la panne d'un lien n'arrête pas les suivants.
        let mut first = Ok(());
        for (_, link) in &mut self.links {
            let polled = link.poll(now);
            first = first.and(polled);
        }
        first
    }

    fn poll_event(&mut self) -> Option<(NodeId, LinkChange)> {
        for _ in 0..self.links.len() {
            let rank = self.next_event;
            self.next_event = rank.saturating_add(1) % self.links.len();
            let event = self
                .links
                .get_mut(rank)
                .and_then(|(_, link)| link.poll_event());
            if event.is_some() {
                return event;
            }
        }
        None
    }

    fn more_to_read(&self) -> bool {
        self.links.iter().any(|(_, link)| link.more_to_read())
    }

    fn close(&mut self, peer: &NodeId) {
        if let Some(link) = self.link_mut(peer) {
            link.close(peer);
        }
    }

    fn reopen(&mut self, peer: &NodeId) {
        if let Some(link) = self.link_mut(peer) {
            link.reopen(peer);
        }
    }
}

impl<T: PacedTransport + SessionTransport> PacedTransport for Group<T> {
    fn released(&mut self, now: Millis) -> ReleasedBytes {
        let refused = std::mem::take(&mut self.refused);
        ReleasedBytes(self.links.iter_mut().fold(refused, |sum, (_, link)| {
            sum.saturating_add(link.released(now).0)
        }))
    }
}

#[cfg(test)]
mod tests;
