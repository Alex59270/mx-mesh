use std::collections::{HashMap, VecDeque};

use mx_core::{EntityName, NodeId, OpId, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, encode_frame_body, Action, Engine, EngineError, Event, FrameBody, HostTime,
    Ingestion, LinkId, Output, DEFAULT_SYNC_PERIOD,
};
use mx_ports::{
    Adapter, Destination, Frame, LocalWrite, ReconcileError, Store, StoreError, Transport,
    TransportError,
};
use mx_store_mem::MemStore;

pub(crate) type NodeEngine<S> = Engine<S, Ed25519Signer>;

const WRITES_PER_STEP: usize = 64;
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

/// Appel refusé ou en échec.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NodeError {
    #[error("nœud arrêté")]
    Stopped,
    #[error("moteur : {0}")]
    Engine(#[from] EngineError),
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
    /// Écriture retirée de l'adaptateur sur laquelle le moteur a échoué. Refusée, elle n'a rien
    /// changé. Sur une panne du stockage, elle est rendue dans [`NodeError::Storage`] : ni émise
    /// ni publiée, elle a pu être enregistrée en partie.
    WriteRejected {
        write: LocalWrite,
        error: EngineError,
    },
    /// Trame que le transport n'a pas prise. Elle n'est pas remise en file par le nœud.
    SendFailed { to: NodeId, error: TransportError },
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
}

