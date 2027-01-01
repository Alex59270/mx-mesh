//! Lien du mode `noise` : la poignée de main et les trames de données derrière le port
//! [`Transport`].

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use mx_core::{Millis, NodeId};
use mx_ports::{
    Destination, Frame, LinkChange, ReleasedBytes, SessionTransport, Transport, TransportError,
};

use crate::budget::{mx_budget, BudgetTooSmall, LinkBudget, Overhead};
use crate::credit::Credit;
use crate::frame::{DataFrame, Keys, Opened, MAX_CLEAR, OVERHEAD};
use crate::handshake::{
    is_message, is_request, Action, DelayMillis, FrameKind, Handshake, HandshakeError,
    HandshakeTiming, SessionId,
};
use crate::link::{LinkStats, MAX_DISCARDS_PER_POLL};
use crate::noise::{Entropy, NoiseIdentity};
use crate::pace::PacedTransport;

/// Type, compteur et sceau.
pub const NOISE_OVERHEAD: Overhead = Overhead(OVERHEAD);

/// Essais d'ouverture d'une trame de données sous les clés d'une session de lien, réussis ou non,
/// au plus par appel de `poll_recv`.
pub const MAX_OPENINGS_PER_POLL: usize = 64;

/// Sessions de lien tenues au plus : établie, non confirmée et remplacée.
const HELD_SESSIONS: usize = 3;

/// Ce que l'hôte doit apprendre de la session de lien.
///
/// Une fermeture suit toujours l'ouverture, le remplacement ou le renouvellement de la même
/// session de lien.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkEvent {
    /// Le voisin a prouvé qu'il a eu les clés, et aucune session de lien n'était établie.
    Opened(SessionId),
    /// De même, à la place d'une session de lien établie, qui n'émet plus et qui était trop jeune
    /// pour un renouvellement : le voisin a pu redémarrer. L'hôte le relaie comme une fermeture
    /// suivie d'une ouverture : sinon son moteur peut ne rien émettre sous la
    /// nouvelle session de lien avant que le voisin ne l'abandonne.
    Replaced {
        previous: SessionId,
        session: SessionId,
        /// Temps écoulé depuis l'établissement de la session remplacée. Sous-estimé, jusqu'à
        /// zéro, si l'heure a reculé depuis.
        age: DelayMillis,
    },
    /// La session de lien est fermée et aucune n'est établie.
    Closed(SessionId),
    /// Une session de lien remplace l'établie, assez âgée pour un renouvellement
    /// ([`HandshakeTiming::renew_after`]). L'hôte ne le relaie ni en fermeture ni en ouverture :
    /// il signale à son moteur le retour du lien. Un voisin qui redémarre aussi tard est annoncé
    /// de la même façon.
    Renewed {
        previous: SessionId,
        session: SessionId,
        /// Comme dans [`Self::Replaced`].
        age: DelayMillis,
    },
}

/// La session de lien que détruit un remplacement : son identifiant et son établissement.
type Replaced = Option<(SessionId, Millis)>;

/// Sous quelles clés une trame de données a été authentifiée.
#[derive(Debug, Clone, Copy)]
enum Under {
    Established,
    Unconfirmed,
    Previous,
}

/// La suite d'une trame traitée.
enum Next {
    /// La trame mx à rendre.
    Deliver(Vec<u8>),
    /// Ne plus lire avant l'appel suivant.
    Stop,
    Continue,
}

