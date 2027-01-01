//! Poignée de main `Noise_XX` attestée avec un voisin, sans entrées-sorties ni horloge.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::num::NonZeroU8;

use mx_core::{Millis, NodeId, PublicKey};
use mx_crypto::{
    verify_link_attestation, LinkAttestationError, LinkPublicKey, LINK_ATTESTATION_LEN,
};
use snow::HandshakeState;
#[cfg(test)]
use snow::StatelessTransportState;
use zeroize::Zeroizing;

use crate::frame::Keys;
use crate::noise::{reply_key, Draw, Entropy, EntropyError, NoiseIdentity};

const MESSAGE_1: u8 = 1;
const MESSAGE_2: u8 = 2;
const MESSAGE_3: u8 = 3;

/// Tailles des trois messages, octet de type compris.
const MESSAGE_1_LEN: usize = 33;
const MESSAGE_2_LEN: usize = 193;
const MESSAGE_3_LEN: usize = 193;
/// Clé éphémère de l'initiateur, recopiée en tête du troisième message.
const EPHEMERAL_LEN: usize = 32;

/// Bornes de [`HandshakeTiming::renew_after`].
const MIN_RENEW_AFTER: DelayMillis = DelayMillis(3_600_000);
const MAX_RENEW_AFTER: DelayMillis = DelayMillis(604_800_000);
/// Attente de plus, avant de renouveler, du nœud au plus grand `NodeId`.
const RENEW_BACKUP: DelayMillis = DelayMillis(1_800_000);
/// Attente entre un abandon et la demande de renouvellement suivante.
const RENEW_RETRY: DelayMillis = DelayMillis(3_600_000);
/// Ce dont une session remplacée peut être plus jeune que l'échéance et compter pour renouvelée.
const RENEW_MARGIN: DelayMillis = DelayMillis(600_000);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DelayMillis(pub u64);

/// Réglages des renvois, de la règle du doute, du renouvellement et de la session de lien
/// remplacée, propres à l'hôte : le format sur le lien n'en dépend pas. Aucune valeur n'est
/// refusée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct HandshakeTiming {
    /// Attente avant le premier renvoi, doublée à chaque renvoi. Nulle, chaque appel de
    /// [`Handshake::poll`] renvoie, sauf après un abandon (voir `max_retry`).
    pub first_retry: DelayMillis,
    /// Attente la plus longue entre deux renvois. Après un abandon et jusqu'à la session de lien
    /// suivante, c'est l'attente dès le premier renvoi. Très grande, elle retarde d'autant le
    /// retour d'un voisin absent, l'abandon d'une demande et donc [`Action::Closed`]. L'effet d'un
    /// abandon dure jusqu'à la session de lien suivante, même quand une session reste en place.
    pub max_retry: DelayMillis,
    /// Envois d'un même message au plus, le premier compris : la poignée de main est ensuite
    /// abandonnée.
    pub attempts: NonZeroU8,
    /// Silence exigé, sans trame authentifiée sous la session de lien établie, avant qu'une trame
    /// illisible fasse émettre une nouvelle demande. L'écart jusqu'à la demande suivante de ce
    /// genre vaut le double, puis double à chaque fois. À zéro, aucun silence ni écart n'est
    /// exigé ; très grand, la règle ne joue plus.
    pub doubt_wait: DelayMillis,
    /// Écart le plus long entre deux demandes dues à des trames illisibles. Plus petit que
    /// `doubt_wait`, il rend cet écart plus court que le silence exigé, qui reste exigé.
    pub max_doubt_wait: DelayMillis,
    /// Temps sans demande de ce genre après lequel la suivante n'attend plus que le silence de
    /// `doubt_wait`, et celle d'après de nouveau le double. Plus court que l'écart en cours, il le
    /// remplace ; à zéro, il n'y a plus d'écart.
    pub doubt_reset: DelayMillis,
    /// Temps le plus long pendant lequel une session de lien remplacée reste lisible ; à zéro,
    /// elle ne l'est pas. Passé ce temps, ses clés de chiffrement sont effacées, au plus tard à
    /// l'appel suivant de [`Handshake::poll`]. À garder au-dessus de la durée d'une demande faite
    /// après un abandon, `attempts` fois `max_retry`.
    pub previous_kept: DelayMillis,
    /// Âge auquel le nœud au plus petit `NodeId` demande à renouveler la session de lien,
    /// l'autre 30 min plus tard. Ramené entre 1 h et 7 jours. Il fixe aussi ce qui passe pour un
    /// renouvellement : un remplacement à 10 min de cet âge ou au-delà. Les deux nœuds d'un lien
    /// prennent la même valeur : au-delà de 10 min d'écart entre les deux réglages, celui à la
    /// plus longue peut prendre pour un redémarrage les renouvellements de l'autre.
    pub renew_after: DelayMillis,
    /// Temps pendant lequel la session de lien remplacée reste lisible après la première trame de
    /// données reçue sous la nouvelle, sans dépasser `previous_kept` ; à zéro, elle est écartée à
    /// cette trame.
    pub previous_after_data: DelayMillis,
}

