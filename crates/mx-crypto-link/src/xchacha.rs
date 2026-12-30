//! Lien XChaCha20-Poly1305 à clé partagée, sans compteur conservé d'un démarrage à l'autre.
//!
//! Trame : identifiant de clé (1 o), préfixe (16 o), compteur (8 o, gros-boutiste), texte
//! chiffré, sceau (16 o). Nonce : préfixe puis compteur. Données associées : l'octet
//! d'identifiant de clé puis le `NodeId` du destinataire.

use chacha20poly1305::{AeadInOut, KeyInit, XChaCha20Poly1305};
use mx_core::{Millis, NodeId};
use mx_ports::{Destination, Frame, ReleasedBytes, Transport, TransportError};

use crate::budget::{mx_budget, LinkBudget, Overhead};
use crate::keys::KeyError;
use crate::link::{LinkPeers, LinkStats, OpenError};
use crate::noise::Entropy;
use crate::openings::{Openings, Prefix};
use crate::pace::PacedTransport;
use crate::psk::{KeyId, Psk, ALGORITHM_XCHACHA20_POLY1305};
use crate::psk_link::{PskLink, Suite, TAG};
use crate::window::Stale;

/// Identifiant de clé, préfixe, compteur et sceau.
pub const XCHACHA_OVERHEAD: Overhead = Overhead(41);

/// Lien chiffré vers un seul voisin, pour un nœud sans stockage fiable : un préfixe tiré au
/// hasard à l'ouverture tient la place de l'époque d'[`AeadPskLink`](crate::AeadPskLink).
///
/// Les clés, leur rotation, la clé d'émission, l'annonce et les essais suivent les règles
/// d'[`AeadPskLink`](crate::AeadPskLink) ; une « ouverture » est ici un préfixe. Les deux modes ne
/// se lisent pas, même avec la même PSK.
///
/// Pour chaque clé, l'anti-rejeu garde une fenêtre de 128 compteurs pour chacune des 4 ouvertures
/// du voisin authentifiées le plus récemment, et le plus haut compteur de 64 autres, soit moins de
/// 2 Ko de tas : un voisin redémarré est accepté aussitôt.
///
/// **L'aléa donné à [`open`](Self::open) ne doit jamais se répéter sous la même PSK, redémarrage
/// compris : un préfixe répété réemploie des nonces, et la confidentialité est perdue.**
///
/// Limites :
/// - **rejeu au-delà de 68 ouvertures.** Une fois que le voisin a dépassé 68 ouvertures sous une
///   même clé, ses trames enregistrées peuvent être acceptées de nouveau, et plus d'une fois, celles
///   de l'ouverture en cours comprises. Ses trames neuves restent lues. Changer de clé y met fin :
///   ajouter la neuve sur chaque nœud, puis **retirer** l'ancienne ;
/// - le récepteur ne garde rien d'un démarrage à l'autre : après le sien, une ancienne trame peut
///   être acceptée une seconde fois ;
/// - les préfixes n'ayant pas d'ordre, une trame jamais reçue d'une ouverture antérieure du voisin
///   est acceptée, et peut faire redescendre l'annonce jusqu'à sa trame suivante. Retirer
///   l'ancienne clé y met fin ;
/// - sur un lien à sens unique, l'émetteur qui a plusieurs clés continue les essais : un voisin qui
///   n'a que la plus récente refuse une trame sur 4 ;
/// - si chacun a une clé neuve que l'autre n'a pas, le lien peut rester sur une clé commune plus
///   ancienne que la plus récente commune, jusqu'à la rotation suivante ;
/// - toute clé active peut servir, et un tiers qui coupe la réception provoque des essais : seul
///   le retrait d'une clé garantit qu'elle ne sert plus ;
/// - une PSK retirée ne doit jamais être remise sur le lien, sous ce numéro ou un autre ;
/// - en mémoire peuvent rester, après chaque trame, l'état de Poly1305 et, sur la pile, la clé que
///   XChaCha20 dérive de la sous-clé et du préfixe, en plus des copies de la sous-clé et de la PSK
///   que laisse aussi le mode AES-256-GCM.
///
/// [`Transport::send`] rend la réponse du lien interne : son `Ok` ne garantit ni le départ ni
/// l'arrivée de la trame, ni que le voisin possède la clé utilisée. Une trame reçue et refusée est
/// écartée sans erreur, et comptée dans [`LinkStats`].
pub struct XChaChaPskLink<T> {
    core: PskLink<T, XChaCha>,
}

