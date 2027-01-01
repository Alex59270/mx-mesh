use std::collections::{HashMap, VecDeque};

use mx_core::{EntityName, Millis, NodeId, OpId, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, encode_frame_body, Action, Engine, EngineError, Event, FrameBody, HostTime,
    Ingestion, LinkId, Output, ReleasedBytes, Uncommitted, DEFAULT_SYNC_PERIOD,
};
use mx_ports::{
    Adapter, Destination, Frame, LinkChange, LocalWrite, ReconcileError, Store, StoreError,
    Transport, TransportError,
};
use mx_store_mem::MemStore;

use crate::builder::NeighborSetting;

mod metrics;
mod session;

pub(crate) use session::Session;
use session::{SESSION_IDLE_READS_PER_STEP, SESSION_WAKE};

pub(crate) type NodeEngine<S> = Engine<S, Ed25519Signer>;

const WRITES_PER_STEP: usize = 64;
/// Annonces d'octets écoulés lues du transport.
const RELEASES_PER_STEP: usize = 1_024;
/// Trames reçues lues du transport : les ranger ne coûte aucune vérification.
const READS_PER_STEP: usize = 1_024;
/// Trames données au moteur à tour de rôle : à un pas de 10 ms, plus que les 10 000 par seconde
/// du seau.
const FRAMES_PER_STEP: usize = 128;
/// Trames données au moteur en plus, quand une file pleine en jetterait sinon. Avec les
/// précédentes, l'avance de 256 vérifications du moteur.
const OVERFLOW_PER_STEP: usize = 128;
/// Premier octet d'une trame composite (`mx_sched::TYPE_COMPOSITE`).
const COMPOSITE: u8 = 0x02;
/// Trames qu'un voisin peut avoir en attente.
const QUEUE_FRAMES: usize = 1_000;
/// Âge auquel une `obs` pas encore validée déclenche la validation.
const OBS_COMMIT_DELAY: Millis = Millis(30_000);

/// Appel refusé ou en échec.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NodeError {
    #[error("nœud arrêté")]
    Stopped,
    #[error("moteur : {0}")]
    Engine(#[from] EngineError),
    #[error("voisin non déclaré : {0:?}")]
    UnknownNeighbor(NodeId),
    /// Le stockage a échoué : le nœud est arrêté et ne redevient pas utilisable.
    #[error("stockage en échec, nœud arrêté : {error}")]
    Storage {
        #[source]
        error: StoreError,
        /// Notifications recueillies et pas encore rendues. Vide sur les appels qui suivent
        /// celui qui a arrêté le nœud.
        notices: Vec<Notice>,
    },
}

/// Pourquoi le nœud refuse tout appel.
#[derive(Debug)]
enum Stop {
    Shutdown,
    Storage(StoreError),
}

/// Ce que ni l'[`Adapter`] ni le [`Transport`] ne portent : ce que le nœud n'a pas pu leur
/// remettre, et ce qu'il signale du journal relu au démarrage.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Notice {
    /// Action du moteur autre que `Send` et `Publish`, qui sont traitées par le nœud.
    Action(Action),
    /// Écriture retirée de l'adaptateur que le nœud n'a pas pu faire. Refusée par le moteur, elle
    /// n'a rien changé. Sur une panne du stockage, elle est rendue dans [`NodeError::Storage`],
    /// avec les écritures que le moteur avait acceptées dans le même tour à partir du premier
    /// `state` (`_mx` compris) pas encore validé, lui compris : aucune n'est émise ni publiée, mais
    /// chacune a pu être enregistrée, en tout ou partie. Ces écritures gardent entre elles l'ordre
    /// de l'adaptateur. Une écriture acceptée avant ce `state`, ou dans un tour sans `state`, est
    /// déjà publiée : elle n'est pas signalée ainsi, même si la validation échoue ensuite. Aucun
    /// avis ne nomme donc une `obs` déjà publiée que le journal ne garde pas, et ses trames peuvent
    /// avoir été jetées : publiée mais pas émise.
    WriteRejected {
        write: LocalWrite,
        error: EngineError,
    },
    /// Trame que le transport n'a pas prise. Elle n'est pas remise en file par le nœud.
    SendFailed { to: NodeId, error: TransportError },
    /// Le lien à session n'a pas pu mener ses sessions, faute d'aléa par exemple : le nœud
    /// continue et réessaie à chaque pas. Rendu à l'entrée en panne, puis de nouveau seulement
    /// après un succès ou si le texte change.
    SessionPollFailed { error: String },
    /// Trame écartée : son émetteur n'est pas un voisin déclaré.
    UnknownPeer(NodeId),
    /// Opération de registre du journal ignorée au démarrage : un enrôlement, un octroi ou un
    /// retrait de droit visant `key`, devenue clé d'administration.
    PromotedKeyOpIgnored { key: PublicKey, op: OpId },
    /// Clé visée par une révocation du journal qui ne compte pas : une fois tout le journal
    /// admis, le registre ne la révoque pas. Signataire hors de l'ancre, trop peu de signatures
    /// pour un horizon profond ou pour une clé d'administration, quota de révocations dépassé.
    /// La clé peut n'avoir jamais été révoquée. Une clé encore révoquée, même à un horizon plus
    /// tardif, n'est pas signalée.
    RevocationIneffective(PublicKey),
}

/// Avis pas encore rendus à l'hôte.
#[derive(Debug, Default)]
struct Notices {
    /// Dans l'ordre d'arrivée ; `None` à la place d'un `Retract` devenu caduc.
    held: Vec<Option<Notice>>,
    /// Places dans `held` des `Retract` de chaque entité.
    retracts: HashMap<EntityName, Vec<usize>>,
}

impl Notices {
    fn push(&mut self, notice: Notice) {
        if let Notice::Action(Action::Retract(entity)) = &notice {
            let places = self.retracts.entry(entity.clone()).or_default();
            places.push(self.held.len());
        }
        self.held.push(Some(notice));
    }

