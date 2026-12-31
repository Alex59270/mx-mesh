//! Ce que les liens à clés partagées ont en commun : émission, réception, crédit.

use alloc::vec::Vec;

use mx_core::{Millis, NodeId};
use mx_ports::{Destination, Frame, ReleasedBytes, Transport, TransportError};

use crate::budget::{LinkBudget, Overhead};
use crate::credit::Credit;
use crate::keys::{KeyError, KeyRing};
use crate::link::{LinkPeers, LinkStats, MAX_DISCARDS_PER_POLL};
use crate::pace::PacedTransport;
use crate::psk::{decode_key_octet, encode_key_octet, KeyId, Psk};
use crate::window::Stale;

/// Longueur d'un sceau.
pub(crate) const TAG: usize = 16;

/// Ce qui distingue les modes. Une trame : octet de clé, en-tête, texte chiffré, sceau.
pub(crate) trait Suite {
    /// Octet d'algorithme de la dérivation des sous-clés.
    const ALGORITHM: u8;
    /// Octet de clé, en-tête et sceau.
    const OVERHEAD: Overhead;
    const FIRST: Self::Counter;

    /// Ce qui distingue une ouverture du lien d'émission d'une autre.
    type Opening: Copy + Eq;
    type Counter: Copy + Ord + Into<u64>;
    /// En-tête en clair, après l'octet de clé : l'ouverture puis le compteur.
    type Head: Copy + AsRef<[u8]> + for<'a> TryFrom<&'a [u8]>;
    type Cipher;
    /// Mémoire anti-rejeu d'une clé.
    type Window: Default;

    /// `None` après le dernier compteur.
    fn next(counter: Self::Counter) -> Option<Self::Counter>;
    fn cipher(key: &[u8; 32]) -> Self::Cipher;
    fn head(opening: Self::Opening, counter: Self::Counter) -> Self::Head;
    fn parse(head: Self::Head) -> (Self::Opening, Self::Counter);
    /// Chiffre `body` en place et rend le sceau ; `None` si le clair est trop long.
    fn seal(
        cipher: &Self::Cipher,
        head: Self::Head,
        aad: &[u8],
        body: &mut [u8],
    ) -> Option<[u8; TAG]>;
    /// Vrai si le sceau est juste ; `body` est alors déchiffré en place.
    fn open(
        cipher: &Self::Cipher,
        head: Self::Head,
        aad: &[u8],
        body: &mut [u8],
        tag: [u8; TAG],
    ) -> bool;
    /// Ne modifie rien : une trame ne change la mémoire que par [`Suite::record`].
    fn check(
        window: &Self::Window,
        opening: Self::Opening,
        counter: Self::Counter,
    ) -> Result<(), Stale>;
    /// Retient une trame authentifiée que [`Suite::check`] a admise. Vrai si elle avance la
    /// position suivie : la trame peut alors porter l'annonce.
    fn record(window: &mut Self::Window, opening: Self::Opening, counter: Self::Counter) -> bool;
}

pub(crate) struct PskLink<T, S: Suite> {
    pub(crate) inner: T,
    peers: LinkPeers,
    keys: KeyRing<S>,
    pub(crate) opening: S::Opening,
    /// `None` : compteurs épuisés, lien fermé.
    pub(crate) next_counter: Option<S::Counter>,
    budget: LinkBudget,
    credit: Credit,
    stats: LinkStats,
}

impl<T: Transport, S: Suite> PskLink<T, S> {
    /// `budget` est celui des trames mx, surcoût déjà retiré. `None` si la dérivation est
    /// refusée.
    pub(crate) fn new(
        inner: T,
        peers: LinkPeers,
        key_id: KeyId,
        psk: &Psk,
        budget: LinkBudget,
        opening: S::Opening,
    ) -> Option<Self> {
        Some(Self {
            inner,
            peers,
            keys: KeyRing::new(peers, key_id, psk)?,
            opening,
            next_counter: Some(S::FIRST),
            budget,
            credit: Credit::default(),
            stats: LinkStats::default(),
        })
    }

    pub(crate) fn add_key(&mut self, id: KeyId, psk: &Psk) -> Result<(), KeyError> {
        self.keys.add(self.peers, id, psk)
    }

    pub(crate) fn remove_key(&mut self, id: KeyId) -> Result<(), KeyError> {
        self.keys.remove(id)
    }

    /// La trame à remettre au lien interne. Une trame refusée pour sa destination, ou parce
    /// qu'elle dépasse le budget, ne consomme pas de compteur.
    fn seal(&mut self, to: &Destination, mut body: Vec<u8>) -> Result<Vec<u8>, TransportError> {
        let counter = self.next_counter.ok_or(TransportError::Closed)?;
        if *to != Destination::Peer(self.peers.neighbor) {
            return Err(TransportError::Unreachable);
        }
        let (len, max) = (body.len(), self.budget.0);
        if len > max {
            return Err(TransportError::FrameTooLarge { len, max });
        }
        self.next_counter = S::next(counter);
        let latest = self.keys.latest();
        let key = self.keys.key_to_send(counter.into());
        let octet = encode_key_octet(key.id, latest);
        let head = S::head(self.opening, counter);
        let tag = S::seal(
            key.sealing(),
            head,
            &associated_data(octet, self.peers.neighbor),
            &mut body,
        )
        // Le chiffreur ne refuse qu'un clair d'environ 64 Gio ou plus, que `LinkBudget`
        // n'interdit pas : le compteur est alors consommé.
        .ok_or(TransportError::FrameTooLarge { len, max })?;
        let mut frame = Vec::with_capacity(len.saturating_add(S::OVERHEAD.0));
        frame.push(octet);
        frame.extend_from_slice(head.as_ref());
        frame.append(&mut body);
        frame.extend_from_slice(&tag);
        Ok(frame)
    }