/// Nœud assemblé par [`NodeBuilder`](crate::NodeBuilder), piloté par la boucle de l'hôte : aucun
/// fil d'exécution, aucune lecture d'horloge.
#[derive(Debug)]
pub struct Node<A, T, S = MemStore> {
    engine: NodeEngine<S>,
    adapter: A,
    transport: T,
    neighbors: Vec<Neighbor>,
    opened: bool,
    /// Le prochain `step` a de quoi faire tout de suite : une borne atteinte, ou une trame en file
    /// que le moteur peut recevoir.
    backlog: bool,
    /// Index du voisin servi en premier : les files sont vidées à tour de rôle.
    turn: usize,
    /// Plafond en octets de la file d'un voisin.
    queue_bytes: usize,
    /// Heure murale du dernier appel daté.
    last: Option<UnixMillis>,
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
        neighbors: Vec<(NodeId, bool)>,
        frame_bytes: usize,
        notices: Vec<Notice>,
    ) -> Self {
        let neighbors = (0..)
            .map(LinkId)
            .zip(neighbors)
            .map(|(link, (id, relay))| {
                engine.set_link_flash_relay(link, relay);
                Neighbor {
                    link,
                    id,
                    queue: VecDeque::new(),
                    bytes: 0,
                    parts: VecDeque::new(),
                    waiting: false,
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
            neighbors,
            opened: false,
            backlog: false,
            turn: 0,
            queue_bytes: frame_bytes.saturating_mul(QUEUE_FRAMES),
            last: None,
            stopped: None,
            notices: held,
        }
    }

    /// Fait tout ce qui est prêt à `now` puis rend la main : au premier appel, ouvre un lien par
    /// voisin ; puis au plus 64 écritures de l'adaptateur, au plus 1 024 trames lues du
    /// transport, au plus 128 trames données au moteur (256 quand une file pleine allait en
    /// jeter), et les échéances. Les publications vont à l'adaptateur, les trames au transport.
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
    /// Le journal est validé après chaque ouverture de lien, chaque écriture, chaque trame et chaque
    /// échéance, avant que ce qui en découle soit émis ou publié.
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
    /// transport y reste ; les trames déjà lues et pas encore traitées ne le seront pas. Rien de
    /// ce qui a échoué n'est émis ni publié, mais le journal peut l'avoir enregistré, en tout ou
    /// partie ; ce qui a été émis ou publié plus tôt dans le même `step` l'était.
    /// [`NodeError::Engine`] si le moteur échoue autrement sur une ouverture de lien, une trame ou
    /// l'échéance : le nœud continue, et les notifications déjà recueillies sont rendues par le
    /// prochain `step` ou `shutdown` réussi.
    pub fn step(&mut self, now: HostTime) -> Result<Vec<Notice>, NodeError> {
        self.running()?;
        self.last = Some(now.unix);
        if !self.opened {
            let links: Vec<LinkId> = self.neighbors.iter().map(|n| n.link).collect();
            for link in links {
                self.handle(Event::LinkUp { link, now })
                    .map_err(|error| self.fail(error))?;
            }
            self.opened = true;
        }
        let mut writes = 0;
        while writes < WRITES_PER_STEP {
            let Some(write) = self.adapter.poll_write() else {
                break;
            };
            writes += 1;
            self.local_write(write, now)?;
        }
        let mut reads = 0;
        let (mut served, mut overflowed) = (0, 0);
        while reads < READS_PER_STEP {
            let Some((peer, frame)) = self.transport.poll_recv() else {
                break;
            };
            reads += 1;
            self.enqueue(peer, frame, &mut overflowed, now)?;
        }
        self.serve(&mut served, now)?;
        self.handle(Event::Tick { now })
            .map_err(|error| self.fail(error))?;
        self.release();
        self.serve(&mut served, now)?;
        self.backlog =
            writes == WRITES_PER_STEP || reads == READS_PER_STEP || self.ready().is_some();
        Ok(self.notices.take())
    }

    /// Arrête le nœud : fait les écritures que l'adaptateur a en attente, jusqu'à ce que
    /// `poll_write` rende `None` (l'hôte doit donc avoir cessé d'en produire), puis refuse tout
    /// appel. Aucune trame reçue n'est plus lue, et celles qui attendaient sont perdues. Appelé
    /// avant tout `step`, il rend aussi ce que
    /// [`NodeBuilder::build`](crate::NodeBuilder::build) signale du journal.
    ///
    /// `Ok` ne dit pas que les voisins les ont reçues : une écriture `Routine` reste dans la file
    /// d'émission et ne partira pas, un lien que le voisin n'a pas encore ouvert n'émet rien, et
    /// avec le journal en mémoire tout est perdu à la destruction du nœud.
    ///
    /// # Errors
    ///
    /// [`NodeError::Stopped`] si le nœud est déjà arrêté par `shutdown`. [`NodeError::Storage`]
    /// s'il l'a été par une panne du stockage, ou si une des écritures en attente échoue sur le
    /// stockage : les suivantes restent alors chez l'hôte. Une écriture refusée pour une autre
    /// raison n'est pas une erreur : c'est un [`Notice::WriteRejected`].
    pub fn shutdown(&mut self, now: HostTime) -> Result<Vec<Notice>, NodeError> {
        self.running()?;
        while let Some(write) = self.adapter.poll_write() {
            self.local_write(write, now)?;
        }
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
        self.last = Some(now.unix);
        Ok(())
    }

    /// Instant, sur l'horloge murale de l'hôte, où rappeler [`step`](Self::step) au plus tard ;
    /// `0` pour tout de suite. Avec des voisins, au plus une période de réconciliation après le
    /// dernier appel. `None` après l'arrêt, ou quand rien n'attend sur un nœud sans voisin.
    ///
    /// Tant qu'une trame différée attend un jeton (voir [`step`](Self::step)), l'instant annoncé
    /// n'est pas plus tardif que celui de ce jeton.
    ///
    /// Ne signale ni une trame arrivée ni une écriture de l'hôte : rappeler `step` à ces moments.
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
            .map(|last| UnixMillis(last.0.saturating_add(DEFAULT_SYNC_PERIOD.0)));
        [self.engine.next_deadline(), sync]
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

    /// Arrête le nœud sur `error` et lui fait emporter les notifications en attente.
    fn halt(&mut self, error: StoreError) -> NodeError {
        self.stopped = Some(Stop::Storage(error.clone()));
        NodeError::Storage {
            error,
            notices: self.notices.take(),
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
        if size > cap {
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
            .committed(Event::FrameReceived {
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
        self.apply(output);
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
        match self.committed(Event::LocalWrite {
            write: write.clone(),
            now,
        }) {
            Ok(output) => self.apply(output),
            Err(error) => {
                let storage = storage_failure(&error).cloned();
                self.notices.push(Notice::WriteRejected { write, error });
                if let Some(cause) = storage {
                    return Err(self.halt(cause));
                }
            }
        }
        Ok(())
    }

    /// Traite l'événement puis valide le journal, erreur comprise : rien de ce que l'événement
    /// rend ne sort avant.
    fn committed(&mut self, event: Event) -> Result<Output, EngineError> {
        let output = self.engine.handle(event);
        self.engine.commit()?;
        output
    }

    fn handle(&mut self, event: Event) -> Result<(), EngineError> {
        let output = self.committed(event)?;
        self.apply(output);
        Ok(())
    }

    fn apply(&mut self, output: Output) {
        for action in output.actions {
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
