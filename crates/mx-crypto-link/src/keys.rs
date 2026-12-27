//! Jeu des clés partagées actives d'un lien.

use alloc::boxed::Box;
use alloc::vec::Vec;

use aes_gcm::{Aes256Gcm, KeyInit};

use crate::epoch::Epoch;
use crate::link::LinkPeers;
use crate::psk::{subkey, KeyId, Psk};
use crate::window::{Replay, Stale};

/// Clés actives en plus de la plus récente.
const OLDER_KEYS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum KeyError {
    #[error("jeu de clés plein, numéro {} refusé", .0.get())]
    Full(KeyId),
    #[error("numéro de clé {} déjà actif", .0.get())]
    AlreadyActive(KeyId),
    #[error("numéro de clé {} inconnu", .0.get())]
    Unknown(KeyId),
    #[error("clé {} : la dernière active ne se retire pas", .0.get())]
    LastKey(KeyId),
    /// Ne se produit pas : HKDF-SHA-256 donne toujours les 32 octets demandés.
    #[error("dérivation de la sous-clé refusée")]
    Derivation,
}

/// Époque puis compteur d'une trame.
type Position = (Epoch, u32);

/// La dernière annonce du voisin qui a été suivie, et la position de la trame qui la portait.
#[derive(Clone, Copy)]
struct Announced {
    key: KeyId,
    position: Position,
}

/// Les deux sens d'une clé, à part sur le tas : déplacer ou retirer une clé ne recopie pas le
/// programme de clés, effacé là où il est à la destruction.
struct Ciphers {
    sealing: Aes256Gcm,
    opening: Aes256Gcm,
}

pub(crate) struct Key {
    pub(crate) id: KeyId,
    ciphers: Box<Ciphers>,
    replay: Replay,
    /// Plus haute position authentifiée sous cette clé.
    highest: Option<Position>,
}

impl Key {
    /// `None` si la dérivation est refusée.
    fn new(peers: LinkPeers, id: KeyId, psk: &Psk) -> Option<Self> {
        let cipher = |sender| Some(Aes256Gcm::new((&*subkey(psk, sender)?).into()));
        Some(Self {
            id,
            ciphers: Box::new(Ciphers {
                sealing: cipher(peers.local)?,
                opening: cipher(peers.neighbor)?,
            }),
            replay: Replay::default(),
            highest: None,
        })
    }

    pub(crate) fn sealing(&self) -> &Aes256Gcm {
        &self.ciphers.sealing
    }

    pub(crate) fn opening(&self) -> &Aes256Gcm {
        &self.ciphers.opening
    }

    /// Ne modifie rien, comme [`Replay::check`] sur la fenêtre de cette clé.
    pub(crate) fn check(&self, epoch: Epoch, counter: u32) -> Result<(), Stale> {
        self.replay.check(epoch, counter)
    }

    /// Retient une trame authentifiée que [`Key::check`] a admise. Vrai si elle avance la plus
    /// haute position vue sous cette clé.
    pub(crate) fn record(&mut self, epoch: Epoch, counter: u32) -> bool {
        self.replay.record(epoch, counter);
        let previous = self.highest;
        self.highest = previous.max(Some((epoch, counter)));
        self.highest != previous
    }
}

/// Une à trois clés, dans l'ordre d'ajout.
pub(crate) struct KeyRing {
    older: Vec<Key>,
    latest: Key,
    /// Une seule pour tout le lien.
    announced: Option<Announced>,
}

impl KeyRing {
    /// `None` si la dérivation est refusée.
    pub(crate) fn new(peers: LinkPeers, id: KeyId, psk: &Psk) -> Option<Self> {
        Some(Self {
            older: Vec::new(),
            latest: Key::new(peers, id, psk)?,
            announced: None,
        })
    }

    pub(crate) fn add(&mut self, peers: LinkPeers, id: KeyId, psk: &Psk) -> Result<(), KeyError> {
        if self.get(id).is_some() {
            return Err(KeyError::AlreadyActive(id));
        }
        if self.older.len() >= OLDER_KEYS {
            return Err(KeyError::Full(id));
        }
        let key = Key::new(peers, id, psk).ok_or(KeyError::Derivation)?;
        self.older.push(core::mem::replace(&mut self.latest, key));
        Ok(())
    }

    pub(crate) fn remove(&mut self, id: KeyId) -> Result<(), KeyError> {
        if self.latest.id == id {
            self.latest = self.older.pop().ok_or(KeyError::LastKey(id))?;
            return Ok(());
        }
        let count = self.older.len();
        self.older.retain(|key| key.id != id);
        if self.older.len() == count {
            return Err(KeyError::Unknown(id));
        }
        Ok(())
    }

    pub(crate) fn ids(&self) -> impl Iterator<Item = KeyId> + '_ {
        self.older.iter().chain([&self.latest]).map(|key| key.id)
    }

    pub(crate) fn get(&self, id: KeyId) -> Option<&Key> {
        self.older
            .iter()
            .chain([&self.latest])
            .find(|key| key.id == id)
    }

    pub(crate) fn get_mut(&mut self, id: KeyId) -> Option<&mut Key> {
        self.older
            .iter_mut()
            .chain([&mut self.latest])
            .find(|key| key.id == id)
    }

    pub(crate) fn latest(&self) -> KeyId {
        self.latest.id
    }

    /// Suit l'annonce d'une trame qui a avancé la position de sa clé, sauf si elle est en
    /// retard, dans la même époque, sur la trame de la dernière annonce suivie.
    pub(crate) fn follow(&mut self, latest: KeyId, epoch: Epoch, counter: u32) {
        let late = self.announced.is_some_and(|announced| {
            let (followed_epoch, followed_counter) = announced.position;
            followed_epoch == epoch && counter < followed_counter
        });
        if !late {
            self.announced = Some(Announced {
                key: latest,
                position: (epoch, counter),
            });
        }
    }

    /// La clé à utiliser pour émettre : celle que le voisin annonce si elle est active ici,
    /// sinon la plus récente d'ici.
    pub(crate) fn key_to_send(&self) -> &Key {
        self.announced
            .and_then(|announced| self.get(announced.key))
            .unwrap_or(&self.latest)
    }
}