impl<T> core::fmt::Debug for XChaChaPskLink<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut shown = f.debug_struct("XChaChaPskLink");
        self.core.fields(&mut shown);
        shown.finish_non_exhaustive()
    }
}

impl<T: Transport> XChaChaPskLink<T> {
    /// Ouvre le lien en tirant son préfixe, une fois pour toute l'ouverture. Rien n'est échangé
    /// avec le voisin.
    ///
    /// # Errors
    /// [`OpenError::SelfNeighbor`] si le voisin de `peers` est son nœud local, avant tout autre
    /// contrôle et sans tirer d'aléa ; [`OpenError::Budget`] si le budget du lien interne moins
    /// [`XCHACHA_OVERHEAD`] est sous [`crate::MIN_BUDGET`], sans tirer d'aléa ;
    /// [`OpenError::Entropy`] si l'hôte n'en donne pas ; [`OpenError::Derivation`] ne se produit
    /// pas. `inner` est alors détruit, sans qu'aucune trame ait été émise.
    pub fn open(
        inner: T,
        peers: LinkPeers,
        key_id: KeyId,
        psk: &Psk,
        inner_budget: LinkBudget,
        entropy: &mut impl Entropy,
    ) -> Result<Self, OpenError> {
        if peers.neighbor == peers.local {
            return Err(OpenError::SelfNeighbor);
        }
        let budget = mx_budget(inner_budget, XCHACHA_OVERHEAD)?;
        let mut prefix = Prefix::default();
        entropy.fill(&mut prefix)?;
        let core =
            PskLink::new(inner, peers, key_id, psk, budget, prefix).ok_or(OpenError::Derivation)?;
        Ok(Self { core })
    }

    /// Ajoute une clé, qui devient la plus récente. Le préfixe et le compteur ne changent pas.
    ///
    /// Une PSK retirée de ce lien ne doit jamais y être remise, sous ce numéro ou un autre : sa
    /// mémoire anti-rejeu serait neuve et d'anciennes trames seraient acceptées une seconde fois.
    ///
    /// Ne redonner un numéro qu'une fois l'ancienne PSK retirée de tous les nœuds, sinon un sens du
    /// lien peut rester muet, même avec une clé commune : le voisin, qui lit nos trames, n'en essaie
    /// pas d'autre.
    ///
    /// # Errors
    /// [`KeyError::AlreadyActive`] si le numéro est actif, quelle que soit la PSK ;
    /// [`KeyError::Full`] si trois clés le sont déjà ; [`KeyError::Derivation`] ne se produit
    /// pas. Le jeu est alors inchangé.
    pub fn add_key(&mut self, id: KeyId, psk: &Psk) -> Result<(), KeyError> {
        self.core.add_key(id, psk)
    }

    /// Retire et efface une clé : ses trames, y compris déjà en route, sont refusées dès l'appel.
    ///
    /// # Errors
    /// [`KeyError::Unknown`] si le numéro n'est pas actif, [`KeyError::LastKey`] si c'est la
    /// seule clé. Le jeu est alors inchangé.
    pub fn remove_key(&mut self, id: KeyId) -> Result<(), KeyError> {
        self.core.remove_key(id)
    }

    /// Les numéros actifs, du premier ajouté au plus récent.
    pub fn key_ids(&self) -> impl Iterator<Item = KeyId> + '_ {
        self.core.key_ids()
    }

    /// Taille maximale d'une trame mx sur ce lien, à passer au moteur.
    #[must_use]
    pub fn budget(&self) -> LinkBudget {
        self.core.budget()
    }

    #[must_use]
    pub fn stats(&self) -> LinkStats {
        self.core.stats()
    }

    #[must_use]
    pub fn inner(&self) -> &T {
        &self.core.inner
    }
}

impl<T: PacedTransport> XChaChaPskLink<T> {
    /// Octets de trames mx à passer au moteur : ceux que le lien interne a écoulés, surcoûts
    /// retirés. À appeler à chaque tour de boucle : les trames refusées avant le lien interne
    /// sont comptées ici, même quand il n'a rien écoulé.
    pub fn release(&mut self, now: Millis) -> ReleasedBytes {
        self.core.release(now)
    }
}