    /// Le clair d'une trame reçue, ou `None` après l'avoir comptée. La mémoire anti-rejeu ne
    /// change qu'après authentification.
    fn accept(&mut self, peer: NodeId, bytes: &[u8]) -> Option<Vec<u8>> {
        if peer != self.peers.neighbor {
            return count(&mut self.stats.foreign_peer);
        }
        let Some(Parts {
            key_octet: octet,
            head,
            sealed,
            tag,
        }) = split::<S>(bytes)
        else {
            return count(&mut self.stats.malformed);
        };
        let (used, latest) = decode_key_octet(octet);
        let Some(key) = self.keys.get_mut(used) else {
            return count(&mut self.stats.unknown_key);
        };
        let (opening, counter) = S::parse(head);
        match key.check(opening, counter) {
            Ok(()) => {}
            Err(Stale::OldEpoch) => return count(&mut self.stats.old_epoch),
            Err(Stale::Replayed) => return count(&mut self.stats.replayed),
        }
        let mut body = sealed.to_vec();
        let aad = associated_data(octet, self.peers.local);
        if !S::open(key.opening(), head, &aad, &mut body, tag) {
            return count(&mut self.stats.unauthenticated);
        }
        if key.record(opening, counter) {
            self.keys.advanced(used, latest, opening, counter);
        }
        self.keys.heard();
        Some(body)
    }
}

impl<T, S: Suite> PskLink<T, S> {
    pub(crate) fn key_ids(&self) -> impl Iterator<Item = KeyId> + '_ {
        self.keys.ids()
    }

    pub(crate) fn budget(&self) -> LinkBudget {
        self.budget
    }

    pub(crate) fn stats(&self) -> LinkStats {
        self.stats
    }

    /// Ce que `Debug` montre de tout lien à clés partagées.
    pub(crate) fn fields(&self, shown: &mut core::fmt::DebugStruct<'_, '_>) {
        shown
            .field("peers", &self.peers)
            .field("keys", &KeyIds(&self.keys))
            .field("budget", &self.budget)
            .field("stats", &self.stats);
    }
}

impl<T: PacedTransport, S: Suite> PskLink<T, S> {
    pub(crate) fn release(&mut self, now: Millis) -> ReleasedBytes {
        let drained = self.inner.released(now);
        ReleasedBytes(self.credit.release(drained.0))
    }
}

impl<T: Transport, S: Suite> Transport for PskLink<T, S> {
    /// Le lien interne ne sert que ce voisin : le nom qu'il annonce est ignoré.
    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        let drained = self
            .inner
            .poll_released(now)
            .map_or(0, |(_, bytes)| bytes.0);
        let bytes = self.credit.release(drained);
        (bytes > 0).then_some((self.peers.neighbor, ReleasedBytes(bytes)))
    }

    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        let len = frame.bytes.len();
        match self.seal(to, frame.bytes) {
            Ok(bytes) => {
                self.credit.handed(len, S::OVERHEAD.0);
                self.inner.send(to, Frame { bytes })
            }
            Err(error) => {
                self.credit.refused(len);
                Err(error)
            }
        }
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.next_counter?;
        for _ in 0..MAX_DISCARDS_PER_POLL {
            let (peer, frame) = self.inner.poll_recv()?;
            if let Some(bytes) = self.accept(peer, &frame.bytes) {
                return Some((peer, Frame { bytes }));
            }
        }
        None
    }
}

struct KeyIds<'a, S: Suite>(&'a KeyRing<S>);

impl<S: Suite> core::fmt::Debug for KeyIds<'_, S> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_list().entries(self.0.ids()).finish()
    }
}

fn count(counter: &mut u64) -> Option<Vec<u8>> {
    *counter = counter.saturating_add(1);
    None
}

fn associated_data(key_octet: u8, recipient: NodeId) -> Vec<u8> {
    let mut data = Vec::with_capacity(33);
    data.push(key_octet);
    data.extend_from_slice(&recipient.0);
    data
}

struct Parts<'a, S: Suite> {
    key_octet: u8,
    head: S::Head,
    sealed: &'a [u8],
    tag: [u8; TAG],
}

/// `None` sous [`Suite::OVERHEAD`] octets.
fn split<S: Suite>(bytes: &[u8]) -> Option<Parts<'_, S>> {
    let (&key_octet, rest) = bytes.split_first()?;
    let head_len = S::OVERHEAD.0.checked_sub(TAG.saturating_add(1))?;
    let (head, rest) = rest.split_at_checked(head_len)?;
    let (sealed, &tag) = rest.split_last_chunk()?;
    Some(Parts {
        key_octet,
        head: S::Head::try_from(head).ok()?,
        sealed,
        tag,
    })
}
