//! Trames de données du mode `noise`, sous les clés d'une session de lien.
//!
//! Trame : type 4 (1 o), compteur (8 o, gros-boutiste), texte chiffré, sceau (16 o). Nonce de
//! Noise : le compteur. Données associées : l'octet de type.

use alloc::vec;
use alloc::vec::Vec;

use snow::StatelessTransportState;

use crate::cipher::TAG_LEN;
use crate::window::Window;

const DATA: u8 = 4;
const TYPE_LEN: usize = 1;
const COUNTER_LEN: usize = 8;
/// Octets ajoutés à un clair.
pub(crate) const OVERHEAD: usize = HEADER_LEN + TAG_LEN;
/// Le clair le plus long : un message Noise tient en 65 535 o, sceau compris.
pub(crate) const MAX_CLEAR: usize = 65_535 - TAG_LEN;
const HEADER_LEN: usize = TYPE_LEN + COUNTER_LEN;
/// `u64::MAX` est réservé par Noise.
const LAST_COUNTER: u64 = u64::MAX - 1;

/// Une trame de données reçue, pas encore authentifiée.
pub(crate) struct DataFrame<'a> {
    counter: u64,
    /// Texte chiffré puis sceau.
    sealed: &'a [u8],
}

impl<'a> DataFrame<'a> {
    pub(crate) fn parse(bytes: &'a [u8]) -> Option<Self> {
        let (&[kind], rest) = bytes.split_first_chunk()?;
        let (&counter, sealed) = rest.split_first_chunk()?;
        if kind != DATA || sealed.len() < TAG_LEN {
            return None;
        }
        Some(Self {
            counter: u64::from_be_bytes(counter),
            sealed,
        })
    }
}

/// Une trame authentifiée par des [`Keys`], avec l'avis de leur fenêtre anti-rejeu.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Opened {
    /// Son clair, vide pour une confirmation.
    New(Vec<u8>),
    /// Compteur déjà retenu, ou trop loin derrière le plus grand pour qu'on le sache.
    Replayed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SealError {
    /// Plus de compteur : ces clés n'émettront plus.
    Exhausted,
    /// Clair de plus de 65 519 o : le message Noise, sceau compris, dépasserait 65 535 o.
    TooLarge,
}

/// Les clés d'une session de lien, avec son compteur d'émission et sa fenêtre anti-rejeu.
pub(crate) struct Keys {
    transport: StatelessTransportState,
    next_counter: u64,
    window: Window,
}

impl Keys {
    pub(crate) fn new(transport: StatelessTransportState) -> Self {
        Self {
            transport,
            next_counter: 0,
            window: Window::default(),
        }
    }

    /// La trame de données qui porte `clear`, au compteur suivant. Un refus n'en consomme pas.
    pub(crate) fn seal(&mut self, clear: &[u8]) -> Result<Vec<u8>, SealError> {
        let counter = self.next_counter;
        if counter > LAST_COUNTER {
            return Err(SealError::Exhausted);
        }
        let len = HEADER_LEN
            .saturating_add(clear.len())
            .saturating_add(TAG_LEN);
        let mut frame = vec![0; len];
        let (header, sealed) = frame.split_at_mut(HEADER_LEN);
        let (kind, position) = header.split_at_mut(TYPE_LEN);
        kind.copy_from_slice(&[DATA]);
        position.copy_from_slice(&counter.to_be_bytes());
        let room = sealed.len();
        let written = self
            .transport
            .write_message_with_additional_data(counter, &[DATA], clear, sealed)
            // Le compteur, le rôle et la place sont bons : seule la taille peut être refusée.
            .map_err(|_| SealError::TooLarge)?;
        // Le chiffre rend 0 s'il n'a rien écrit, et `snow` rend cette longueur sans erreur.
        debug_assert_eq!(written, room);
        self.next_counter = counter.saturating_add(1);
        Ok(frame)
    }

    /// `None` : ces clés n'authentifient pas la trame. La fenêtre n'est consultée qu'ensuite.
    pub(crate) fn open(&self, frame: &DataFrame<'_>) -> Option<Opened> {
        let mut clear = vec![0; frame.sealed.len().saturating_sub(TAG_LEN)];
        self.transport
            .read_message_with_additional_data(frame.counter, &[DATA], frame.sealed, &mut clear)
            .ok()?;
        if !self.window.admits(frame.counter) {
            return Some(Opened::Replayed);
        }
        Some(Opened::New(clear))
    }

    /// Retient une trame que [`Keys::open`] de ces clés a rendue [`Opened::New`].
    pub(crate) fn record(&mut self, frame: &DataFrame<'_>) {
        self.window.record(frame.counter);
    }

    #[cfg(test)]
    pub(crate) fn set_next_counter(&mut self, counter: u64) {
        self.next_counter = counter;
    }

    #[cfg(test)]
    pub(crate) fn transport(&self) -> &StatelessTransportState {
        &self.transport
    }
}
