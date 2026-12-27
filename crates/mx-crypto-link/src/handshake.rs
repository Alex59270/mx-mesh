//! Poignée de main `Noise_XX` attestée avec un voisin, sans entrées-sorties ni horloge.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::num::NonZeroU8;

use mx_core::{Millis, NodeId, PublicKey};
use mx_crypto::{
    verify_link_attestation, LinkAttestationError, LinkPublicKey, LINK_ATTESTATION_LEN,
};
use snow::{HandshakeState, StatelessTransportState};
use zeroize::Zeroizing;

use crate::noise::{Entropy, EntropyError, NoiseIdentity};

const MESSAGE_1: u8 = 1;
const MESSAGE_2: u8 = 2;
const MESSAGE_3: u8 = 3;

/// Tailles des trois messages, octet de type compris.
const MESSAGE_1_LEN: usize = 33;
const MESSAGE_2_LEN: usize = 193;
const MESSAGE_3_LEN: usize = 161;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DelayMillis(pub u64);

/// Réglages des renvois, propres à l'hôte : le format sur le lien n'en dépend pas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct HandshakeTiming {
    /// Attente avant le premier renvoi, doublée à chaque renvoi. Nulle, chaque appel de
    /// [`Handshake::poll`] renvoie.
    pub first_retry: DelayMillis,
    /// Attente la plus longue entre deux renvois.
    pub max_retry: DelayMillis,
    /// Envois d'un même message au plus, le premier compris : la poignée de main est ensuite
    /// abandonnée.
    pub attempts: NonZeroU8,
    /// Âge sous lequel la poignée de main en attente n'est pas remplacée par une nouvelle
    /// demande du voisin. Ne vaut pas pour notre propre demande sans réponse, que la plus petite
    /// identité départage aussitôt.
    pub replace_after: DelayMillis,
}

impl Default for HandshakeTiming {
    fn default() -> Self {
        Self {
            first_retry: DelayMillis(500),
            max_retry: DelayMillis(30_000),
            attempts: NonZeroU8::MIN.saturating_add(7),
            replace_after: DelayMillis(2_000),
        }
    }
}

/// Condensé final d'une poignée de main, égal chez les deux nœuds d'une même session de lien.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionId(pub [u8; 32]);

/// Ce que l'appelant doit faire, dans l'ordre rendu.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Action {
    /// Remettre ce message de poignée de main au voisin.
    Send(Vec<u8>),
    /// La session de lien est établie : le voisin a prouvé qu'il a les clés.
    Established(SessionId),
    /// Confirmer la session de lien au voisin par une trame de données vide.
    Confirm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum HandshakeError {
    #[error("longueur inattendue : {0} o")]
    Length(usize),
    #[error("type de message inconnu : {0}")]
    UnknownType(u8),
    #[error("aucune poignée de main n'attend ce message")]
    Unexpected,
    #[error("message illisible")]
    Unreadable,
    #[error("notre demande, en attente de réponse, l'emporte sur celle du voisin")]
    OursPrevails,
    #[error("poignée de main en attente trop récente pour être remplacée")]
    TooSoon,
    #[error("attestation du voisin refusée : {0}")]
    Attestation(#[from] LinkAttestationError),
    #[error(transparent)]
    Entropy(#[from] EntropyError),
    #[error("refus de la bibliothèque Noise")]
    Internal,
}

struct Session {
    id: SessionId,
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "clés des trames de données, `#472`")
    )]
    transport: StatelessTransportState,
}

struct Established {
    session: Session,
    /// Chez le répondeur, le troisième message et l'instant de sa dernière confirmation.
    third: Option<(Vec<u8>, Millis)>,
}

/// Les 32 octets d'aléa d'une poignée de main, sur le tas : la déplacer ne les copie pas.
type Draw = Box<Zeroizing<[u8; 32]>>;

enum Step {
    /// Notre demande est partie. `draw` permet d'en reconstruire l'état après une réponse refusée.
    Offered {
        state: Box<HandshakeState>,
        draw: Draw,
    },
    /// Nous avons répondu à la demande `request`.
    Answered {
        state: Box<HandshakeState>,
        request: Vec<u8>,
    },
    /// La poignée de main, ouverte par nous sur la réponse `answer`, est finie chez nous et pas
    /// encore confirmée par le voisin.
    Completed { session: Session, answer: Vec<u8> },
}

/// La seule poignée de main en attente.
struct Pending {
    step: Step,
    sending: Sending,
}

/// Le dernier message d'une poignée de main en attente, et ses renvois.
struct Sending {
    /// Renvoyé à l'identique.
    message: Vec<u8>,
    /// Instant du premier envoi.
    since: Millis,
    /// Envois faits au titre des réglages, le premier compris.
    sends: u8,
    sent_at: Millis,
    /// Attente après `sent_at` avant le renvoi suivant.
    delay: DelayMillis,
}