impl Default for HandshakeTiming {
    fn default() -> Self {
        Self {
            first_retry: DelayMillis(500),
            max_retry: DelayMillis(30_000),
            attempts: NonZeroU8::MIN.saturating_add(7),
            doubt_wait: DelayMillis(30_000),
            max_doubt_wait: DelayMillis(3_600_000),
            doubt_reset: DelayMillis(7_200_000),
            previous_kept: DelayMillis(300_000),
            renew_after: DelayMillis(86_400_000),
            previous_after_data: DelayMillis(10_000),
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
    /// La session de lien est établie : le voisin a prouvé qu'il a eu les clés. Chez le
    /// répondeur, la preuve est le troisième message : retardé ou capturé en route, il peut
    /// arriver après que le voisin a abandonné cette session de lien.
    Established(SessionId),
    /// Confirmer la session de lien au voisin par une trame de données vide.
    Confirm,
    /// La session de lien est fermée : ne plus rien émettre ni accepter sous ses clés, ni sous
    /// celles de la session qu'elle avait remplacée.
    ///
    /// Elle avait été ouverte à la demande du voisin pendant que notre propre demande attendait sa
    /// confirmation, et aucune trame n'y a été reçue avant l'abandon : le voisin est peut-être
    /// resté sur une autre session. Une nouvelle demande suit au [`Handshake::poll`] suivant.
    Closed(SessionId),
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
    #[error("attestation du voisin refusée : {0}")]
    Attestation(#[from] LinkAttestationError),
    #[error(transparent)]
    Entropy(#[from] EntropyError),
    #[error("refus de la bibliothèque Noise")]
    Internal,
}

/// Vrai pour l'octet de type d'une demande.
pub(crate) fn is_request(kind: u8) -> bool {
    kind == MESSAGE_1
}

/// Vrai pour l'octet de type d'un message de poignée de main.
pub(crate) fn is_message(kind: u8) -> bool {
    matches!(kind, MESSAGE_1 | MESSAGE_2 | MESSAGE_3)
}

/// Ce que porte une trame de données authentifiée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameKind {
    /// Trame vide : la confirmation du répondeur.
    Confirmation,
    Data,
}

struct Session {
    id: SessionId,
    keys: Keys,
}

struct Established {
    session: Session,
    /// Chez le répondeur, le troisième message et l'instant de sa dernière confirmation.
    third: Option<(Vec<u8>, Millis)>,
    /// Ouverte pendant que notre demande attendait sa confirmation, et sans trame reçue depuis.
    unproven: bool,
    /// Instant de l'établissement : il n'avance avec aucune trame.
    opened: Millis,
    /// Instant de la dernière trame authentifiée sous cette session de lien, ou de son
    /// établissement.
    heard: Millis,
    /// La session de lien que celle-ci a remplacée.
    previous: Option<Previous>,
}

/// La session de lien remplacée, encore lisible.
struct Previous {
    session: Session,
    since: Millis,
    /// Première trame de données reçue sous la session de lien suivante.
    data_since: Option<Millis>,
}

/// La dernière demande émise à cause d'une trame illisible.
#[derive(Debug, Clone, Copy)]
struct Doubt {
    at: Millis,
    /// Écart à respecter avant la suivante.
    wait: DelayMillis,
}

enum Step {
    /// Notre demande est partie. `draw` permet d'en reconstruire l'état après une réponse refusée.
    Offered {
        state: Box<HandshakeState>,
        draw: Draw,
    },
    /// La poignée de main, ouverte par nous sur la réponse `answer`, est finie chez nous et pas
    /// encore confirmée par le voisin.
    Completed { session: Session, answer: Vec<u8> },
}

/// Notre propre poignée de main en attente.
struct Pending {
    step: Step,
    sending: Sending,
}

/// Le dernier message d'une poignée de main en attente, et ses renvois.
struct Sending {
    /// Renvoyé à l'identique.
    message: Vec<u8>,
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
/// exécute les [`Action`] rendues.
///
/// Elle ne garde rien d'une demande reçue : sa réponse se recalcule d'un secret local et de la
/// demande. Ce secret ouvre au plus une session de lien, et il est remplacé avec elle. Une
/// session de lien établie n'est remplacée que par une poignée de main menée à son terme, et
/// n'est fermée que dans le cas de [`Action::Closed`]. La session remplacée reste lisible un
/// temps borné, jamais utilisée pour émettre.
///
/// Deux nœuds peuvent se retrouver sur des sessions de lien différentes, après un message très
/// retardé ou un redémarrage : une trame de données illisible fait alors émettre une nouvelle
/// demande. Sans trame reçue, hors le cas de [`Action::Closed`], seul le renouvellement le
/// corrige : quand la session de lien atteint [`HandshakeTiming::renew_after`] (24 h par défaut)
/// chez le nœud au plus petit `NodeId`, 30 min plus tard chez l'autre, puis 1 h après chaque
/// demande abandonnée.
///
/// Le côté qui a ouvert la poignée de main attend la preuve que son voisin a les clés, portée par
/// une trame de données : seul, il ne rend ni session de lien ni [`Action::Established`]. Les
/// trames de données sont lues par [`NoiseLink`](crate::NoiseLink), qui conduit cette poignée de
/// main.
///
/// Un message remis à l'adaptateur n'est ni parti ni arrivé pour autant, et
/// [`Action::Established`] ne dit pas que le voisin, lui, a ouvert la session de lien.
pub struct Handshake<E> {
    identity: NoiseIdentity,
    neighbor: NodeId,
    timing: HandshakeTiming,
    entropy: E,
    /// D'où sont dérivées les clés des réponses, tiré au plus tard à la première, puis remplacé à
    /// chaque session de lien établie.
    reply_secret: Option<Draw>,
    /// Une poignée de main a été abandonnée et aucune session de lien établie depuis.
    gave_up: bool,
    /// Instant du dernier abandon depuis la session de lien établie.
    gave_up_at: Option<Millis>,
    pending: Option<Pending>,
    established: Option<Established>,
    doubt: Option<Doubt>,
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
        keys: Keys::new(transport),
    })
}

/// Le message de `len` octets : son type, `head` en clair, puis la partie Noise.
fn write(
    state: &mut HandshakeState,
    kind: u8,
    head: &[u8],
    payload: &[u8],
    len: usize,
) -> Result<Vec<u8>, HandshakeError> {
    let mut message = vec![kind];
    message.extend_from_slice(head);
    let start = message.len();
    message.resize(len, 0);
    let rest = message.get_mut(start..).ok_or(HandshakeError::Internal)?;
    let written = state
        .write_message(payload, rest)
        .map_err(|_| HandshakeError::Internal)?;
    // Les trois longueurs sont fixes : un écart ne laisserait pas partir un message mal rempli.
    if written != rest.len() {
        return Err(HandshakeError::Internal);
    }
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
            reply_secret: None,
            gave_up: false,
            gave_up_at: None,
            pending: None,
            established: None,
            doubt: None,
        }
    }