/// Lien chiffré du mode `noise` vers un seul voisin : toute autre destination, diffusion
/// comprise, est `Unreachable`.
///
/// Il ne lit ni n'émet rien tant que l'hôte ne le pilote pas. À chaque tour de boucle :
///
/// 1. lire : au plus N appels de [`Transport::poll_recv`], les événements
///    ([`poll_event`](Self::poll_event)) étant retirés au fur et à mesure ; s'arrêter plus tôt
///    quand rien ne vient et que [`more_to_read`](Self::more_to_read) est faux ;
/// 2. appeler [`poll`](Self::poll) avec une heure monotone, même si `more_to_read` reste vrai ;
/// 3. faire le tour du moteur puis, en dernier, lui rendre les octets de
///    [`release`](Self::release), ceux des trames refusées pendant ce tour compris.
///
/// N borne le tour sous un afflux : quelques dizaines, choisies par l'hôte
/// (`docs/INTEGRATION.md`). Un appel fait au plus [`MAX_OPENINGS_PER_POLL`] ouvertures et traite
/// au plus un message de poignée de main.
///
/// Lire d'abord, sauf au tout premier tour : sinon une preuve déjà reçue peut arriver après
/// l'abandon de la session de lien qu'elle prouvait. La borne laisse ce cas possible sous un
/// afflux, la preuve attendant encore dans la file.
///
/// Les trames ne partent que sous la session de lien établie, qui sert aussi pendant une nouvelle
/// poignée de main, dont celle du renouvellement ([`HandshakeTiming::renew_after`]). La session
/// remplacée reste lisible un temps borné ; les trames arrivées après sont perdues, et le moteur
/// les rattrape avec sa réconciliation.
///
/// **Deux manquements peuvent bloquer le lien sans erreur** (`docs/INTEGRATION.md`) : ne pas
/// relayer un [`LinkEvent::Replaced`] en `LinkDown` puis `LinkUp`, et un lien interne qui ne
/// compte pas ce qu'il perd dans [`PacedTransport::released`].
///
/// L'aléa d'[`Entropy`] ne doit jamais se répéter, redémarrage compris.
///
/// [`Transport::send`] rend la réponse du lien interne : son `Ok` ne garantit ni le départ ni
/// l'arrivée de la trame. Il vaut aussi pour une trame mx vide, qui **n'est pas émise** : elle
/// passerait pour une confirmation. Une trame reçue et refusée est écartée sans erreur, et comptée
/// dans [`LinkStats`].
pub struct NoiseLink<T, E> {
    inner: T,
    neighbor: NodeId,
    handshake: Handshake<E>,
    budget: LinkBudget,
    /// L'heure du dernier [`NoiseLink::poll`].
    now: Option<Millis>,
    /// Deux au plus : rien n'est lu tant qu'il en reste un, et après lui seule une fermeture
    /// peut venir.
    events: VecDeque<LinkEvent>,
    /// La trame qui a confirmé la session de lien, gardée jusqu'au retrait de l'événement.
    held: Option<Vec<u8>>,
    /// Le dernier appel de `poll_recv` s'est arrêté avant d'avoir vidé le lien interne.
    more: bool,
    /// Compteurs de la session de lien épuisés.
    exhausted: bool,
    /// Fermé par l'hôte : rien n'est mené, et tout ce qui est lu est jeté.
    closed: bool,
    credit: Credit,
    /// Le crédit est rendu par `poll_released` : rien n'en est plus oublié.
    announcing: bool,
    stats: LinkStats,
}

