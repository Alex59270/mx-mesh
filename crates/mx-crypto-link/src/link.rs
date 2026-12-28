//! Lien AES-256-GCM à clé partagée.
//!
//! Trame : identifiant de clé (1 o), époque (4 o), compteur (4 o), texte chiffré, sceau (16 o),
//! entiers en gros-boutiste. Nonce : 4 o à zéro, époque, compteur. Données associées : l'octet
//! d'identifiant de clé puis le `NodeId` du destinataire.

use alloc::vec::Vec;

use aes_gcm::{AeadInOut, Aes256Gcm, KeyInit};
use mx_core::{Millis, NodeId};
use mx_ports::{Destination, Frame, Transport, TransportError};

use crate::budget::{mx_budget, BudgetTooSmall, LinkBudget, Overhead, ReleasedBytes};
use crate::credit::Credit;
use crate::epoch::{Epoch, EpochError, EpochStore};
use crate::pace::PacedTransport;
use crate::psk::{
    decode_key_octet, encode_key_octet, subkey, KeyId, Psk, FIRST_COUNTER, LAST_COUNTER,
};
use crate::window::{Replay, Stale};

/// Identifiant de clé, époque, compteur et sceau.
pub const AEAD_OVERHEAD: Overhead = Overhead(25);

/// Trames écartées au plus par appel de `poll_recv`, pour qu'un flot de trames refusées ne
/// retienne pas l'appelant.
pub const MAX_DISCARDS_PER_POLL: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkPeers {
    pub local: NodeId,
    pub neighbor: NodeId,
}