    /// `entity` a de nouveau une valeur : ses `Retract` en attente sont caducs. Rend le nombre
    /// d'avis examinés, ces `Retract` seulement. Il ne sert qu'au test, qui vérifie par lui que
    /// le coût ne dépend pas du nombre d'avis en attente.
    fn cancel_retracts(&mut self, entity: &EntityName) -> usize {
        let places = self.retracts.remove(entity).unwrap_or_default();
        for &at in &places {
            if let Some(slot) = self.held.get_mut(at) {
                *slot = None;
            }
        }
        places.len()
    }

    fn take(&mut self) -> Vec<Notice> {
        let taken = core::mem::take(self);
        taken.held.into_iter().flatten().collect()
    }
}

/// Voisin déclaré et les trames reçues de lui que le moteur n'a pas encore.
#[derive(Debug)]
struct Neighbor {
    link: LinkId,
    id: NodeId,
    queue: VecDeque<Frame>,
    /// Octets des trames de `queue`.
    bytes: usize,
    /// Éléments pas encore donnés de la trame composite en cours, plus anciens que `queue`.
    parts: VecDeque<Frame>,
    /// Le moteur a différé une trame de ce voisin : il n'en reçoit pas d'autre d'ici là.
    waiting: bool,
    /// L'hôte a dit le lien revenu ; le moteur ne le sait pas encore.
    restored: bool,
    /// Le moteur borne les octets en vol vers ce voisin.
    credited: bool,
    /// Le moteur a le lien de ce voisin, qui reçoit donc ses trames.
    up: bool,
}

/// Nœud assemblé par [`NodeBuilder`](crate::NodeBuilder), piloté par la boucle de l'hôte : aucun
/// fil d'exécution, aucune lecture d'horloge.
#[derive(Debug)]
pub struct Node<A, T, S = MemStore> {
    engine: NodeEngine<S>,
    adapter: A,
    transport: T,
    session: Option<Session<T>>,
    /// La dernière panne du lien à session signalée, tant qu'aucun succès ne l'a suivie.
    poll_failure: Option<String>,
    neighbors: Vec<Neighbor>,
    opened: bool,
    /// Le prochain `step` a de quoi faire tout de suite : une borne atteinte, ou une trame en file
    /// que le moteur peut recevoir.
    backlog: bool,
    /// Index du voisin servi en premier : les files sont vidées à tour de rôle.
    turn: usize,
    /// Plafond en octets de la file d'un voisin.
    queue_bytes: usize,
    /// Instant du dernier appel daté.
    last: Option<HostTime>,
    /// Temps monotone reçu par l'appel qui a laissé le plus ancien changement pas encore validé.
    uncommitted_since: Option<Millis>,
    /// Actions du tour en cours, pas encore sorties.
    held: Vec<Action>,
    /// Écritures acceptées qui attendent la validation d'un `state`, dans l'ordre de l'adaptateur :
    /// nommées à l'hôte si elle n'a pas lieu.
    unsettled: Vec<LocalWrite>,
    stopped: Option<Stop>,
    notices: Notices,
}

fn storage_failure(error: &EngineError) -> Option<&StoreError> {
    match error {
        EngineError::Store(cause) | EngineError::Reconcile(ReconcileError::Store(cause)) => {
            Some(cause)
        }
        _ => None,
    }
}

/// Trames simples d'une composite ; rien pour une autre trame, ou une composite illisible, que le
/// moteur refusera telle quelle.
fn split(frame: &Frame) -> VecDeque<Frame> {
    if frame.bytes.first() != Some(&COMPOSITE) {
        return VecDeque::new();
    }
    let Ok(FrameBody::Composite(items)) = decode_frame(frame) else {
        return VecDeque::new();
    };
    items
        .iter()
        .map(|item| encode_frame_body(item, usize::MAX))
        .collect::<Result<_, _>>()
        .unwrap_or_default()
}

impl<A: Adapter, T: Transport, S: Store> Node<A, T, S> {
    pub(crate) fn new(
        mut engine: NodeEngine<S>,
        adapter: A,
        transport: T,
        session: Option<Session<T>>,
        neighbors: Vec<NeighborSetting>,
        frame_bytes: usize,
        notices: Vec<Notice>,
    ) -> Self {
        let neighbors = (0..)
            .map(LinkId)
            .zip(neighbors)
            .map(|(link, setting)| {
                let NeighborSetting {
                    id,
                    flash_relay,
                    auto_restore,
                    budget,
                    credit,
                } = setting;
                engine.set_link_flash_relay(link, flash_relay);
                engine.set_link_auto_restore(link, auto_restore);
                if let Some(budget) = budget {
                    engine.set_link_frame_budget(link, budget);
                }
                if credit.is_some() {
                    engine.set_link_credit_frames(link, credit);
                }
                Neighbor {
                    link,
                    id,
                    credited: credit.is_some(),
                    queue: VecDeque::new(),
                    bytes: 0,
                    parts: VecDeque::new(),
                    waiting: false,
                    restored: false,
                    up: false,
                }
            })
            .collect();
        let mut held = Notices::default();
        for notice in notices {
            held.push(notice);
        }
        Self {
            engine,
            adapter,
            transport,
            session,
            poll_failure: None,
            neighbors,
            opened: false,
            backlog: false,
            turn: 0,
            queue_bytes: frame_bytes.saturating_mul(QUEUE_FRAMES),
            last: None,
            uncommitted_since: None,
            held: Vec::new(),
            unsettled: Vec::new(),
            stopped: None,
            notices: held,
        }
    }

    /// Le journal, en lecture seule : par exemple son nombre d'opérations, et la taille de son
    /// fichier s'il en a un. Il porte aussi ce que le nœud n'a pas encore validé.
    #[must_use]
    pub fn store(&self) -> &S {
        self.engine.store()
    }