impl<T, E> core::fmt::Debug for NoiseLink<T, E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NoiseLink")
            .field("neighbor", &self.neighbor)
            .field("budget", &self.budget)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl<T: Transport, E: Entropy> NoiseLink<T, E> {
    /// Rien n'est échangé avec le voisin avant le premier [`NoiseLink::poll`].
    ///
    /// # Errors
    /// [`BudgetTooSmall`] si le budget du lien interne moins [`NOISE_OVERHEAD`] est sous
    /// [`crate::MIN_BUDGET`]. `inner` est alors détruit, sans qu'aucune trame ait été émise.
    pub fn open(
        inner: T,
        identity: NoiseIdentity,
        neighbor: NodeId,
        timing: HandshakeTiming,
        entropy: E,
        inner_budget: LinkBudget,
    ) -> Result<Self, BudgetTooSmall> {
        let budget = mx_budget(inner_budget, NOISE_OVERHEAD)?;
        Ok(Self {
            inner,
            neighbor,
            handshake: Handshake::new(identity, neighbor, timing, entropy),
            budget: budget.min(LinkBudget(MAX_CLEAR)),
            now: None,
            events: VecDeque::new(),
            held: None,
            more: false,
            exhausted: false,
            closed: false,
            credit: Credit::default(),
            announcing: false,
            stats: LinkStats::default(),
        })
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

    /// La session de lien établie, s'il y en a une.
    #[must_use]
    pub fn session(&self) -> Option<SessionId> {
        self.handshake.session()
    }

    /// Vrai quand le dernier appel de `poll_recv` s'est arrêté à une de ses bornes et que des
    /// trames attendent peut-être encore. Faux tant qu'un événement n'est pas retiré, et sur un
    /// lien épuisé.
    #[must_use]
    pub fn more_to_read(&self) -> bool {
        self.more && !self.exhausted && self.events.is_empty()
    }

    /// Le plus ancien événement pas encore retiré.
    ///
    /// **L'hôte relaie tout remplacement, hors renouvellement ([`LinkEvent::Renewed`]), à son
    /// moteur en `LinkDown` puis `LinkUp`, sinon le lien peut se bloquer sans erreur** : au
    /// retrait d'un événement, les octets mx remis ou refusés jusque-là ne seront plus rendus par
    /// [`release`](Self::release), le crédit du moteur repartant au maximum à `LinkUp`. Un
    /// renouvellement ne se relaie pas ainsi et les octets restent dus. Pour la même raison le
    /// lien interne compte aussi ce qu'il perd, comme le demande [`PacedTransport::released`].
    ///
    /// Rien n'est oublié une fois [`Transport::poll_released`] appelé : un hôte qui ne peut pas
    /// relayer un remplacement, la façade `matrix`, reste ainsi débloqué.
    pub fn poll_event(&mut self) -> Option<LinkEvent> {
        let event = self.events.pop_front()?;
        // Le moteur ne repart pas d'un crédit plein à un renouvellement.
        if !self.announcing && !matches!(event, LinkEvent::Renewed { .. }) {
            self.credit.forget();
        }
        Some(event)
    }

    /// Mène la poignée de main : renvois, abandons et nouvelles demandes. `now` est un temps
    /// monotone, que le lien garde pour les trames lues jusqu'à l'appel suivant.
    ///
    /// Sur un lien au compteur d'envoi épuisé, rien n'est mené ni effacé : il garde ses clés
    /// jusqu'à sa destruction ou sa fermeture ([`SessionTransport::close`]). Sur un lien fermé,
    /// rien n'est mené non plus.
    ///
    /// # Errors
    /// [`HandshakeError::Entropy`] si l'hôte ne donne pas d'aléa pour une nouvelle demande :
    /// l'appel suivant réessaie. [`HandshakeError::Internal`] ne se produit pas. `Ok` ne dit ni
    /// qu'un message est parti, ni qu'une session de lien est ouverte.
    pub fn poll(&mut self, now: Millis) -> Result<(), HandshakeError> {
        self.now = Some(now);
        if !self.exhausted && !self.closed {
            let actions = self.handshake.poll(now)?;
            self.act(now, None, actions);
        }
        Ok(())
    }

    /// Remet au lien interne une trame qui porte `len` octets mx.
    fn hand(&mut self, len: usize, bytes: Vec<u8>) -> Result<(), TransportError> {
        self.credit.handed(len, bytes.len().saturating_sub(len));
        self.inner
            .send(&Destination::Peer(self.neighbor), Frame { bytes })
    }

    /// Exécute les actions de la poignée de main. Une erreur du lien interne n'est pas remontée :
    /// le renvoi s'en charge.
    fn act(&mut self, now: Millis, replaced: Replaced, actions: impl IntoIterator<Item = Action>) {
        for action in actions {
            match action {
                Action::Send(message) => drop(self.hand(0, message)),
                Action::Established(session) => {
                    let event = match replaced {
                        Some((previous, since)) => {
                            let age = DelayMillis(now.0.saturating_sub(since.0));
                            if self.handshake.is_renewal(age) {
                                LinkEvent::Renewed {
                                    previous,
                                    session,
                                    age,
                                }
                            } else {
                                LinkEvent::Replaced {
                                    previous,
                                    session,
                                    age,
                                }
                            }
                        }
                        None => LinkEvent::Opened(session),
                    };
                    self.events.push_back(event);
                }
                Action::Confirm => {
                    let empty = self.handshake.keys().map(|keys| keys.seal(&[]));
                    if let Some(Ok(frame)) = empty {
                        drop(self.hand(0, frame));
                    }
                }
                Action::Closed(session) => {
                    // Une trame n'est gardée que d'une session de lien prouvée, qui ne se ferme
                    // pas : l'effacement ne fait que le garantir ici.
                    self.held = None;
                    self.events.push_back(LinkEvent::Closed(session));
                }
            }
        }
    }

    fn receive(&mut self, now: Millis, peer: NodeId, bytes: &[u8], openings: &mut usize) -> Next {
        if peer != self.neighbor {
            count(&mut self.stats.foreign_peer);
            Next::Continue
        } else if bytes.first().is_some_and(|&kind| is_message(kind)) {
            self.message(now, bytes)
        } else {
            self.data(now, bytes, openings)
        }
    }

    fn message(&mut self, now: Millis, bytes: &[u8]) -> Next {
        let replaced = self.handshake.opened_at();
        match self.handshake.receive(now, bytes) {
            // Écarté à sa taille, avant tout calcul.
            Err(HandshakeError::Length(_)) => {
                count(&mut self.stats.malformed);
                Next::Continue
            }
            Err(_) => {
                count(&mut self.stats.refused_handshake);
                Next::Stop
            }
            Ok(actions) => {
                // Une demande acceptée rend toujours sa réponse.
                if bytes.first().is_some_and(|&kind| is_request(kind)) {
                    count(&mut self.stats.answered_requests);
                }
                self.act(now, replaced, actions);
                Next::Stop
            }
        }
    }

    /// La première session de lien tenue dont les clés authentifient la trame, et ce qu'en dit sa
    /// propre fenêtre.
    fn authenticate(
        &mut self,
        now: Millis,
        frame: &DataFrame<'_>,
        openings: &mut usize,
    ) -> Option<(Under, Opened)> {
        [Under::Established, Under::Unconfirmed, Under::Previous]
            .into_iter()
            .find_map(|under| {
                let keys = self.keys(now, under)?;
                *openings = openings.saturating_add(1);
                Some((under, keys.open(frame)?))
            })
    }

    fn keys(&mut self, now: Millis, under: Under) -> Option<&mut Keys> {
        match under {
            Under::Established => self.handshake.keys(),
            Under::Unconfirmed => self.handshake.unconfirmed_keys(),
            Under::Previous => self.handshake.previous_keys(now),
        }
    }

    fn record(&mut self, now: Millis, under: Under, frame: &DataFrame<'_>) {
        if let Some(keys) = self.keys(now, under) {
            keys.record(frame);
        }
    }

    fn data(&mut self, now: Millis, bytes: &[u8], openings: &mut usize) -> Next {
        let Some(frame) = DataFrame::parse(bytes) else {
            count(&mut self.stats.malformed);
            return Next::Continue;
        };
        let Some((under, opened)) = self.authenticate(now, &frame, openings) else {
            count(&mut self.stats.unauthenticated);
            // Sans aléa, rien ne change : la trame illisible suivante réessaie.
            if let Ok(actions) = self.handshake.unreadable_frame(now) {
                self.act(now, None, actions);
            }
            return Next::Continue;
        };
        let Opened::New(clear) = opened else {
            count(&mut self.stats.replayed);
            return Next::Continue;
        };
        let kind = if clear.is_empty() {
            FrameKind::Confirmation
        } else {
            FrameKind::Data
        };
        match under {
            Under::Established => {
                self.record(now, under, &frame);
                self.handshake.session_proven(now, kind);
            }
            // Lue seulement : elle ne prouve pas la session de lien établie.
            Under::Previous => self.record(now, under, &frame),
            Under::Unconfirmed => {
                let replaced = self.handshake.opened_at();
                let Ok(established) = self.handshake.peer_confirmed(now, kind) else {
                    count(&mut self.stats.refused_handshake);
                    return Next::Continue;
                };
                self.record(now, Under::Established, &frame);
                self.act(now, replaced, established);
                self.held = Some(clear).filter(|clear| !clear.is_empty());
                return Next::Stop;
            }
        }
        if clear.is_empty() {
            Next::Continue
        } else {
            Next::Deliver(clear)
        }
    }
}

fn count(counter: &mut u64) {
    *counter = counter.saturating_add(1);
}

impl<T: PacedTransport, E: Entropy> NoiseLink<T, E> {
    /// Octets de trames mx à passer au moteur : ceux que le lien interne a écoulés, surcoûts,
    /// messages de poignée de main et trames vides retirés, et sans ceux remis avant le dernier
    /// événement retiré ([`poll_event`](Self::poll_event)) autre qu'un renouvellement, ou avant
    /// la dernière fermeture ([`SessionTransport::close`]). Ceux des trames que `send` a refusées
    /// sans les remettre au lien interne sont rendus aussi, sauf refus antérieur à un tel
    /// événement ou à une telle fermeture. À appeler à chaque tour de boucle.
    pub fn release(&mut self, now: Millis) -> ReleasedBytes {
        let drained = self.inner.released(now);
        ReleasedBytes(self.credit.release(drained.0))
    }
}

impl<T: Transport, E: Entropy> Transport for NoiseLink<T, E> {
    /// Comme [`release`](Self::release), à partir de ce que le lien interne annonce, mais les
    /// octets remis avant un remplacement sont annoncés aussi : un moteur qui l'a relayé plafonne
    /// ce trop-rendu à son crédit. Le premier appel doit précéder le premier retrait
    /// d'événement. Un seul des deux se sert, pas les deux.
    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        self.announcing = true;
        let drained = self
            .inner
            .poll_released(now)
            .map_or(0, |(_, bytes)| bytes.0);
        let bytes = self.credit.release(drained);
        (bytes > 0).then_some((self.neighbor, ReleasedBytes(bytes)))
    }

    /// `Unreachable` sans session de lien établie, lien fermé compris, sans rien mettre en file.
    /// `Closed` une fois les compteurs de la session de lien épuisés : le lien n'émet ni ne lit
    /// plus rien, et l'hôte le ferme puis le rouvre. Un lien ainsi épuisé garde ses clés jusqu'à
    /// sa fermeture ou sa destruction.
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        let (len, max) = (frame.bytes.len(), self.budget.0);
        let refusal = if self.exhausted {
            TransportError::Closed
        } else if *to != Destination::Peer(self.neighbor) {
            TransportError::Unreachable
        } else if len > max {
            TransportError::FrameTooLarge { len, max }
        } else if let Some(keys) = self.handshake.keys() {
            if len == 0 {
                return Ok(());
            }
            // Le budget exclut un clair trop long : seuls les compteurs peuvent manquer.
            if let Ok(sealed) = keys.seal(&frame.bytes) {
                return self.hand(len, sealed);
            }
            self.exhausted = true;
            TransportError::Closed
        } else {
            TransportError::Unreachable
        };
        self.credit.refused(len);
        Err(refusal)
    }

    /// Ne reçoit pas l'heure : les trames sont datées du dernier [`NoiseLink::poll`], et rien
    /// n'est lu avant le premier. Un lien fermé lit et jette tout, [`MAX_DISCARDS_PER_POLL`]
    /// trames au plus par appel, sans les compter dans [`LinkStats`]. Un message de poignée de
    /// main au plus est traité par appel.
    ///
    /// `None` : rien à rendre maintenant. Le lien interne est vide ; un événement attend d'être
    /// retiré, et rien n'est alors lu, le lien interne gardant les trames dans la limite de sa
    /// propre file ; ou une borne est atteinte, ce que [`NoiseLink::more_to_read`] dit.
    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        if self.closed {
            self.more = (0..MAX_DISCARDS_PER_POLL).all(|_| self.inner.poll_recv().is_some());
            return None;
        }
        let now = self.now?;
        if self.exhausted || !self.events.is_empty() {
            return None;
        }
        if let Some(bytes) = self.held.take() {
            return Some((self.neighbor, Frame { bytes }));
        }
        self.more = false;
        let mut openings = 0;
        for _ in 0..MAX_DISCARDS_PER_POLL {
            // Une trame peut coûter un essai par session tenue : ne pas l'entamer sans la place.
            if openings > MAX_OPENINGS_PER_POLL - HELD_SESSIONS {
                break;
            }
            let (peer, frame) = self.inner.poll_recv()?;
            match self.receive(now, peer, &frame.bytes, &mut openings) {
                Next::Deliver(bytes) => return Some((peer, Frame { bytes })),
                Next::Stop => break,
                Next::Continue => {}
            }
        }
        self.more = true;
        None
    }
}