/// Compteurs d'un [`AeadPskLink`] ou d'un [`NoiseLink`](crate::NoiseLink) depuis son ouverture :
/// trames reçues et écartées, et demandes de poignée de main répondues.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LinkStats {
    /// Plus courtes que 25 o, surcoût des deux modes. En mode `noise` : aussi celles de type
    /// inconnu, et les messages de poignée de main de mauvaise taille.
    pub malformed: u64,
    /// Annoncées par un autre pair que le voisin.
    pub foreign_peer: u64,
    /// Octet d'identifiant de clé autre que celui du lien. Toujours nul en mode `noise`.
    pub unknown_key: u64,
    /// D'une époque antérieure à la dernière authentifiée. Toujours nul en mode `noise`.
    pub old_epoch: u64,
    /// Compteur déjà vu, ou trop ancien pour la fenêtre.
    pub replayed: u64,
    /// Sceau faux : trame altérée, autre clé partagée ou autre destinataire. En mode `noise` :
    /// trame qu'aucune session de lien tenue n'authentifie. Une telle trame peut faire émettre une
    /// demande ; sans aléa pour celle-ci, rien ne le signale et la trame illisible suivante
    /// réessaie.
    pub unauthenticated: u64,
    /// Mode `noise` seulement : messages de poignée de main refusés, et trames de données
    /// écartées faute d'aléa pour ouvrir leur session de lien.
    pub refused_handshake: u64,
    /// Mode `noise` seulement : demandes de poignée de main du voisin auxquelles le lien a répondu
    /// par une réponse remise au lien interne, qu'il l'ait acceptée ou non. Monte aussi à une
    /// ouverture normale.
    pub answered_requests: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    #[error(transparent)]
    Budget(#[from] BudgetTooSmall),
    #[error(transparent)]
    Epoch(#[from] EpochError),
    /// Ne se produit pas : HKDF-SHA-256 donne toujours les 32 octets demandés.
    #[error("dérivation de la sous-clé refusée")]
    Derivation,
}

/// Lien chiffré vers un seul voisin : toute autre destination, diffusion comprise, est
/// `Unreachable`.
///
/// [`Transport::send`] rend la réponse du lien interne : son `Ok` ne garantit ni le départ ni
/// l'arrivée de la trame, ni que le voisin possède la même clé. Une trame reçue et refusée est
/// écartée sans erreur, et comptée dans [`LinkStats`].
pub struct AeadPskLink<T> {
    inner: T,
    peers: LinkPeers,
    key_id: KeyId,
    sealing: Aes256Gcm,
    opening: Aes256Gcm,
    epoch: Epoch,
    /// `None` : compteurs épuisés, lien fermé.
    next_counter: Option<u32>,
    budget: LinkBudget,
    replay: Replay,
    credit: Credit,
    stats: LinkStats,
}

impl<T> core::fmt::Debug for AeadPskLink<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AeadPskLink")
            .field("peers", &self.peers)
            .field("key_id", &self.key_id)
            .field("epoch", &self.epoch)
            .field("budget", &self.budget)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl<T: Transport> AeadPskLink<T> {
    /// Ouvre le lien en prenant une époque neuve. Rien n'est échangé avec le voisin.
    ///
    /// # Errors
    /// [`OpenError::Budget`] si le budget du lien interne moins [`AEAD_OVERHEAD`] est sous
    /// [`crate::MIN_BUDGET`], sans prendre d'époque ; [`OpenError::Epoch`] si l'hôte n'en
    /// donne pas ; [`OpenError::Derivation`] ne se produit pas. `inner` est alors détruit, sans
    /// qu'aucune trame ait été émise.
    pub fn open(
        inner: T,
        peers: LinkPeers,
        key_id: KeyId,
        psk: &Psk,
        inner_budget: LinkBudget,
        epochs: &mut impl EpochStore,
    ) -> Result<Self, OpenError> {
        let budget = mx_budget(inner_budget, AEAD_OVERHEAD)?;
        let epoch = epochs.next_epoch()?;
        let cipher = |sender| {
            let key = subkey(psk, sender).ok_or(OpenError::Derivation)?;
            Ok::<_, OpenError>(Aes256Gcm::new((&*key).into()))
        };
        Ok(Self {
            sealing: cipher(peers.local)?,
            opening: cipher(peers.neighbor)?,
            inner,
            peers,
            key_id,
            epoch,
            next_counter: Some(FIRST_COUNTER),
            budget,
            replay: Replay::default(),
            credit: Credit::default(),
            stats: LinkStats::default(),
        })
    }

    #[must_use]
    pub fn epoch(&self) -> Epoch {
        self.epoch
    }

    /// Taille maximale d'une trame mx sur ce lien, à passer au moteur.
    #[must_use]
    pub fn budget(&self) -> LinkBudget {
        self.budget
    }

    #[must_use]
    pub fn stats(&self) -> LinkStats {
        self.stats
    }

    #[must_use]
    pub fn inner(&self) -> &T {
        &self.inner
    }

    #[cfg(test)]
    fn set_next_counter(&mut self, counter: u32) {
        self.next_counter = Some(counter);
    }
}

impl<T: Transport> AeadPskLink<T> {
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
        self.next_counter = (counter < LAST_COUNTER).then(|| counter.saturating_add(1));
        let octet = encode_key_octet(self.key_id, self.key_id);
        let position = position(self.epoch, counter);
        let tag = self
            .sealing
            .encrypt_inout_detached(
                &nonce(position).into(),
                &associated_data(octet, self.peers.neighbor),
                body.as_mut_slice().into(),
            )
            // GCM ne refuse qu'un clair d'environ 64 Gio ou plus, que `LinkBudget` n'interdit
            // pas : le compteur est alors consommé.
            .map_err(|_| TransportError::FrameTooLarge { len, max })?;
        let mut frame = Vec::with_capacity(len.saturating_add(AEAD_OVERHEAD.0));
        frame.push(octet);
        frame.extend_from_slice(&position);
        frame.append(&mut body);
        frame.extend_from_slice(&tag);
        Ok(frame)
    }

    /// Le clair d'une trame reçue, ou `None` après l'avoir comptée. La fenêtre n'avance
    /// qu'après authentification.
    fn accept(&mut self, peer: NodeId, bytes: &[u8]) -> Option<Vec<u8>> {
        if peer != self.peers.neighbor {
            return count(&mut self.stats.foreign_peer);
        }
        let Some(Parts {
            key_octet: octet,
            position,
            sealed,
            tag,
        }) = split(bytes)
        else {
            return count(&mut self.stats.malformed);
        };
        if decode_key_octet(octet) != (self.key_id, self.key_id) {
            return count(&mut self.stats.unknown_key);
        }
        let [e0, e1, e2, e3, c0, c1, c2, c3] = position;
        let epoch = Epoch(u32::from_be_bytes([e0, e1, e2, e3]));
        let counter = u32::from_be_bytes([c0, c1, c2, c3]);
        match self.replay.check(epoch, counter) {
            Ok(()) => {}
            Err(Stale::OldEpoch) => return count(&mut self.stats.old_epoch),
            Err(Stale::Replayed) => return count(&mut self.stats.replayed),
        }
        let mut body = sealed.to_vec();
        let opened = self.opening.decrypt_inout_detached(
            &nonce(position).into(),
            &associated_data(octet, self.peers.local),
            body.as_mut_slice().into(),
            &tag.into(),
        );
        if opened.is_err() {
            return count(&mut self.stats.unauthenticated);
        }
        self.replay.record(epoch, counter);
        Some(body)
    }
}