    /// Fait tout ce qui est prêt à `now` puis rend la main : au premier appel, ouvre un lien par
    /// voisin ; relance les voisins donnés à [`link_restored`](Self::link_restored) ; rend au moteur
    /// le crédit d'au plus 1 024 annonces du transport ([`Transport::poll_released`]) ; puis au
    /// plus 64 écritures de l'adaptateur, au plus 1 024 trames lues du transport, au plus 128 trames
    /// données au moteur (256 quand une file pleine allait en jeter), et les échéances. Les
    /// publications vont à l'adaptateur, les trames au transport.
    ///
    /// Avec un [`NodeBuilder::session_transport`](crate::NodeBuilder::session_transport), le lien
    /// d'un voisin n'est ouvert dans le moteur que quand sa session l'est, et se ferme avec elle :
    /// la file de ses trames est alors vidée, comme à son remplacement. Le premier appel mène les
    /// sessions avant de lire ; les suivants lisent puis les mènent. Les trames lues ont la même
    /// borne qu'avec un transport ordinaire ; les événements et les lectures qui ne rendent rien,
    /// 4 au plus par pas.
    ///
    /// Chaque trame lue est rangée dans la file de son voisin, et les files sont données au moteur
    /// à tour de rôle, chacune dans son ordre d'arrivée. Quand le moteur diffère une trame, la
    /// part de vérifications du lien étant vide, ce voisin n'est plus servi et sa file se remplit.
    /// Les voisins ainsi en attente reprennent ensemble, après l'échéance qui a traité toutes les
    /// trames différées : chacun attend aussi les autres. Les éléments d'une trame
    /// composite vont au moteur un à un, et comptent ensemble pour une trame.
    ///
    /// Une file garde au plus 1 000 trames, et au plus 1 000 fois le budget de trame de la
    /// configuration en octets. Au-delà, ses plus anciennes trames vont au moteur s'il peut les
    /// recevoir, sinon elles sont jetées ; une trame plus grosse que le plafond d'octets l'est
    /// seule. Rien ne signale une trame jetée. Les éléments d'une composite entamée, 7 au plus par
    /// voisin, sont hors de ces plafonds.
    ///
    /// Un appel est un tour : aucune trame n'est émise avant sa fin, et le journal y est validé une
    /// fois au plus. S'il porte un `state` (`_mx` compris), la validation précède les envois, les
    /// accusés compris. Sinon le tour émet d'abord, puis valide s'il porte une `obs` `Flash`, écrite
    /// ici ou reçue, ou si le plus ancien changement pas encore validé a 30 s au temps monotone. Une
    /// `obs` peut donc être partie avant d'être durable, et un arrêt brutal perdre du journal local
    /// jusqu'à 30 s d'`obs`, à condition que l'hôte rappelle `step` à l'instant annoncé par
    /// [`next_deadline`](Self::next_deadline).
    ///
    /// Après chaque écriture de l'hôte, et tant qu'aucun `state` n'attend, les publications du tour
    /// sont faites sans attendre sa fin, et ses retraits rangés parmi les notifications, dans leur
    /// ordre : l'adaptateur revoit son écriture avant le `poll_write` suivant. Dès qu'un `state`
    /// attend, plus rien ne sort avant la validation, et il ne revoit ses écritures qu'à la fin du
    /// tour.
    ///
    /// Les écritures et les échéances ne sont pas retenues. Ce que
    /// [`NodeBuilder::build`](crate::NodeBuilder::build) signale du journal est rendu une fois, en
    /// tête, par le premier `step` réussi, par [`shutdown`](Self::shutdown) s'il est appelé avant
    /// tout `step`, ou dans [`NodeError::Storage`] si le stockage échoue avant.
    ///
    /// Un [`Action::Retract`] n'est rendu que si l'entité est encore sans valeur quand l'avis est
    /// remis à l'hôte : une publication du même nom, dans ce pas ou depuis un pas en erreur dont
    /// les avis sont gardés, le rend caduc et il n'est pas rendu. Il en va de même pour
    /// [`shutdown`](Self::shutdown) et pour les avis de [`NodeError::Storage`].
    ///
    /// Rend ce que ni l'adaptateur ni le transport ne peut porter. `Ok` ne dit pas que les trames
    /// sont arrivées, ni que les écritures sont faites : voir [`Notice`]. Une opération reçue que
    /// le moteur refuse n'est pas signalée.
    ///
    /// # Errors
    ///
    /// [`NodeError::Stopped`] après [`shutdown`](Self::shutdown). [`NodeError::Storage`] si le
    /// stockage échoue : le nœud s'arrête à cet échec, sans autre écriture, trame ni échéance, et
    /// tout appel suivant rend la même cause. Ce qui n'a pas été retiré de l'adaptateur ou du
    /// transport y reste ; les trames déjà lues et pas encore traitées ne le seront pas. Les
    /// actions du tour pas encore sorties sont jetées : ni trame, ni publication, ni avis qu'elles
    /// portaient, sauf les [`Action::Retract`], rendus dans l'erreur. Ce qui est sorti n'est pas
    /// repris : les publications faites après une écriture de l'hôte et, dans un tour sans `state`,
    /// tout ce qui précède la validation. Les écritures qu'un `state` retenait sont nommées dans
    /// l'erreur ([`Notice::WriteRejected`]). Une `obs` déjà publiée n'y est pas nommée, même si le
    /// journal ne la garde pas. Les trames que le tour avait retirées du transport peuvent être
    /// perdues ou enregistrées sans qu'un avis le dise.
    /// [`NodeError::Engine`] si le moteur échoue autrement sur une ouverture ou un retour de lien,
    /// une trame ou l'échéance : le tour s'arrête là, ce qui précède est validé et émis comme
    /// ci-dessus, le nœud continue, et les notifications sont rendues par le prochain `step` ou
    /// `shutdown` réussi. Si la validation de ce tour échoue ensuite, seul [`NodeError::Storage`]
    /// est rendu : l'erreur du moteur est perdue.
    pub fn step(&mut self, now: HostTime) -> Result<Vec<Notice>, NodeError> {
        self.running()?;
        self.last = Some(now);
        let turn = self.run_turn(now);
        if !matches!(turn, Err(NodeError::Storage { .. })) {
            self.end_turn(now.monotonic, false)?;
        }
        turn?;
        Ok(self.notices.take())
    }