impl<T: Transport> Transport for XChaChaPskLink<T> {
    /// Octets de trames mx, comme [`release`](Self::release), à partir de ce que le lien interne
    /// annonce. Un seul des deux se sert, pas les deux.
    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        self.core.poll_released(now)
    }

    /// `Closed` une fois le compteur de 8 o épuisé, et plus rien n'est alors reçu : l'hôte rouvre
    /// un lien, qui tire un autre préfixe. Si le lien interne échoue, le compteur est consommé
    /// quand même.
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.core.send(to, frame)
    }

    /// `None` : rien à rendre maintenant. Le lien interne est vide, ou
    /// [`MAX_DISCARDS_PER_POLL`](crate::MAX_DISCARDS_PER_POLL) trames ont été écartées et
    /// d'autres peuvent attendre, ou le lien est fermé.
    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.core.poll_recv()
    }
}

/// XChaCha20-Poly1305 : en tête, préfixe sur 16 o et compteur sur 8 o.
pub(crate) struct XChaCha;

impl Suite for XChaCha {
    const ALGORITHM: u8 = ALGORITHM_XCHACHA20_POLY1305;
    const OVERHEAD: Overhead = XCHACHA_OVERHEAD;
    const FIRST: u64 = 0;

    type Opening = Prefix;
    type Counter = u64;
    type Head = [u8; 24];
    type Cipher = XChaCha20Poly1305;
    type Window = Openings;

    fn next(counter: u64) -> Option<u64> {
        counter.checked_add(1)
    }

    fn cipher(key: &[u8; 32]) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(key.into())
    }

    fn head(prefix: Prefix, counter: u64) -> [u8; 24] {
        let mut head = [0; 24];
        let bytes = prefix.into_iter().chain(counter.to_be_bytes());
        for (slot, byte) in head.iter_mut().zip(bytes) {
            *slot = byte;
        }
        head
    }

    fn parse(head: [u8; 24]) -> (Prefix, u64) {
        let mut prefix = Prefix::default();
        let mut counter = [0; 8];
        let slots = prefix.iter_mut().chain(counter.iter_mut());
        for (slot, byte) in slots.zip(head) {
            *slot = byte;
        }
        (prefix, u64::from_be_bytes(counter))
    }

    fn seal(
        cipher: &XChaCha20Poly1305,
        head: [u8; 24],
        aad: &[u8],
        body: &mut [u8],
    ) -> Option<[u8; TAG]> {
        cipher
            .encrypt_inout_detached(&head.into(), aad, body.into())
            .ok()
            .map(Into::into)
    }

    fn open(
        cipher: &XChaCha20Poly1305,
        head: [u8; 24],
        aad: &[u8],
        body: &mut [u8],
        tag: [u8; TAG],
    ) -> bool {
        cipher
            .decrypt_inout_detached(&head.into(), aad, body.into(), &tag.into())
            .is_ok()
    }

    fn check(openings: &Openings, prefix: Prefix, counter: u64) -> Result<(), Stale> {
        if openings.admits(prefix, counter) {
            Ok(())
        } else {
            Err(Stale::Replayed)
        }
    }

    fn record(openings: &mut Openings, prefix: Prefix, counter: u64) -> bool {
        openings.record(prefix, counter)
    }
}

#[cfg(test)]
mod tests {
    use alloc::collections::VecDeque;
    use alloc::vec::Vec;

    use super::*;
    use crate::noise::EntropyError;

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

    struct Counting;