fn count(counter: &mut u64) -> Option<Vec<u8>> {
    *counter = counter.saturating_add(1);
    None
}

fn position(epoch: Epoch, counter: u32) -> [u8; 8] {
    let [a, b, c, d] = epoch.0.to_be_bytes();
    let [e, f, g, h] = counter.to_be_bytes();
    [a, b, c, d, e, f, g, h]
}

fn nonce(position: [u8; 8]) -> [u8; 12] {
    let [a, b, c, d, e, f, g, h] = position;
    [0, 0, 0, 0, a, b, c, d, e, f, g, h]
}

fn associated_data(key_octet: u8, recipient: NodeId) -> Vec<u8> {
    let mut data = Vec::with_capacity(33);
    data.push(key_octet);
    data.extend_from_slice(&recipient.0);
    data
}

struct Parts<'a> {
    key_octet: u8,
    position: [u8; 8],
    sealed: &'a [u8],
    tag: [u8; 16],
}

/// `None` sous 25 octets.
fn split(bytes: &[u8]) -> Option<Parts<'_>> {
    let (&[key_octet], rest) = bytes.split_first_chunk()?;
    let (&position, rest) = rest.split_first_chunk()?;
    let (sealed, &tag) = rest.split_last_chunk()?;
    Some(Parts {
        key_octet,
        position,
        sealed,
        tag,
    })
}

impl<T: PacedTransport> AeadPskLink<T> {
    /// Octets de trames mx à passer au moteur : ceux que le lien interne a écoulés, surcoûts
    /// retirés. À appeler à chaque tour de boucle : les trames refusées avant le lien interne
    /// sont comptées ici, même quand il n'a rien écoulé.
    pub fn release(&mut self, now: Millis) -> ReleasedBytes {
        let drained = self.inner.released(now);
        ReleasedBytes(self.credit.release(drained.0))
    }
}

impl<T: Transport> Transport for AeadPskLink<T> {
    /// `Closed` une fois les compteurs de l'époque épuisés, et plus rien n'est alors reçu :
    /// l'hôte rouvre un lien, qui prend une autre époque. Si le lien interne échoue, le compteur
    /// est consommé quand même.
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        let len = frame.bytes.len();
        match self.seal(to, frame.bytes) {
            Ok(bytes) => {
                self.credit.handed(len, AEAD_OVERHEAD.0);
                self.inner.send(to, Frame { bytes })
            }
            Err(error) => {
                self.credit.refused(len);
                Err(error)
            }
        }
    }

    /// `None` : rien à rendre maintenant. Le lien interne est vide, ou
    /// [`MAX_DISCARDS_PER_POLL`] trames ont été écartées et d'autres peuvent attendre, ou le
    /// lien est fermé.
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

#[cfg(test)]
mod tests {
    use alloc::collections::VecDeque;

    use super::*;

    const A: NodeId = NodeId([0xa1; 32]);
    const B: NodeId = NodeId([0xb2; 32]);

    #[derive(Default)]
    struct Pipe {
        sent: Vec<Vec<u8>>,
        incoming: VecDeque<Vec<u8>>,
    }