impl<T: Transport, E: Entropy> SessionTransport for NoiseLink<T, E> {
    type Error = HandshakeError;

    fn is_up(&self, peer: &NodeId) -> bool {
        if *peer != self.neighbor || self.exhausted {
            return false;
        }
        match self.events.front() {
            Some(LinkEvent::Opened(_)) => false,
            Some(LinkEvent::Replaced { .. } | LinkEvent::Renewed { .. } | LinkEvent::Closed(_)) => {
                true
            }
            None => self.session().is_some(),
        }
    }

    fn poll(&mut self, now: Millis) -> Result<(), HandshakeError> {
        NoiseLink::poll(self, now)
    }

    fn poll_event(&mut self) -> Option<(NodeId, LinkChange)> {
        let change = match NoiseLink::poll_event(self)? {
            LinkEvent::Opened(_) => LinkChange::Opened,
            LinkEvent::Replaced { .. } => LinkChange::Replaced,
            LinkEvent::Renewed { .. } => LinkChange::Renewed,
            LinkEvent::Closed(_) => LinkChange::Closed,
        };
        Some((self.neighbor, change))
    }

    fn more_to_read(&self) -> bool {
        NoiseLink::more_to_read(self)
    }

    fn close(&mut self, peer: &NodeId) {
        if *peer != self.neighbor || self.closed {
            return;
        }
        self.closed = true;
        self.handshake.reset();
        self.events.clear();
        self.held = None;
        self.more = false;
        self.exhausted = false;
        // L'hôte remet `LinkDown` à son moteur, dont le crédit repartira au maximum.
        if !self.announcing {
            self.credit.forget();
        }
    }

    fn reopen(&mut self, peer: &NodeId) {
        if *peer == self.neighbor {
            self.closed = false;
        }
    }
}

#[cfg(test)]
mod tests;