/// La poignée de main d'un lien avec un seul voisin, dont la clé atteste la clé X25519 reçue.
///
/// Elle ne transporte aucune donnée et n'envoie rien elle-même : l'appelant remet les messages
/// reçus à [`receive`](Self::receive), appelle [`poll`](Self::poll) avec une heure monotone et
/// exécute les [`Action`] rendues. Une seule poignée de main est en attente à la fois ; une
/// session de lien établie n'est remplacée que par une poignée de main menée à son terme.
///
/// Le côté qui a ouvert la poignée de main attend la preuve que son voisin a les clés, portée
/// par une trame de données : les trames de données ne sont pas encore écrites (`#472`), donc ce
/// côté ne rend pour l'instant ni session de lien ni [`Action::Established`] ; il renvoie son
/// troisième message, l'abandonne et recommence.
///
/// Un message remis à l'adaptateur n'est ni parti ni arrivé pour autant, et
/// [`Action::Established`] ne dit pas que le voisin, lui, a ouvert la session de lien.
pub struct Handshake<E> {
    identity: NoiseIdentity,
    neighbor: NodeId,
    timing: HandshakeTiming,
    entropy: E,
    pending: Option<Pending>,
    established: Option<Established>,
}

impl<E> core::fmt::Debug for Handshake<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Handshake").finish_non_exhaustive()
    }
}

fn session(state: Box<HandshakeState>) -> Result<Session, HandshakeError> {
    let mut id = [0; 32];
    id.copy_from_slice(state.get_handshake_hash());
    let transport = state
        .into_stateless_transport_mode()
        .map_err(|_| HandshakeError::Internal)?;
    Ok(Session {
        id: SessionId(id),
        transport,
    })
}

fn write(
    state: &mut HandshakeState,
    kind: u8,
    payload: &[u8],
    len: usize,
) -> Result<Vec<u8>, HandshakeError> {
    let mut message = vec![kind];
    message.resize(len, 0);
    let rest = message.get_mut(1..).ok_or(HandshakeError::Internal)?;
    state
        .write_message(payload, rest)
        .map_err(|_| HandshakeError::Internal)?;
    Ok(message)
}

impl<E: Entropy> Handshake<E> {
    pub fn new(
        identity: NoiseIdentity,
        neighbor: NodeId,
        timing: HandshakeTiming,
        entropy: E,
    ) -> Self {
        Self {
            identity,
            neighbor,
            timing,
            entropy,
            pending: None,
            established: None,
        }
    }

    /// La session de lien établie, s'il y en a une.
    #[must_use]
    pub fn session(&self) -> Option<SessionId> {
        self.established.as_ref().map(|held| held.session.id)
    }