    impl Transport for Pipe {
        fn send(&mut self, _to: &Destination, frame: Frame) -> Result<(), TransportError> {
            self.sent.push(frame.bytes);
            Ok(())
        }

        fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
            let bytes = self.incoming.pop_front()?;
            Some((A, Frame { bytes }))
        }
    }

    impl PacedTransport for Pipe {
        fn released(&mut self, now: Millis) -> ReleasedBytes {
            ReleasedBytes(usize::try_from(now.0).unwrap())
        }
    }

    struct At(u32);

    impl EpochStore for At {
        fn next_epoch(&mut self) -> Result<Epoch, EpochError> {
            Ok(Epoch(self.0))
        }
    }

    fn link(local: NodeId, neighbor: NodeId) -> AeadPskLink<Pipe> {
        let mut psk = [0; 32];
        for (slot, value) in psk.iter_mut().zip(0..) {
            *slot = value;
        }
        AeadPskLink::open(
            Pipe::default(),
            LinkPeers { local, neighbor },
            KeyId::try_from(5).unwrap(),
            &Psk::new(psk),
            LinkBudget(1_232),
            &mut At(0x0102_0304),
        )
        .unwrap()
    }

    fn send(link: &mut AeadPskLink<Pipe>) -> Result<(), TransportError> {
        let frame = Frame {
            bytes: b"mx link reference frame".to_vec(),
        };
        link.send(&Destination::Peer(B), frame)
    }

    const AT_05060708: [u8; 48] = [
        0x55, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0xbb, 0x51, 0x0d, 0x6f, 0x85, 0xd5,
        0xd2, 0x70, 0x0f, 0x90, 0xf7, 0xbb, 0xc7, 0x91, 0xce, 0xa9, 0x82, 0xb7, 0x16, 0x10, 0xfa,
        0xc8, 0x41, 0x5b, 0x6e, 0x20, 0xdd, 0xe7, 0xe4, 0x3a, 0x16, 0x53, 0xf6, 0x70, 0xc5, 0xef,
        0x4c, 0x46, 0xf0,
    ];
    const AT_LAST_COUNTER: [u8; 48] = [
        0x55, 0x01, 0x02, 0x03, 0x04, 0xff, 0xff, 0xff, 0xff, 0xc0, 0x89, 0x43, 0xbc, 0x7d, 0x21,
        0x60, 0x4b, 0x1c, 0x8c, 0xad, 0xe2, 0x5f, 0x3b, 0xcc, 0x8e, 0xa4, 0x1d, 0xd3, 0x50, 0xa4,
        0xe6, 0x89, 0x34, 0xf4, 0x5c, 0x46, 0xd2, 0x42, 0xed, 0x56, 0x23, 0x6f, 0xf5, 0x5b, 0xd9,
        0xc5, 0xf3, 0x8a,
    ];

    #[test]
    fn the_counter_is_written_big_endian() {
        let mut a = link(A, B);
        a.set_next_counter(0x0506_0708);
        send(&mut a).unwrap();
        assert_eq!(a.inner.sent, [AT_05060708.to_vec()]);
    }

    #[test]
    fn the_last_counter_is_used_then_the_link_stays_closed() {
        let mut a = link(A, B);
        a.set_next_counter(LAST_COUNTER);
        assert_eq!(send(&mut a), Ok(()));
        for _ in 0..3 {
            assert_eq!(send(&mut a), Err(TransportError::Closed));
        }
        assert_eq!(a.inner.sent, [AT_LAST_COUNTER.to_vec()]);
        assert_eq!(a.release(Millis(48)), ReleasedBytes(23 + 3 * 23));
    }

    #[test]
    fn a_closed_link_renders_no_received_frame() {
        let mut a = link(A, B);
        let mut b = link(B, A);
        send(&mut a).unwrap();
        b.set_next_counter(LAST_COUNTER);
        b.send(&Destination::Peer(A), Frame { bytes: Vec::new() })
            .unwrap();
        b.inner.incoming.extend(a.inner.sent.clone());
        assert_eq!(b.poll_recv(), None);
    }
}