    /// Ce que [`step`](Self::step) donne au moteur ; les actions restent dans `held`.
    fn run_turn(&mut self, now: HostTime) -> Result<(), NodeError> {
        let first = !self.opened;
        if first {
            if let Some(session) = self.session {
                self.poll_session(session, now);
            }
            for at in 0..self.neighbors.len() {
                // Un lien à session déjà ouvert n'annoncera plus son ouverture.
                let open = match (self.session, self.neighbors.get(at)) {
                    (Some(session), Some(n)) => (session.is_up)(&self.transport, &n.id),
                    _ => true,
                };
                if open {
                    self.link_up(at, now)?;
                }
            }
            self.opened = true;
        }
        let restored: Vec<LinkId> = self
            .neighbors
            .iter_mut()
            .filter_map(|n| core::mem::take(&mut n.restored).then_some(n.link))
            .collect();
        for link in restored {
            self.handle(Event::LinkRestored { link, now })
                .map_err(|error| self.fail(error))?;
        }
        let releases = self.take_releases(now)?;
        let mut writes = 0;
        while writes < WRITES_PER_STEP {
            let Some(write) = self.adapter.poll_write() else {
                break;
            };
            writes += 1;
            self.local_write(write, now)?;
        }
        let mut served = 0;
        let unread = match self.session {
            None => self.read(now)?,
            Some(session) => {
                let unread = self.read_session(session, now)?;
                let mut changed = false;
                if !first {
                    self.poll_session(session, now);
                    changed = self.session_events(session, now)?;
                }
                unread || changed
            }
        };
        self.serve(&mut served, now)?;
        self.handle(Event::Tick { now })
            .map_err(|error| self.fail(error))?;
        self.release();
        self.serve(&mut served, now)?;
        self.backlog = releases == RELEASES_PER_STEP
            || writes == WRITES_PER_STEP
            || unread
            || self.ready().is_some();
        Ok(())
    }

    /// Range les trames du transport. Rend vrai s'il en reste peut-être.
    fn read(&mut self, now: HostTime) -> Result<bool, NodeError> {
        let (mut reads, mut overflowed) = (0, 0);
        while reads < READS_PER_STEP {
            let Some((peer, frame)) = self.transport.poll_recv() else {
                return Ok(false);
            };
            reads += 1;
            self.enqueue(peer, frame, &mut overflowed, now)?;
        }
        Ok(true)
    }