    /// La session de lien ouverte par nous que le voisin n'a pas encore confirmée.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "lue par le lien de données, `#472`")
    )]
    pub(crate) fn unconfirmed(&self) -> Option<SessionId> {
        match &self.pending.as_ref()?.step {
            Step::Completed { session, .. } => Some(session.id),
            _ => None,
        }
    }

    /// L'aléa gardé pour la demande en attente.
    #[cfg(test)]
    pub(crate) fn kept_draw(&self) -> Option<[u8; 32]> {
        match &self.pending.as_ref()?.step {
            Step::Offered { draw, .. } => Some(***draw),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn transport(&self) -> Option<&StatelessTransportState> {
        self.established
            .as_ref()
            .map(|held| &held.session.transport)
    }

    /// À appeler pour une trame de données authentifiée sous les clés de la session de lien non
    /// confirmée. `None` s'il n'y en a pas.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "appelée par le lien de données, `#472`")
    )]
    pub(crate) fn peer_confirmed(&mut self) -> Option<Action> {
        match self.pending.take() {
            Some(Pending {
                step: Step::Completed { session, .. },
                ..
            }) => {
                let id = session.id;
                self.established = Some(Established {
                    session,
                    third: None,
                });
                Some(Action::Established(id))
            }
            other => {
                self.pending = other;
                None
            }
        }
    }

    fn draw(&mut self) -> Result<Draw, HandshakeError> {
        let mut draw = Box::new(Zeroizing::new([0; 32]));
        self.entropy.fill(draw.as_mut_slice())?;
        Ok(draw)
    }

    fn start(
        &self,
        initiator: NodeId,
        responder: NodeId,
        draw: &Draw,
    ) -> Result<Box<HandshakeState>, HandshakeError> {
        self.identity
            .start(initiator, responder, Zeroizing::clone(draw))
            .ok_or(HandshakeError::Internal)
    }

    /// Notre demande et son état de départ : le même `draw` rend les mêmes octets.
    fn offer(&self, draw: Draw) -> Result<(Step, Vec<u8>), HandshakeError> {
        let mut state = self.start(self.identity.node(), self.neighbor, &draw)?;
        let message = write(&mut state, MESSAGE_1, &[], MESSAGE_1_LEN)?;
        Ok((Step::Offered { state, draw }, message))
    }

    fn wait(&mut self, now: Millis, step: Step, message: Vec<u8>) -> Vec<Action> {
        let delay = self.timing.first_retry.min(self.timing.max_retry);
        let sending = Sending {
            message: message.clone(),
            since: now,
            sends: 1,
            sent_at: now,
            delay,
        };
        self.pending = Some(Pending { step, sending });
        vec![Action::Send(message)]
    }

    /// Renvoie le message en attente quand son délai est écoulé, abandonne la poignée de main
    /// à bout d'envois, et en ouvre une quand il n'y a ni session de lien ni attente. `now` est un
    /// temps monotone.
    ///
    /// # Errors
    /// [`HandshakeError::Entropy`] si l'hôte ne donne pas d'aléa pour une nouvelle demande : une
    /// poignée de main à bout d'envois est alors déjà abandonnée, et l'appel suivant réessaie.
    /// [`HandshakeError::Internal`] ne se produit pas.
    pub fn poll(&mut self, now: Millis) -> Result<Vec<Action>, HandshakeError> {
        if let Some(Pending { sending, .. }) = &mut self.pending {
            if within(now, sending.sent_at, sending.delay) {
                return Ok(Vec::new());
            }
            if sending.sends < self.timing.attempts.get() {
                sending.sends = sending.sends.saturating_add(1);
                let doubled = DelayMillis(sending.delay.0.saturating_mul(2));
                sending.delay = doubled.min(self.timing.max_retry);
                sending.sent_at = now;
                return Ok(vec![Action::Send(sending.message.clone())]);
            }
            self.pending = None;
        }
        if self.established.is_some() {
            return Ok(Vec::new());
        }
        let draw = self.draw()?;
        let (step, message) = self.offer(draw)?;
        Ok(self.wait(now, step, message))
    }

    /// Traite un message reçu du voisin.
    ///
    /// Une demande identique à celle en attente reçoit la même réponse, et une réponse déjà
    /// traitée le même troisième message, tant que la session de lien n'est pas confirmée ; un
    /// troisième message déjà accepté est confirmé de nouveau, au plus une fois par
    /// [`HandshakeTiming::first_retry`], et sinon rend une liste vide.
    ///
    /// # Errors
    /// Une erreur ne change rien, sauf [`HandshakeError::Attestation`] sur un troisième message,
    /// qui abandonne la poignée de main en attente sans toucher à la session de lien établie. Sur
    /// un deuxième message, ce refus laisse notre demande et ses renvois en attente de la vraie
    /// réponse.
    /// [`HandshakeError::Length`] et [`HandshakeError::UnknownType`] pour un message mal formé ;
    /// [`HandshakeError::Unexpected`] si aucune poignée de main ne l'attend ;
    /// [`HandshakeError::Unreadable`] s'il ne se déchiffre pas : altéré, d'un voisin qui n'a pas
    /// la même idée des deux identités, ou réponse tardive à une demande abandonnée ou
    /// remplacée ; [`HandshakeError::OursPrevails`] et [`HandshakeError::TooSoon`] pour une
    /// demande écartée ; [`HandshakeError::Entropy`] si l'hôte ne donne pas d'aléa.
    /// [`HandshakeError::Internal`] ne se produit pas.
    pub fn receive(&mut self, now: Millis, bytes: &[u8]) -> Result<Vec<Action>, HandshakeError> {
        let Some((&kind, noise)) = bytes.split_first() else {
            return Err(HandshakeError::Length(0));
        };
        let expected = match kind {
            MESSAGE_1 => MESSAGE_1_LEN,
            MESSAGE_2 => MESSAGE_2_LEN,
            MESSAGE_3 => MESSAGE_3_LEN,
            other => return Err(HandshakeError::UnknownType(other)),
        };
        if bytes.len() != expected {
            return Err(HandshakeError::Length(bytes.len()));
        }
        match kind {
            MESSAGE_1 => self.answer(now, bytes, noise),
            MESSAGE_2 => self.complete(now, bytes, noise),
            _ => self.accept(now, bytes, noise),
        }
    }

    fn answer(
        &mut self,
        now: Millis,
        request: &[u8],
        noise: &[u8],
    ) -> Result<Vec<Action>, HandshakeError> {
        if let Some(pending) = &self.pending {
            match &pending.step {
                Step::Answered { request: seen, .. } if seen == request => {
                    return Ok(vec![Action::Send(pending.sending.message.clone())]);
                }
                Step::Offered { .. } => {
                    if self.identity.node().0 <= self.neighbor.0 {
                        return Err(HandshakeError::OursPrevails);
                    }
                }
                _ => {
                    if within(now, pending.sending.since, self.timing.replace_after) {
                        return Err(HandshakeError::TooSoon);
                    }
                }
            }
        }
        let draw = self.draw()?;
        let mut state = self.start(self.neighbor, self.identity.node(), &draw)?;
        state
            .read_message(noise, &mut [])
            .map_err(|_| HandshakeError::Unreadable)?;
        let message = write(
            &mut state,
            MESSAGE_2,
            self.identity.attestation(),
            MESSAGE_2_LEN,
        )?;
        let step = Step::Answered {
            state,
            request: request.to_vec(),
        };
        Ok(self.wait(now, step, message))
    }

    fn complete(
        &mut self,
        now: Millis,
        received: &[u8],
        noise: &[u8],
    ) -> Result<Vec<Action>, HandshakeError> {
        if let Some(Pending {
            step: Step::Completed { answer, .. },
            sending,
        }) = &self.pending
        {
            if answer == received {
                return Ok(vec![Action::Send(sending.message.clone())]);
            }
        }
        let offered = |pending: &mut Pending| matches!(pending.step, Step::Offered { .. });
        let Some(Pending {
            step: Step::Offered { mut state, draw },
            sending,
        }) = self.pending.take_if(offered)
        else {
            return Err(HandshakeError::Unexpected);
        };
        let mut attestation = [0; LINK_ATTESTATION_LEN];
        if state.read_message(noise, &mut attestation).is_err() {
            let step = Step::Offered { state, draw };
            self.pending = Some(Pending { step, sending });
            return Err(HandshakeError::Unreadable);
        }
        if let Err(refused) = self.verify(&state, &attestation) {
            // `snow` a avancé en lisant la réponse et ne revient pas en arrière.
            let (step, _) = self.offer(draw)?;
            self.pending = Some(Pending { step, sending });
            return Err(refused);
        }
        let message = write(
            &mut state,
            MESSAGE_3,
            self.identity.attestation(),
            MESSAGE_3_LEN,
        )?;
        let step = Step::Completed {
            session: session(state)?,
            answer: received.to_vec(),
        };
        Ok(self.wait(now, step, message))
    }

    fn accept(
        &mut self,
        now: Millis,
        received: &[u8],
        noise: &[u8],
    ) -> Result<Vec<Action>, HandshakeError> {
        if let Some(Established {
            third: Some((third, confirmed_at)),
            ..
        }) = &mut self.established
        {
            if third == received {
                if within(now, *confirmed_at, self.timing.first_retry) {
                    return Ok(Vec::new());
                }
                *confirmed_at = now;
                return Ok(vec![Action::Confirm]);
            }
        }
        let answered = |pending: &mut Pending| matches!(pending.step, Step::Answered { .. });
        let Some(Pending {
            step: Step::Answered { mut state, request },
            sending,
        }) = self.pending.take_if(answered)
        else {
            return Err(HandshakeError::Unexpected);
        };
        let mut attestation = [0; LINK_ATTESTATION_LEN];
        if state.read_message(noise, &mut attestation).is_err() {
            let step = Step::Answered { state, request };
            self.pending = Some(Pending { step, sending });
            return Err(HandshakeError::Unreadable);
        }
        self.verify(&state, &attestation)?;
        let session = session(state)?;
        let id = session.id;
        self.established = Some(Established {
            session,
            third: Some((received.to_vec(), now)),
        });
        Ok(vec![Action::Established(id), Action::Confirm])
    }

    /// La clé X25519 reçue doit être attestée par le voisin configuré.
    fn verify(
        &self,
        state: &HandshakeState,
        attestation: &[u8; LINK_ATTESTATION_LEN],
    ) -> Result<(), HandshakeError> {
        let remote = state.get_remote_static().ok_or(HandshakeError::Internal)?;
        let remote = <[u8; 32]>::try_from(remote).map_err(|_| HandshakeError::Internal)?;
        let neighbor = PublicKey(self.neighbor.0);
        verify_link_attestation(neighbor, LinkPublicKey(remote), attestation)
            .map_err(HandshakeError::Attestation)
    }
}

/// Vrai tant que `delay` ne s'est pas écoulé depuis `since`.
fn within(now: Millis, since: Millis, delay: DelayMillis) -> bool {
    now.0.saturating_sub(since.0) < delay.0
}

#[cfg(test)]
mod tests;