    impl Entropy for Counting {
        fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
            for (slot, value) in dest.iter_mut().zip(0x10..) {
                *slot = value;
            }
            Ok(())
        }
    }

    fn link(local: NodeId, neighbor: NodeId) -> XChaChaPskLink<Pipe> {
        let mut psk = [0; 32];
        for (slot, value) in psk.iter_mut().zip(0..) {
            *slot = value;
        }
        XChaChaPskLink::open(
            Pipe::default(),
            LinkPeers { local, neighbor },
            KeyId::try_from(5).unwrap(),
            &Psk::new(psk),
            LinkBudget(1_232),
            &mut Counting,
        )
        .unwrap()
    }

    fn send(link: &mut XChaChaPskLink<Pipe>) -> Result<(), TransportError> {
        let frame = Frame {
            bytes: b"mx link reference frame".to_vec(),
        };
        link.send(&Destination::Peer(B), frame)
    }

    /// Octets calculés par `vecteurs/aead_psk.py`.
    fn reference(counter: u64, sealed: [u8; 39]) -> Vec<u8> {
        let mut frame = alloc::vec![0x55];
        frame.extend(0x10..0x20);
        frame.extend(counter.to_be_bytes());
        frame.extend(sealed);
        frame
    }

    const AT_0: [u8; 39] = [
        0xca, 0xb5, 0x65, 0x11, 0xaf, 0x3c, 0xe5, 0xab, 0x6c, 0x7a, 0x1d, 0x58, 0x7b, 0x8f, 0x9a,
        0x27, 0x99, 0x70, 0xa4, 0x14, 0xda, 0x7e, 0xc3, 0xdd, 0xdf, 0xa3, 0x78, 0x56, 0x48, 0xb9,
        0x88, 0x28, 0x61, 0x3b, 0xc2, 0x60, 0x93, 0x79, 0xd4,
    ];
    const AT_1: [u8; 39] = [
        0x1e, 0x11, 0x28, 0x68, 0x36, 0x88, 0x72, 0x00, 0x4a, 0x52, 0xcf, 0xe1, 0x19, 0x37, 0x87,
        0x83, 0x5f, 0x2e, 0x39, 0xe2, 0x4e, 0x52, 0x24, 0x65, 0xe0, 0x72, 0x62, 0x99, 0xb9, 0xc1,
        0xa0, 0x73, 0x5a, 0x0a, 0x5e, 0xad, 0x45, 0x8c, 0x38,
    ];
    const AT_0102030405060708: [u8; 39] = [
        0x1e, 0xc0, 0xc3, 0xe4, 0xdf, 0x46, 0xce, 0x8a, 0x22, 0x23, 0x4d, 0xe0, 0xbf, 0x2b, 0x11,
        0x0a, 0x45, 0xe8, 0x18, 0xe4, 0xc7, 0x34, 0x32, 0x4a, 0xf7, 0xc5, 0xe4, 0xdd, 0xa2, 0xf7,
        0x9a, 0x16, 0x89, 0x60, 0xd0, 0xf9, 0x1e, 0xc8, 0x91,
    ];
    const AT_LAST_COUNTER: [u8; 39] = [
        0x76, 0xe5, 0x05, 0xdb, 0xfd, 0xf1, 0x8d, 0xf1, 0x67, 0x81, 0xcf, 0x1d, 0xc7, 0x43, 0x29,
        0x50, 0xfa, 0xf7, 0x97, 0x2c, 0x0f, 0xb6, 0x2a, 0xd4, 0xce, 0x4b, 0x6a, 0xbd, 0x00, 0xb5,
        0x42, 0xd7, 0xe6, 0x98, 0x0e, 0xcb, 0xce, 0x3b, 0x23,
    ];

    #[test]
    fn whole_frames_match_the_reference_vectors() {
        let mut a = link(A, B);
        send(&mut a).unwrap();
        send(&mut a).unwrap();
        a.core.next_counter = Some(0x0102_0304_0506_0708);
        send(&mut a).unwrap();
        assert_eq!(
            a.core.inner.sent,
            [
                reference(0, AT_0),
                reference(1, AT_1),
                reference(0x0102_0304_0506_0708, AT_0102030405060708),
            ]
        );
    }

    #[test]
    fn the_last_counter_is_used_then_the_link_stays_closed() {
        let mut a = link(A, B);
        a.core.next_counter = Some(u64::MAX);
        assert_eq!(send(&mut a), Ok(()));
        for _ in 0..3 {
            assert_eq!(send(&mut a), Err(TransportError::Closed));
        }
        assert_eq!(a.core.inner.sent, [reference(u64::MAX, AT_LAST_COUNTER)]);
    }

    #[test]
    fn a_closed_link_renders_no_received_frame() {
        let mut a = link(A, B);
        let mut b = link(B, A);
        send(&mut a).unwrap();
        b.core.next_counter = Some(u64::MAX);
        b.send(&Destination::Peer(A), Frame { bytes: Vec::new() })
            .unwrap();
        b.core.inner.incoming.extend(a.core.inner.sent.clone());
        assert_eq!(b.poll_recv(), None);
    }

    #[test]
    fn the_cipher_erases_its_key_when_dropped() {
        fn erases<T: zeroize::ZeroizeOnDrop>() {}
        erases::<XChaCha20Poly1305>();
    }
}