    /// Comme [`read`](Self::read), chaque événement relayé avant la trame qui le suit. Les
    /// événements et les lectures sans trame ont leur borne, bien plus basse.
    fn read_session(&mut self, session: Session<T>, now: HostTime) -> Result<bool, NodeError> {
        let (mut reads, mut idle, mut overflowed) = (0, 0, 0);
        while reads < READS_PER_STEP && idle < SESSION_IDLE_READS_PER_STEP {
            if let Some((peer, change)) = (session.poll_event)(&mut self.transport) {
                idle += 1;
                self.link_changed(peer, change, now)?;
            } else if let Some((peer, frame)) = self.transport.poll_recv() {
                reads += 1;
                self.enqueue(peer, frame, &mut overflowed, now)?;
            } else if let Some((peer, change)) = (session.poll_event)(&mut self.transport) {
                // La lecture s'est arrêtée à cet événement.
                idle += 1;
                self.link_changed(peer, change, now)?;
            } else if (session.more_to_read)(&self.transport) {
                idle += 1;
            } else {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn poll_session(&mut self, session: Session<T>, now: HostTime) {
        match (session.poll)(&mut self.transport, now.monotonic) {
            Ok(()) => self.poll_failure = None,
            Err(error) => {
                if self.poll_failure.as_ref() != Some(&error) {
                    self.notices.push(Notice::SessionPollFailed {
                        error: error.clone(),
                    });
                    self.poll_failure = Some(error);
                }
            }
        }
    }

    /// Relaie les événements que `poll` a laissés. Rend vrai s'il y en avait : la lecture qu'ils
    /// retenaient, et ceux au-delà de la borne, attendent un pas immédiat.
    fn session_events(&mut self, session: Session<T>, now: HostTime) -> Result<bool, NodeError> {
        let mut changed = false;
        for _ in 0..SESSION_IDLE_READS_PER_STEP {
            let Some((peer, change)) = (session.poll_event)(&mut self.transport) else {
                break;
            };
            changed = true;
            self.link_changed(peer, change, now)?;
        }
        Ok(changed)
    }

    fn link_changed(
        &mut self,
        peer: NodeId,
        change: LinkChange,
        now: HostTime,
    ) -> Result<(), NodeError> {
        let Some(at) = self.neighbors.iter().position(|n| n.id == peer) else {
            return Ok(());
        };
        match change {
            LinkChange::Opened => self.link_up(at, now),
            LinkChange::Replaced => {
                self.link_down(at)?;
                self.link_up(at, now)
            }
            LinkChange::Closed => self.link_down(at),
            LinkChange::Renewed => {
                let Some(link) = self.neighbors.get(at).map(|n| n.link) else {
                    return Ok(());
                };
                self.handle(Event::LinkRestored { link, now })
                    .map_err(|error| self.fail(error))
            }
        }
    }

    fn link_up(&mut self, at: usize, now: HostTime) -> Result<(), NodeError> {
        let Some(neighbor) = self.neighbors.get_mut(at) else {
            return Ok(());
        };
        let link = neighbor.link;
        self.handle(Event::LinkUp { link, now })
            .map_err(|error| self.fail(error))?;
        if let Some(neighbor) = self.neighbors.get_mut(at) {
            neighbor.up = true;
        }
        Ok(())
    }

    /// Ferme le lien dans le moteur et jette ce qui restait de la session de lien, reçu ou à
    /// émettre.
    fn link_down(&mut self, at: usize) -> Result<(), NodeError> {
        let Some(neighbor) = self.neighbors.get_mut(at) else {
            return Ok(());
        };
        neighbor.up = false;
        neighbor.queue.clear();
        neighbor.bytes = 0;
        neighbor.parts.clear();
        neighbor.waiting = false;
        neighbor.restored = false;
        let link = neighbor.link;
        self.held
            .retain(|action| !matches!(action, Action::Send { to, .. } if *to == link));
        self.handle(Event::LinkDown { link })
            .map_err(|error| self.fail(error))
    }

    /// Rend au moteur le crédit des octets que le transport dit écoulés. Sans crédit sur un
    /// voisin, son annonce est lue et écartée : elle viderait sa file avant l'heure. Rend le
    /// nombre d'annonces lues.
    fn take_releases(&mut self, now: HostTime) -> Result<usize, NodeError> {
        let mut releases = 0;
        while releases < RELEASES_PER_STEP {
            let Some((peer, bytes)) = self.transport.poll_released(now.monotonic) else {
                break;
            };
            releases += 1;
            let neighbor = self.neighbors.iter().find(|n| n.id == peer && n.credited);
            let Some(link) = neighbor.map(|n| n.link).filter(|_| bytes.0 > 0) else {
                continue;
            };
            let bytes = ReleasedBytes(bytes.0);
            self.handle(Event::LinkReady { link, bytes, now })
                .map_err(|error| self.fail(error))?;
        }
        Ok(releases)
    }

    /// Clôt un tour : au plus une validation. Seul un `state` retient les actions jusqu'à elle.
    /// `stopping` valide les `obs` sans attendre l'échéance.
    fn end_turn(&mut self, now: Millis, stopping: bool) -> Result<(), NodeError> {
        let uncommitted = self.engine.uncommitted();
        if uncommitted != Uncommitted::State {
            self.emit();
        }
        let aged = self
            .uncommitted_since
            .is_some_and(|since| now.0.saturating_sub(since.0) >= OBS_COMMIT_DELAY.0);
        if uncommitted >= Uncommitted::FlashObs
            || (uncommitted == Uncommitted::Obs && (stopping || aged))
        {
            self.commit()?;
        } else if uncommitted == Uncommitted::Obs {
            self.uncommitted_since.get_or_insert(now);
        }
        self.emit();
        Ok(())
    }

    /// Valide le journal ; un échec arrête le nœud et jette les actions pas encore sorties.
    fn commit(&mut self) -> Result<(), NodeError> {
        self.engine.commit().map_err(|error| self.halt(error))?;
        self.uncommitted_since = None;
        self.unsettled.clear();
        Ok(())
    }

    /// L'hôte dit que `peer` est de nouveau joignable : le prochain [`step`](Self::step), que
    /// [`next_deadline`](Self::next_deadline) demande alors tout de suite, relance l'échange avec
    /// lui ([`Event::LinkRestored`](mx_engine::Event)). Le nœud ne le fait seul que pour un
    /// voisin déclaré en [`LinkKind::Ip`](crate::LinkKind), à la réception d'une opération
    /// ([`NodeBuilder::neighbor_over`](crate::NodeBuilder::neighbor_over)). Avant le premier
    /// `step`, l'appel n'ajoute rien : le nœud n'a encore aucun lien à relancer. Moins d'une seconde monotone après
    /// la dernière relance de ce voisin, la nouvelle est faite à la fin de cette seconde, par le
    /// `step` que `next_deadline` demande alors.
    ///
    /// `Ok` ne dit pas que le voisin a été joint ni que l'échange aboutira.
    /// [`shutdown`](Self::shutdown) appelé avant le `step` suivant ne relance rien.
    ///
    /// # Errors
    ///
    /// [`NodeError::Stopped`] après [`shutdown`](Self::shutdown), [`NodeError::Storage`] après un
    /// arrêt sur panne du stockage, [`NodeError::UnknownNeighbor`] si `peer` n'est pas un voisin
    /// déclaré.
    pub fn link_restored(&mut self, peer: NodeId) -> Result<(), NodeError> {
        self.running()?;
        let neighbor = self
            .neighbors
            .iter_mut()
            .find(|n| n.id == peer)
            .ok_or(NodeError::UnknownNeighbor(peer))?;
        if self.opened {
            neighbor.restored = true;
            self.backlog = true;
        }
        Ok(())
    }

    /// Arrête le nœud : fait les écritures que l'adaptateur a en attente, jusqu'à ce que
    /// `poll_write` rende `None` (l'hôte doit donc avoir cessé d'en produire), valide ce qui ne
    /// l'est pas encore, `obs` comprises, puis refuse tout appel. L'arrêt est un tour, avec l'ordre
    /// de validation et d'émission de [`step`](Self::step). Aucune trame reçue n'est plus lue, et
    /// celles qui attendaient sont perdues. Ce tour unique n'a pas de plafond propre : les actions
    /// gardées, et les écritures qu'un `state` retient, suivent la file de l'adaptateur. Appelé
    /// avant tout `step`, il rend aussi ce que
    /// [`NodeBuilder::build`](crate::NodeBuilder::build) signale du journal.
    ///
    /// `Ok` ne dit pas que les voisins les ont reçues : une écriture `Routine` reste dans la file
    /// d'émission et ne partira pas, pas plus que ce qu'un crédit épuisé retient, alertes
    /// comprises, un lien que le voisin n'a pas encore ouvert n'émet rien, et
    /// avec le journal en mémoire tout est perdu à la destruction du nœud.
    ///
    /// # Errors
    ///
    /// [`NodeError::Stopped`] si le nœud est déjà arrêté par `shutdown`. [`NodeError::Storage`]
    /// s'il l'a été par une panne du stockage, ou si une des écritures en attente ou la validation
    /// échoue sur le stockage : ce qui n'a pas été retiré de l'adaptateur reste chez l'hôte, et les
    /// actions pas encore sorties sont jetées, sauf les [`Action::Retract`], rendus dans l'erreur,
    /// avec les écritures qu'un `state` retenait ([`Notice::WriteRejected`]).
    /// Ce qui est sorti avant, comme dans [`step`](Self::step), n'est pas repris, et une `obs` déjà
    /// publiée n'est pas nommée, même si le journal ne la garde pas. Une écriture refusée pour une
    /// autre raison n'est pas une erreur : c'est un [`Notice::WriteRejected`].
    pub fn shutdown(&mut self, now: HostTime) -> Result<Vec<Notice>, NodeError> {
        self.running()?;
        while let Some(write) = self.adapter.poll_write() {
            self.local_write(write, now)?;
        }
        self.end_turn(now.monotonic, true)?;
        self.stopped = Some(Stop::Shutdown);
        Ok(self.notices.take())
    }

    /// L'hôte confirme le temps Unix de `now`, après une correction NTP ou GPS
    /// ([`Engine::confirm_wall_clock`]).
    ///
    /// # Errors
    ///
    /// [`NodeError::Stopped`] après [`shutdown`](Self::shutdown), [`NodeError::Storage`] après
    /// un arrêt sur panne du stockage.
    pub fn confirm_wall_clock(&mut self, now: HostTime) -> Result<(), NodeError> {
        self.running()?;
        self.engine.confirm_wall_clock(now);
        self.last = Some(now);
        Ok(())
    }

    /// Instant, sur l'horloge murale de l'hôte, où rappeler [`step`](Self::step) au plus tard ;
    /// `0` pour tout de suite. Avec des voisins, au plus une période de réconciliation après le
    /// dernier appel, et au plus 500 ms tant que la session de lien de l'un d'eux n'est
    /// pas ouverte. Tant qu'une `obs`, ou le retrait d'une `obs`, n'est pas validé, au plus tard
    /// 30 s après l'appel qui a fait le plus ancien ; cette durée se compte au temps monotone et
    /// s'annonce depuis l'heure murale du dernier appel. `None` après l'arrêt, ou quand rien
    /// n'attend sur un nœud sans voisin.
    ///
    /// Tant qu'une trame différée attend un jeton (voir [`step`](Self::step)), l'instant annoncé
    /// n'est pas plus tardif que celui de ce jeton.
    ///
    /// Ne signale ni une trame arrivée ni une écriture de l'hôte : rappeler `step` à ces moments.
    /// Ne signale pas non plus un crédit rendu : avec
    /// [`NodeBuilder::link_credit`](crate::NodeBuilder::link_credit), rappeler `step` à période
    /// courte et bornée, sinon les trames restent en file.
    #[must_use]
    pub fn next_deadline(&self) -> Option<UnixMillis> {
        if self.stopped.is_some() {
            return None;
        }
        if !self.opened || self.backlog {
            return Some(UnixMillis(0));
        }
        // Le moteur n'annonce pas l'échéance de sa réconciliation périodique.
        let sync = self
            .last
            .filter(|_| !self.neighbors.is_empty())
            .map(|last| UnixMillis(last.unix.0.saturating_add(DEFAULT_SYNC_PERIOD.0)));
        let obs = self.uncommitted_since.zip(self.last).map(|(since, last)| {
            let age = last.monotonic.0.saturating_sub(since.0);
            let left = OBS_COMMIT_DELAY.0.saturating_sub(age);
            UnixMillis(last.unix.0.saturating_add(left))
        });
        let closed = self.neighbors.iter().any(|n| !n.up);
        let wake = self
            .last
            .filter(|_| closed)
            .map(|last| UnixMillis(last.unix.0.saturating_add(SESSION_WAKE.0)));
        [self.engine.next_deadline(), sync, obs, wake]
            .into_iter()
            .flatten()
            .min()
    }

    fn running(&self) -> Result<(), NodeError> {
        match &self.stopped {
            None => Ok(()),
            Some(Stop::Shutdown) => Err(NodeError::Stopped),
            Some(Stop::Storage(error)) => Err(NodeError::Storage {
                error: error.clone(),
                notices: Vec::new(),
            }),
        }
    }

    /// Arrête le nœud sur `error` et lui fait emporter les notifications en attente. Des actions
    /// pas encore émises, seuls les `Retract` restent : ils enlèvent, ne montrent rien.
    fn halt(&mut self, error: StoreError) -> NodeError {
        self.stopped = Some(Stop::Storage(error.clone()));
        self.reject_unsettled(&error);
        for action in core::mem::take(&mut self.held) {
            if matches!(action, Action::Retract(_)) {
                self.notices.push(Notice::Action(action));
            }
        }
        NodeError::Storage {
            error,
            notices: self.notices.take(),
        }
    }

    /// Signale les écritures acceptées que la validation ne gardera pas.
    fn reject_unsettled(&mut self, cause: &StoreError) {
        for write in core::mem::take(&mut self.unsettled) {
            let error = EngineError::Store(cause.clone());
            self.notices.push(Notice::WriteRejected { write, error });
        }
    }

    fn fail(&mut self, error: EngineError) -> NodeError {
        match storage_failure(&error) {
            Some(cause) => self.halt(cause.clone()),
            None => NodeError::Engine(error),
        }
    }

    /// Range la trame à la fin de la file de son émetteur. File au-delà d'un plafond : ses plus
    /// anciennes trames vont au moteur s'il peut les recevoir, sinon elles sont jetées.
    fn enqueue(
        &mut self,
        peer: NodeId,
        frame: Frame,
        overflowed: &mut usize,
        now: HostTime,
    ) -> Result<(), NodeError> {
        let cap = self.queue_bytes;
        let Some(at) = self.neighbors.iter().position(|n| n.id == peer) else {
            self.notices.push(Notice::UnknownPeer(peer));
            return Ok(());
        };
        let size = frame.bytes.len();
        if size > cap || self.neighbors.get(at).is_some_and(|n| !n.up) {
            return Ok(());
        }
        if let Some(neighbor) = self.neighbors.get_mut(at) {
            neighbor.bytes = neighbor.bytes.saturating_add(size);
            neighbor.queue.push_back(frame);
        }
        while self.overflows(at) {
            if *overflowed < OVERFLOW_PER_STEP && self.can_give(at) {
                *overflowed += self.give(at, now)?;
            } else {
                self.pop(at);
            }
        }
        Ok(())
    }

    fn overflows(&self, at: usize) -> bool {
        self.neighbors
            .get(at)
            .is_some_and(|n| n.queue.len() > QUEUE_FRAMES || n.bytes > self.queue_bytes)
    }

    /// Vrai si le moteur peut recevoir la plus ancienne trame de ce voisin.
    fn can_give(&self, at: usize) -> bool {
        self.neighbors
            .get(at)
            .is_some_and(|n| !n.waiting && !(n.parts.is_empty() && n.queue.is_empty()))
    }

    fn pop(&mut self, at: usize) -> Option<Frame> {
        let neighbor = self.neighbors.get_mut(at)?;
        let frame = neighbor.queue.pop_front()?;
        neighbor.bytes = neighbor.bytes.saturating_sub(frame.bytes.len());
        Some(frame)
    }

    /// Retire la plus ancienne trame à donner au moteur. Une composite est découpée : le moteur ne
    /// dit pas quel lien une échéance a débloqué, et les voisins en attente reprennent d'autant
    /// plus vite qu'une trame différée demande peu de vérifications. Un élément en demande une,
    /// sauf un accusé de garde dont l'empreinte désigne plusieurs clés.
    ///
    /// Le booléen dit qu'une trame reçue est entamée : les éléments suivants ne comptent pas.
    fn next_item(&mut self, at: usize) -> Option<(Frame, bool)> {
        if let Some(part) = self.neighbors.get_mut(at)?.parts.pop_front() {
            return Some((part, false));
        }
        let frame = self.pop(at)?;
        let mut parts = split(&frame);
        let Some(first) = parts.pop_front() else {
            return Some((frame, true));
        };
        self.neighbors.get_mut(at)?.parts = parts;
        Some((first, true))
    }

    /// Donne au moteur la plus ancienne trame de ce voisin, ou l'élément suivant d'une composite.
    /// Rend 1 si une trame reçue est entamée, 0 sinon.
    fn give(&mut self, at: usize, now: HostTime) -> Result<usize, NodeError> {
        let Some((frame, started)) = self.next_item(at) else {
            return Ok(0);
        };
        let Some(neighbor) = self.neighbors.get(at) else {
            return Ok(0);
        };
        let (from, peer) = (neighbor.link, neighbor.id);
        let output = self
            .engine
            .handle(Event::FrameReceived {
                from,
                peer,
                frame,
                now,
            })
            .map_err(|error| self.fail(error))?;
        if output.ingestions.contains(&Ingestion::Deferred) {
            if let Some(neighbor) = self.neighbors.get_mut(at) {
                neighbor.waiting = true;
            }
        }
        self.hold(output);
        Ok(usize::from(started))
    }

    /// Prochain voisin, à partir de `turn`, dont une trame peut être donnée au moteur.
    fn ready(&self) -> Option<usize> {
        (self.turn..self.neighbors.len())
            .chain(0..self.turn)
            .find(|&at| self.can_give(at))
    }

    /// Donne au moteur les trames des files à tour de rôle, au plus [`FRAMES_PER_STEP`] par pas.
    /// Le compte est à part de celui des files pleines : un voisin qui inonde ne prend pas le
    /// tour des autres.
    fn serve(&mut self, served: &mut usize, now: HostTime) -> Result<(), NodeError> {
        while *served < FRAMES_PER_STEP {
            let Some(at) = self.ready() else {
                break;
            };
            self.turn = at + 1;
            *served += self.give(at, now)?;
        }
        Ok(())
    }

    /// Le moteur ne dit pas de quel lien est la trame qu'une échéance a traitée : les voisins en
    /// attente reprennent ensemble, quand il n'en garde plus aucune.
    fn release(&mut self) {
        if self.neighbors.iter().any(|n| n.waiting)
            && self.engine.metrics().levels().deferred_frames == 0
        {
            for neighbor in &mut self.neighbors {
                neighbor.waiting = false;
            }
        }
    }

    fn local_write(&mut self, write: LocalWrite, now: HostTime) -> Result<(), NodeError> {
        match self.engine.handle(Event::LocalWrite {
            write: write.clone(),
            now,
        }) {
            Ok(output) => {
                self.hold(output);
                self.show_to_host();
                if self.engine.uncommitted() == Uncommitted::State {
                    self.unsettled.push(write);
                }
            }
            Err(error) => {
                let storage = storage_failure(&error).cloned();
                if let Some(cause) = &storage {
                    // Avant l'écriture en échec : l'ordre de l'adaptateur.
                    self.reject_unsettled(cause);
                }
                self.notices.push(Notice::WriteRejected { write, error });
                if let Some(cause) = storage {
                    return Err(self.halt(cause));
                }
            }
        }
        Ok(())
    }

    fn handle(&mut self, event: Event) -> Result<(), EngineError> {
        let output = self.engine.handle(event)?;
        self.hold(output);
        Ok(())
    }

    fn hold(&mut self, output: Output) {
        self.held.extend(output.actions);
    }

    /// Sans `state` à valider, rend les publications et les retraits gardés ; les trames restent.
    /// Tous ensemble : une valeur plus ancienne, encore gardée, sortirait sinon après la neuve.
    fn show_to_host(&mut self) {
        if self.engine.uncommitted() == Uncommitted::State {
            return;
        }
        let (shown, kept) = core::mem::take(&mut self.held)
            .into_iter()
            .partition(|a| matches!(a, Action::Publish(_) | Action::Retract(_)));
        self.held = kept;
        self.perform(shown);
    }

    /// Publie, envoie ou signale les actions gardées, dans leur ordre.
    fn emit(&mut self) {
        let held = core::mem::take(&mut self.held);
        self.perform(held);
    }

    fn perform(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Send { to, frame } => {
                    // Le moteur n'émet que sur les liens des voisins, ouverts par `step` ou
                    // désignés par une trame reçue.
                    let Some(to) = self.neighbors.iter().find(|n| n.link == to).map(|n| n.id)
                    else {
                        continue;
                    };
                    if let Err(error) = self.transport.send(&Destination::Peer(to), frame) {
                        self.notices.push(Notice::SendFailed { to, error });
                    }
                }
                Action::Publish(update) => {
                    self.notices.cancel_retracts(&update.entity);
                    self.adapter.publish(update);
                }
                other => self.notices.push(Notice::Action(other)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Transport muet, pour un nœud dont l'essai règle lui-même le voisin.
    struct Mute;

    impl Transport for Mute {
        fn send(&mut self, _to: &Destination, _frame: Frame) -> Result<(), TransportError> {
            Ok(())
        }

        fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
            None
        }
    }

    impl Adapter for Mute {
        fn poll_write(&mut self) -> Option<LocalWrite> {
            None
        }

        fn publish(&mut self, _update: mx_ports::EntityUpdate) {}
    }

    /// Nœud dont le seul voisin, déjà ouvert, a une trame en file, une composite entamée, une
    /// attente, un retour annoncé et un envoi retenu.
    fn loaded_node(peer: NodeId) -> Node<Mute, Mute> {
        let signer = Ed25519Signer::from_seed([1; 32]);
        let admin = Ed25519Signer::from_seed([2; 32]);
        let registry = mx_registry::Registry::new("t1", [mx_ports::Signer::public_key(&admin)])
            .expect("registre");
        let engine = Engine::new(
            MemStore::new(),
            signer,
            registry,
            mx_engine::EngineConfig::class_0(),
            mx_custody::StaticPolicy::unsecured(),
        );
        let setting = NeighborSetting {
            id: peer,
            flash_relay: false,
            auto_restore: false,
            budget: None,
            credit: None,
        };
        let mut node = Node::new(engine, Mute, Mute, None, vec![setting], 500, Vec::new());
        node.step(instant()).expect("pas");
        node.enqueue(peer, stale(), &mut 0, instant())
            .expect("trame");
        let neighbor = &mut node.neighbors[0];
        neighbor.parts.push_back(stale());
        (neighbor.waiting, neighbor.restored) = (true, true);
        node.held = vec![Action::Send {
            to: LinkId(0),
            frame: stale(),
        }];
        node
    }

    fn instant() -> HostTime {
        HostTime::new(UnixMillis(1_000), Millis(0))
    }

    fn stale() -> Frame {
        Frame { bytes: vec![0; 4] }
    }

    fn assert_emptied(node: &Node<Mute, Mute>) {
        let neighbor = &node.neighbors[0];
        assert_eq!((neighbor.queue.len(), neighbor.bytes), (0, 0));
        assert!(neighbor.parts.is_empty() && !neighbor.waiting && !neighbor.restored);
        let old = |a: &Action| matches!(a, Action::Send { frame, .. } if *frame == stale());
        assert!(!node.held.iter().any(old), "{:?}", node.held);
    }

    #[test]
    fn a_closed_link_empties_what_the_neighbor_had_waiting_and_takes_no_more_frames() {
        let peer = NodeId([9; 32]);
        let mut node = loaded_node(peer);

        node.link_changed(peer, LinkChange::Closed, instant())
            .expect("fermeture");
        node.enqueue(peer, stale(), &mut 0, instant())
            .expect("trame");

        assert_emptied(&node);
        assert!(!node.neighbors[0].up);
    }

    #[test]
    fn a_replaced_link_empties_what_the_neighbor_had_waiting_then_opens_again() {
        let peer = NodeId([9; 32]);
        let mut node = loaded_node(peer);

        node.link_changed(peer, LinkChange::Replaced, instant())
            .expect("remplacement");

        assert_emptied(&node);
        assert!(node.neighbors[0].up);
    }

    #[test]
    fn publications_examine_no_more_notices_than_the_retractions_they_cancel() {
        let name =
            |n: usize| -> EntityName { format!("/t1/c42/obs/track/{n}").parse().expect("nom") };
        let other = Notice::UnknownPeer(NodeId([9; 32]));
        let mut notices = Notices::default();
        for n in 0..1_000 {
            notices.push(other.clone());
            notices.push(Notice::Action(Action::Retract(name(n))));
        }
        // Deux retraits du même nom, puis des publications sans retrait et les mêmes reprises.
        notices.push(Notice::Action(Action::Retract(name(0))));
        let examined: usize = (0..2_000)
            .chain(0..2_000)
            .map(|n| notices.cancel_retracts(&name(n)))
            .sum();
        assert_eq!(examined, 1_001);
        assert_eq!(notices.take(), vec![other; 1_000]);
        assert_eq!(
            notices.cancel_retracts(&name(0)),
            0,
            "rien ne reste après remise"
        );
        assert_eq!(notices.take(), []);
    }

    #[test]
    fn a_storage_failure_is_recognised_in_both_its_forms() {
        let cause = StoreError::Corrupted;
        for error in [
            EngineError::Store(cause.clone()),
            EngineError::Reconcile(ReconcileError::Store(cause.clone())),
        ] {
            assert_eq!(storage_failure(&error), Some(&cause), "{error}");
        }
        for error in [
            EngineError::Reconcile(ReconcileError::Malformed),
            EngineError::UnsupportedClass(mx_core::DataClass::Order),
        ] {
            assert_eq!(storage_failure(&error), None, "{error}");
        }
    }
}