    /// Détruit les clés, la poignée de main en attente et ce qui règle ses cadences. L'instant
    /// du dernier abandon reste : la session de lien suivante l'efface avant qu'il serve.
    pub(crate) fn reset(&mut self) {
        self.reply_secret = None;
        self.gave_up = false;
        self.pending = None;
        self.established = None;
        self.doubt = None;
    }

    /// La session de lien établie, s'il y en a une.
    #[must_use]
    pub fn session(&self) -> Option<SessionId> {
        self.established.as_ref().map(|held| held.session.id)
    }

    /// La session de lien ouverte par nous que le voisin n'a pas encore confirmée.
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
            .map(|held| held.session.keys.transport())
    }

    /// Les clés de la session de lien établie.
    pub(crate) fn keys(&mut self) -> Option<&mut Keys> {
        self.established.as_mut().map(|held| &mut held.session.keys)
    }

    /// Les clés de la session de lien non confirmée.
    pub(crate) fn unconfirmed_keys(&mut self) -> Option<&mut Keys> {
        match &mut self.pending.as_mut()?.step {
            Step::Completed { session, .. } => Some(&mut session.keys),
            Step::Offered { .. } => None,
        }
    }

    /// Les clés de la session de lien remplacée, tant que [`Handshake::previous`] la rend : à
    /// n'utiliser que pour lire.
    pub(crate) fn previous_keys(&mut self, now: Millis) -> Option<&mut Keys> {
        self.previous(now)?;
        let previous = self.established.as_mut()?.previous.as_mut();
        previous.map(|held| &mut held.session.keys)
    }

    /// La session de lien établie et l'instant de son établissement.
    pub(crate) fn opened_at(&self) -> Option<(SessionId, Millis)> {
        self.established
            .as_ref()
            .map(|held| (held.session.id, held.opened))
    }

    /// À appeler pour une trame de données authentifiée sous les clés de la session de lien non
    /// confirmée. `Ok(None)` s'il n'y en a pas.
    ///
    /// # Errors
    /// [`EntropyError`] si l'hôte ne donne pas d'aléa pour le nouveau secret : rien ne change,
    /// la session de lien reste non confirmée et une trame suivante permet de réessayer.
    /// L'appelant ne signale alors pas cette trame illisible et ne la compte pas comme reçue dans
    /// sa fenêtre anti-rejeu.
    pub(crate) fn peer_confirmed(
        &mut self,
        now: Millis,
        frame: FrameKind,
    ) -> Result<Option<Action>, EntropyError> {
        self.observe(now);
        if self.unconfirmed().is_none() {
            return Ok(None);
        }
        let secret = self.draw()?;
        let Some(Pending {
            step: Step::Completed { session, .. },
            ..
        }) = self.pending.take()
        else {
            return Ok(None);
        };
        let id = session.id;
        self.establish(now, secret, session, None, false);
        self.data_received(now, frame);
        Ok(Some(Action::Established(id)))
    }

    /// À appeler pour une trame de données authentifiée sous les clés de la session de lien
    /// établie, et nouvelle pour la fenêtre anti-rejeu : le voisin a cette session, elle ne sera
    /// pas fermée par [`Action::Closed`]. Un doublon authentifié ne se signale à aucune entrée.
    pub(crate) fn session_proven(&mut self, now: Millis, frame: FrameKind) {
        self.observe(now);
        self.data_received(now, frame);
        if let Some(held) = &mut self.established {
            held.heard = now;
            held.unproven = false;
        }
    }

    /// À appeler pour une trame de données qu'aucune session de lien tenue n'authentifie. Elle
    /// émet une nouvelle demande, la session de lien restant en place, si aucune poignée de main
    /// n'est en attente, si ni trame authentifiée sous la session de lien établie ni
    /// l'établissement de celle-ci ne datent de moins de [`HandshakeTiming::doubt_wait`], et si la
    /// demande précédente de ce genre est assez ancienne.
    ///
    /// Une trame n'est illisible que si aucune clé tenue ne l'authentifie, quoi que dise la
    /// fenêtre anti-rejeu : un compteur déjà vu ne prouve pas un doublon, chaque session de lien
    /// repartant de zéro. Une trame tronquée ou de type inconnu ne se signale pas ici.
    ///
    /// Une liste vide ne dit pas que les deux nœuds sont d'accord.
    ///
    /// # Errors
    /// [`HandshakeError::Entropy`] si l'hôte ne donne pas d'aléa : aucune demande, et l'écart ne
    /// change pas. [`HandshakeError::Internal`] ne se produit pas.
    pub(crate) fn unreadable_frame(&mut self, now: Millis) -> Result<Vec<Action>, HandshakeError> {
        self.observe(now);
        let silent = self
            .established
            .as_ref()
            .is_some_and(|held| !within(now, held.heard, self.timing.doubt_wait));
        if !silent || self.pending.is_some() {
            return Ok(Vec::new());
        }
        let recent = self
            .doubt
            .filter(|doubt| within(now, doubt.at, self.timing.doubt_reset));
        if recent.is_some_and(|doubt| within(now, doubt.at, doubt.wait)) {
            return Ok(Vec::new());
        }
        let waited = recent.map_or(self.timing.doubt_wait, |doubt| doubt.wait);
        let draw = self.draw()?;
        let (step, message) = self.offer(draw)?;
        let doubled = DelayMillis(waited.0.saturating_mul(2));
        self.doubt = Some(Doubt {
            at: now,
            wait: doubled.min(self.timing.max_doubt_wait),
        });
        Ok(self.wait(now, step, message))
    }

    /// La session de lien remplacée, à n'utiliser que pour lire : une trame authentifiée sous ses
    /// clés ne se signale à aucune autre entrée. `None` après
    /// [`HandshakeTiming::previous_kept`], [`HandshakeTiming::previous_after_data`] après la
    /// première trame de données de la nouvelle, ou après [`Action::Closed`].
    pub(crate) fn previous(&mut self, now: Millis) -> Option<SessionId> {
        self.observe(now);
        let previous = self.established.as_ref()?.previous.as_ref();
        previous.map(|held| held.session.id)
    }

    #[cfg(test)]
    pub(crate) fn previous_transport(&mut self, now: Millis) -> Option<&StatelessTransportState> {
        self.observe(now);
        let previous = self.established.as_ref()?.previous.as_ref();
        previous.map(|held| held.session.keys.transport())
    }

    /// La session de lien, et le secret qui remplace celui sous lequel elle a pu être ouverte.
    fn establish(
        &mut self,
        now: Millis,
        secret: Draw,
        session: Session,
        third: Option<(Vec<u8>, Millis)>,
        unproven: bool,
    ) {
        let previous = self.established.take().map(|replaced| Previous {
            session: replaced.session,
            since: now,
            data_since: None,
        });
        self.reply_secret = Some(secret);
        self.gave_up = false;
        self.gave_up_at = None;
        self.established = Some(Established {
            session,
            third,
            unproven,
            opened: now,
            heard: now,
            previous,
        });
    }

    /// La première trame de données de la session de lien établie ouvre le dernier délai de la
    /// remplacée.
    fn data_received(&mut self, now: Millis, frame: FrameKind) {
        let held = self.established.as_mut();
        let previous = held.and_then(|held| held.previous.as_mut());
        if let Some(previous) = previous.filter(|_| frame == FrameKind::Data) {
            previous.data_since.get_or_insert(now);
        }
    }

    fn renew_after(&self) -> DelayMillis {
        self.timing
            .renew_after
            .clamp(MIN_RENEW_AFTER, MAX_RENEW_AFTER)
    }

    /// Vrai si remplacer une session de lien de cet âge est un renouvellement, et non le signe que
    /// le voisin a redémarré.
    pub(crate) fn is_renewal(&self, age: DelayMillis) -> bool {
        age.0 >= self.renew_after().0.saturating_sub(RENEW_MARGIN.0)
    }

    /// Vrai quand il est temps de demander à renouveler une session de lien ouverte à `opened`.
    fn renewal_due(&self, now: Millis, opened: Millis) -> bool {
        let backup = if self.identity.node().0 <= self.neighbor.0 {
            0
        } else {
            RENEW_BACKUP.0
        };
        let due = DelayMillis(self.renew_after().0.saturating_add(backup));
        let retrying = self
            .gave_up_at
            .is_some_and(|at| within(now, at, RENEW_RETRY));
        !within(now, opened, due) && !retrying
    }

    /// Ramène à `now` les instants gardés qui seraient après lui, sauf celui de la dernière
    /// confirmation : une heure qui recule n'allonge aucune attente comptée depuis
    /// un instant ramené au-delà de sa durée.
    /// Efface ensuite l'ancienne session expirée.
    fn observe(&mut self, now: Millis) {
        if let Some(held) = &mut self.established {
            held.previous = held.previous.take().and_then(|mut previous| {
                previous.since = previous.since.min(now);
                previous.data_since = previous.data_since.map(|at| at.min(now));
                let after_data = previous
                    .data_since
                    .is_none_or(|at| within(now, at, self.timing.previous_after_data));
                let kept = within(now, previous.since, self.timing.previous_kept);
                (after_data && kept).then_some(previous)
            });
            held.heard = held.heard.min(now);
            held.opened = held.opened.min(now);
        }
        if let Some(at) = &mut self.gave_up_at {
            *at = (*at).min(now);
        }
        if let Some(pending) = &mut self.pending {
            pending.sending.sent_at = pending.sending.sent_at.min(now);
        }
        if let Some(doubt) = &mut self.doubt {
            doubt.at = doubt.at.min(now);
        }
    }

    fn draw(&mut self) -> Result<Draw, EntropyError> {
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
        let message = write(&mut state, MESSAGE_1, &[], &[], MESSAGE_1_LEN)?;
        Ok((Step::Offered { state, draw }, message))
    }

    fn wait(&mut self, now: Millis, step: Step, message: Vec<u8>) -> Vec<Action> {
        let delay = if self.gave_up {
            self.timing.max_retry
        } else {
            self.timing.first_retry.min(self.timing.max_retry)
        };
        let sending = Sending {
            message: message.clone(),
            sends: 1,
            sent_at: now,
            delay,
        };
        self.pending = Some(Pending { step, sending });
        vec![Action::Send(message)]
    }

    /// Renvoie le message en attente quand son délai est écoulé, abandonne la poignée de main
    /// à bout d'envois, et en ouvre une quand il n'y a ni attente ni session de lien, ou que
    /// celle-ci est à renouveler ([`HandshakeTiming::renew_after`]) : la session établie reste
    /// alors en place, et après un abandon la demande suivante attend 1 h. La réponse à
    /// une demande du voisin n'est jamais renvoyée d'ici. L'abandon de notre demande rend
    /// [`Action::Closed`] pour une session de lien que rien n'a prouvée. `now` est un temps
    /// monotone.
    ///
    /// # Errors
    /// [`HandshakeError::Entropy`] si l'hôte ne donne pas d'aléa pour une nouvelle demande : une
    /// poignée de main à bout d'envois est alors déjà abandonnée, et l'appel suivant réessaie.
    /// [`HandshakeError::Internal`] ne se produit pas.
    pub fn poll(&mut self, now: Millis) -> Result<Vec<Action>, HandshakeError> {
        self.observe(now);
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
            self.gave_up = true;
            self.gave_up_at = Some(now);
            if let Some(held) = self.established.take_if(|held| held.unproven) {
                return Ok(vec![Action::Closed(held.session.id)]);
            }
        }
        if let Some(held) = &self.established {
            if !self.renewal_due(now, held.opened) {
                return Ok(Vec::new());
            }
        }
        let draw = self.draw()?;
        let (step, message) = self.offer(draw)?;
        Ok(self.wait(now, step, message))
    }

    /// Traite un message reçu du voisin.
    ///
    /// Une demande reçoit une réponse, la même octet pour octet tant que le secret n'est pas
    /// remplacé, c'est-à-dire tant qu'aucune nouvelle session de lien n'est établie. Une réponse
    /// déjà traitée reçoit le même troisième message, tant que la session de lien n'est pas
    /// confirmée ; le troisième message de la session de lien encore établie est confirmé de
    /// nouveau, au plus une fois par [`HandshakeTiming::first_retry`], et sinon rend une liste vide.
    ///
    /// # Errors
    /// Une erreur ne change ni la session de lien ni la poignée de main en attente.
    /// [`HandshakeError::Length`] et [`HandshakeError::UnknownType`] pour un message mal formé ;
    /// [`HandshakeError::Unexpected`] si aucune poignée de main ne l'attend, ou pour un troisième
    /// message tant que le nœud n'a ni répondu à une demande ni vu la sienne confirmée ;
    /// [`HandshakeError::Unreadable`] s'il ne se déchiffre pas : altéré, d'un voisin qui n'a pas
    /// la même idée des deux identités, réponse tardive à une demande abandonnée, ou troisième
    /// message répondant à une réponse faite sous un secret remplacé ;
    /// [`HandshakeError::Attestation`] pour une attestation refusée ;
    /// [`HandshakeError::OursPrevails`] pour une demande écartée ; [`HandshakeError::Entropy`] si
    /// l'hôte ne donne pas d'aléa. [`HandshakeError::Internal`] ne se produit pas.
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
            MESSAGE_1 => self.answer(bytes),
            MESSAGE_2 => self.complete(now, bytes, noise),
            _ => self.accept(now, bytes, noise),
        }
    }

    /// L'état du répondeur après sa réponse à `request`, et cette réponse.
    fn reply(
        &self,
        secret: &Draw,
        request: &[u8],
    ) -> Result<(Box<HandshakeState>, Vec<u8>), HandshakeError> {
        let key = reply_key(secret, request).ok_or(HandshakeError::Internal)?;
        let mut state = self.start(self.neighbor, self.identity.node(), &key)?;
        let noise = request.get(1..).ok_or(HandshakeError::Internal)?;
        state
            .read_message(noise, &mut [])
            .map_err(|_| HandshakeError::Unreadable)?;
        let message = write(
            &mut state,
            MESSAGE_2,
            &[],
            self.identity.attestation(),
            MESSAGE_2_LEN,
        )?;
        Ok((state, message))
    }

    fn answer(&mut self, request: &[u8]) -> Result<Vec<Action>, HandshakeError> {
        let offering = matches!(
            &self.pending,
            Some(Pending {
                step: Step::Offered { .. },
                ..
            })
        );
        if offering && self.identity.node().0 <= self.neighbor.0 {
            return Err(HandshakeError::OursPrevails);
        }
        let secret = match self.reply_secret.take() {
            Some(secret) => secret,
            None => self.draw()?,
        };
        let reply = self.reply(&secret, request);
        self.reply_secret = Some(secret);
        Ok(vec![Action::Send(reply?.1)])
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
        let ephemeral = sending.message.get(1..).ok_or(HandshakeError::Internal)?;
        let message = write(
            &mut state,
            MESSAGE_3,
            ephemeral,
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
        let Some(secret) = &self.reply_secret else {
            return Err(HandshakeError::Unexpected);
        };
        let (ephemeral, noise) = noise
            .split_at_checked(EPHEMERAL_LEN)
            .ok_or(HandshakeError::Internal)?;
        let mut request = vec![MESSAGE_1];
        request.extend_from_slice(ephemeral);
        let (mut state, _) = self.reply(secret, &request)?;
        let mut attestation = [0; LINK_ATTESTATION_LEN];
        state
            .read_message(noise, &mut attestation)
            .map_err(|_| HandshakeError::Unreadable)?;
        self.verify(&state, &attestation)?;
        let secret = self.draw()?;
        let session = session(state)?;
        let id = session.id;
        // La plus petite identité garde sa demande en attente de confirmation : son voisin a pu
        // ouvrir cette session-là, et pas celle-ci. Une demande qui attend encore sa réponse est
        // abandonnée : le voisin n'a ouvert aucune session avec elle, et sa réponse tardive sera
        // refusée.
        let keeps_own = self.unconfirmed().is_some() && self.identity.node().0 <= self.neighbor.0;
        if !keeps_own {
            self.pending = None;
        }
        let third = Some((received.to_vec(), now));
        self.establish(now, secret, session, third, keeps_own);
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
