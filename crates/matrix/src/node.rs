use std::collections::{HashMap, VecDeque};

use mx_core::{EntityName, NodeId, OpId, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, encode_frame_body, Action, Engine, EngineError, Event, FrameBody, HostTime, // essai
    Ingestion, LinkId, Output, DEFAULT_SYNC_PERIOD, // essai
}; // essai
use mx_ports::{
    Adapter, Destination, Frame, LocalWrite, ReconcileError, Store, StoreError, Transport, // essai
    TransportError, // essai
}; // essai
use mx_store_mem::MemStore;

pub(crate) type NodeEngine<S> = Engine<S, Ed25519Signer>; // essai

const WRITES_PER_STEP: usize = 64; // essai
/// Trames reçues lues du transport : les ranger ne coûte aucune vérification.
const READS_PER_STEP: usize = 1_024; // essai
/// Trames données au moteur à tour de rôle : à un pas de 10 ms, plus que les 10 000 par seconde
/// du seau.
const FRAMES_PER_STEP: usize = 128; // essai
/// Trames données au moteur en plus, quand une file pleine en jetterait sinon. Avec les
/// précédentes, l'avance de 256 vérifications du moteur.
const OVERFLOW_PER_STEP: usize = 128; // essai
/// Premier octet d'une trame composite (`mx_sched::TYPE_COMPOSITE`).
const COMPOSITE: u8 = 0x02; // essai
/// Trames qu'un voisin peut avoir en attente.
const QUEUE_FRAMES: usize = 1_000; // essai

/// Appel refusé ou en échec.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NodeError { // essai
    #[error("nœud arrêté")]
    Stopped, // essai
    #[error("moteur : {0}")]
    Engine(#[from] EngineError), // essai
    /// Le stockage a échoué : le nœud est arrêté et ne redevient pas utilisable.
    #[error("stockage en échec, nœud arrêté : {error}")]
    Storage { // essai
        #[source]
        error: StoreError, // essai
        /// Notifications recueillies et pas encore rendues. Vide sur les appels qui suivent
        /// celui qui a arrêté le nœud.
        notices: Vec<Notice>, // essai
    }, // essai
} // essai

/// Pourquoi le nœud refuse tout appel.
#[derive(Debug)]
enum Stop { // essai
    Shutdown, // essai
    Storage(StoreError), // essai
} // essai

/// Ce que ni l'[`Adapter`] ni le [`Transport`] ne portent : ce que le nœud n'a pas pu leur
/// remettre, et ce qu'il signale du journal relu au démarrage.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Notice { // essai
    /// Action du moteur autre que `Send` et `Publish`, qui sont traitées par le nœud.
    Action(Action), // essai
    /// Écriture retirée de l'adaptateur sur laquelle le moteur a échoué. Refusée, elle n'a rien
    /// changé. Sur une panne du stockage, elle est rendue dans [`NodeError::Storage`] : ni émise
    /// ni publiée, elle a pu être enregistrée en partie.
    WriteRejected { // essai
        write: LocalWrite, // essai
        error: EngineError, // essai
    }, // essai
    /// Trame que le transport n'a pas prise. Elle n'est pas remise en file par le nœud.
    SendFailed { to: NodeId, error: TransportError }, // essai
    /// Trame écartée : son émetteur n'est pas un voisin déclaré.
    UnknownPeer(NodeId), // essai
    /// Opération de registre du journal ignorée au démarrage : un enrôlement, un octroi ou un
    /// retrait de droit visant `key`, devenue clé d'administration.
    PromotedKeyOpIgnored { key: PublicKey, op: OpId }, // essai
    /// Clé visée par une révocation du journal qui ne compte pas : une fois tout le journal
    /// admis, le registre ne la révoque pas. Signataire hors de l'ancre, trop peu de signatures
    /// pour un horizon profond ou pour une clé d'administration, quota de révocations dépassé.
    /// La clé peut n'avoir jamais été révoquée. Une clé encore révoquée, même à un horizon plus
    /// tardif, n'est pas signalée.
    RevocationIneffective(PublicKey), // essai
} // essai

/// Avis pas encore rendus à l'hôte.
#[derive(Debug, Default)]
struct Notices { // essai
    /// Dans l'ordre d'arrivée ; `None` à la place d'un `Retract` devenu caduc.
    held: Vec<Option<Notice>>, // essai
    /// Places dans `held` des `Retract` de chaque entité.
    retracts: HashMap<EntityName, Vec<usize>>, // essai
} // essai

impl Notices { // essai
    fn push(&mut self, notice: Notice) { // essai
        if let Notice::Action(Action::Retract(entity)) = &notice { // essai
            let places = self.retracts.entry(entity.clone()).or_default(); // essai
            places.push(self.held.len()); // essai
        } // essai
        self.held.push(Some(notice)); // essai
    } // essai

    /// `entity` a de nouveau une valeur : ses `Retract` en attente sont caducs. Rend le nombre
    /// d'avis examinés, ces `Retract` seulement. Il ne sert qu'au test, qui vérifie par lui que
    /// le coût ne dépend pas du nombre d'avis en attente.
    fn cancel_retracts(&mut self, entity: &EntityName) -> usize { // essai
        let places = self.retracts.remove(entity).unwrap_or_default(); // essai
        for &at in &places { // essai
            if let Some(slot) = self.held.get_mut(at) { // essai
                *slot = None; // essai
            } // essai
        } // essai
        places.len() // essai
    } // essai

    fn take(&mut self) -> Vec<Notice> { // essai
        let taken = core::mem::take(self); // essai
        taken.held.into_iter().flatten().collect() // essai
    } // essai
} // essai

/// Voisin déclaré et les trames reçues de lui que le moteur n'a pas encore.
#[derive(Debug)]
struct Neighbor { // essai
    link: LinkId, // essai
    id: NodeId, // essai
    queue: VecDeque<Frame>, // essai
    /// Octets des trames de `queue`.
    bytes: usize, // essai
    /// Éléments pas encore donnés de la trame composite en cours, plus anciens que `queue`.
    parts: VecDeque<Frame>, // essai
    /// Le moteur a différé une trame de ce voisin : il n'en reçoit pas d'autre d'ici là.
    waiting: bool, // essai
} // essai

/// Nœud assemblé par [`NodeBuilder`](crate::NodeBuilder), piloté par la boucle de l'hôte : aucun
/// fil d'exécution, aucune lecture d'horloge.
#[derive(Debug)]
pub struct Node<A, T, S = MemStore> { // essai
    engine: NodeEngine<S>, // essai
    adapter: A, // essai
    transport: T, // essai
    neighbors: Vec<Neighbor>, // essai
    opened: bool, // essai
    /// Le prochain `step` a de quoi faire tout de suite : une borne atteinte, ou une trame en file
    /// que le moteur peut recevoir.
    backlog: bool, // essai
    /// Index du voisin servi en premier : les files sont vidées à tour de rôle.
    turn: usize, // essai
    /// Plafond en octets de la file d'un voisin.
    queue_bytes: usize, // essai
    /// Heure murale du dernier appel daté.
    last: Option<UnixMillis>, // essai
    stopped: Option<Stop>, // essai
    notices: Notices, // essai
} // essai

fn storage_failure(error: &EngineError) -> Option<&StoreError> { // essai
    match error { // essai
        EngineError::Store(cause) | EngineError::Reconcile(ReconcileError::Store(cause)) => { // essai
            Some(cause) // essai
        } // essai
        _ => None, // essai
    } // essai
} // essai

/// Trames simples d'une composite ; rien pour une autre trame, ou une composite illisible, que le
/// moteur refusera telle quelle.
fn split(frame: &Frame) -> VecDeque<Frame> { // essai
    if frame.bytes.first() != Some(&COMPOSITE) { // essai
        return VecDeque::new(); // essai
    } // essai
    let Ok(FrameBody::Composite(items)) = decode_frame(frame) else { // essai
        return VecDeque::new(); // essai
    }; // essai
    items
        .iter() // essai
        .map(|item| encode_frame_body(item, usize::MAX)) // essai
        .collect::<Result<_, _>>() // essai
        .unwrap_or_default() // essai
} // essai

impl<A: Adapter, T: Transport, S: Store> Node<A, T, S> { // essai
    pub(crate) fn new( // essai
        mut engine: NodeEngine<S>, // essai
        adapter: A, // essai
        transport: T, // essai
        neighbors: Vec<(NodeId, bool)>, // essai
        frame_bytes: usize, // essai
        notices: Vec<Notice>, // essai
    ) -> Self { // essai
        let neighbors = (0..) // essai
            .map(LinkId) // essai
            .zip(neighbors) // essai
            .map(|(link, (id, relay))| { // essai
                engine.set_link_flash_relay(link, relay); // essai
                Neighbor { // essai
                    link, // essai
                    id, // essai
                    queue: VecDeque::new(), // essai
                    bytes: 0, // essai
                    parts: VecDeque::new(), // essai
                    waiting: false, // essai
                } // essai
            }) // essai
            .collect(); // essai
        let mut held = Notices::default(); // essai
        for notice in notices { // essai
            held.push(notice); // essai
        } // essai
        Self { // essai
            engine, // essai
            adapter, // essai
            transport, // essai
            neighbors, // essai
            opened: false, // essai
            backlog: false, // essai
            turn: 0, // essai
            queue_bytes: frame_bytes.saturating_mul(QUEUE_FRAMES), // essai
            last: None, // essai
            stopped: None, // essai
            notices: held, // essai
        } // essai
    } // essai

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
    /// ce qui a échoué n'est émis ni publié, mais le journal peut en avoir enregistré une partie ;
    /// ce qui a été émis ou publié plus tôt dans le même `step` l'était. [`NodeError::Engine`] si
    /// le moteur échoue autrement sur une ouverture de lien, une trame ou l'échéance : le nœud
    /// continue, et les notifications déjà recueillies sont rendues par le prochain `step` ou
    /// `shutdown` réussi.
    pub fn step(&mut self, now: HostTime) -> Result<Vec<Notice>, NodeError> { // essai
        self.running()?; // essai
        self.last = Some(now.unix); // essai
        if !self.opened { // essai
            let links: Vec<LinkId> = self.neighbors.iter().map(|n| n.link).collect(); // essai
            for link in links { // essai
                self.handle(Event::LinkUp { link, now }) // essai
                    .map_err(|error| self.fail(error))?; // essai
            } // essai
            self.opened = true; // essai
        } // essai
        let mut writes = 0; // essai
        while writes < WRITES_PER_STEP { // essai
            let Some(write) = self.adapter.poll_write() else { // essai
                break; // essai
            }; // essai
            writes += 1; // essai
            self.local_write(write, now)?; // essai
        } // essai
        let mut reads = 0; // essai
        let (mut served, mut overflowed) = (0, 0); // essai
        while reads < READS_PER_STEP { // essai
            let Some((peer, frame)) = self.transport.poll_recv() else { // essai
                break; // essai
            }; // essai
            reads += 1; // essai
            self.enqueue(peer, frame, &mut overflowed, now)?; // essai
        } // essai
        self.serve(&mut served, now)?; // essai
        self.handle(Event::Tick { now }) // essai
            .map_err(|error| self.fail(error))?; // essai
        self.release(); // essai
        self.serve(&mut served, now)?; // essai
        self.backlog =
            writes == WRITES_PER_STEP || reads == READS_PER_STEP || self.ready().is_some(); // essai
        Ok(self.notices.take()) // essai
    } // essai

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
    pub fn shutdown(&mut self, now: HostTime) -> Result<Vec<Notice>, NodeError> { // essai
        self.running()?; // essai
        while let Some(write) = self.adapter.poll_write() { // essai
            self.local_write(write, now)?; // essai
        } // essai
        self.stopped = Some(Stop::Shutdown); // essai
        Ok(self.notices.take()) // essai
    } // essai

    /// L'hôte confirme le temps Unix de `now`, après une correction NTP ou GPS
    /// ([`Engine::confirm_wall_clock`]).
    ///
    /// # Errors
    ///
    /// [`NodeError::Stopped`] après [`shutdown`](Self::shutdown), [`NodeError::Storage`] après
    /// un arrêt sur panne du stockage.
    pub fn confirm_wall_clock(&mut self, now: HostTime) -> Result<(), NodeError> { // essai
        self.running()?; // essai
        self.engine.confirm_wall_clock(now); // essai
        self.last = Some(now.unix); // essai
        Ok(()) // essai
    } // essai

    /// Instant, sur l'horloge murale de l'hôte, où rappeler [`step`](Self::step) au plus tard ;
    /// `0` pour tout de suite. Avec des voisins, au plus une période de réconciliation après le
    /// dernier appel. `None` après l'arrêt, ou quand rien n'attend sur un nœud sans voisin.
    ///
    /// Tant qu'une trame différée attend un jeton (voir [`step`](Self::step)), l'instant annoncé
    /// n'est pas plus tardif que celui de ce jeton.
    ///
    /// Ne signale ni une trame arrivée ni une écriture de l'hôte : rappeler `step` à ces moments.
    #[must_use]
    pub fn next_deadline(&self) -> Option<UnixMillis> { // essai
        if self.stopped.is_some() { // essai
            return None; // essai
        } // essai
        if !self.opened || self.backlog { // essai
            return Some(UnixMillis(0)); // essai
        } // essai
        // Le moteur n'annonce pas l'échéance de sa réconciliation périodique.
        let sync = self
            .last
            .filter(|_| !self.neighbors.is_empty()) // essai
            .map(|last| UnixMillis(last.0.saturating_add(DEFAULT_SYNC_PERIOD.0))); // essai
        [self.engine.next_deadline(), sync]
            .into_iter() // essai
            .flatten() // essai
            .min() // essai
    } // essai

    fn running(&self) -> Result<(), NodeError> { // essai
        match &self.stopped { // essai
            None => Ok(()), // essai
            Some(Stop::Shutdown) => Err(NodeError::Stopped), // essai
            Some(Stop::Storage(error)) => Err(NodeError::Storage { // essai
                error: error.clone(), // essai
                notices: Vec::new(), // essai
            }), // essai
        } // essai
    } // essai

    /// Arrête le nœud sur `error` et lui fait emporter les notifications en attente.
    fn halt(&mut self, error: StoreError) -> NodeError { // essai
        self.stopped = Some(Stop::Storage(error.clone())); // essai
        NodeError::Storage { // essai
            error, // essai
            notices: self.notices.take(), // essai
        } // essai
    } // essai

    fn fail(&mut self, error: EngineError) -> NodeError { // essai
        match storage_failure(&error) { // essai
            Some(cause) => self.halt(cause.clone()), // essai
            None => NodeError::Engine(error), // essai
        } // essai
    } // essai

    /// Range la trame à la fin de la file de son émetteur. File au-delà d'un plafond : ses plus
    /// anciennes trames vont au moteur s'il peut les recevoir, sinon elles sont jetées.
    fn enqueue( // essai
        &mut self, // essai
        peer: NodeId, // essai
        frame: Frame, // essai
        overflowed: &mut usize, // essai
        now: HostTime, // essai
    ) -> Result<(), NodeError> { // essai
        let cap = self.queue_bytes; // essai
        let Some(at) = self.neighbors.iter().position(|n| n.id == peer) else { // essai
            self.notices.push(Notice::UnknownPeer(peer)); // essai
            return Ok(()); // essai
        }; // essai
        let size = frame.bytes.len(); // essai
        if size > cap { // essai
            return Ok(()); // essai
        } // essai
        if let Some(neighbor) = self.neighbors.get_mut(at) { // essai
            neighbor.bytes = neighbor.bytes.saturating_add(size); // essai
            neighbor.queue.push_back(frame); // essai
        } // essai
        while self.overflows(at) { // essai
            if *overflowed < OVERFLOW_PER_STEP && self.can_give(at) { // essai
                *overflowed += self.give(at, now)?; // essai
            } else { // essai
                self.pop(at); // essai
            } // essai
        } // essai
        Ok(()) // essai
    } // essai

    fn overflows(&self, at: usize) -> bool { // essai
        self.neighbors
            .get(at) // essai
            .is_some_and(|n| n.queue.len() > QUEUE_FRAMES || n.bytes > self.queue_bytes) // essai
    } // essai

    /// Vrai si le moteur peut recevoir la plus ancienne trame de ce voisin.
    fn can_give(&self, at: usize) -> bool { // essai
        self.neighbors
            .get(at) // essai
            .is_some_and(|n| !n.waiting && !(n.parts.is_empty() && n.queue.is_empty())) // essai
    } // essai

    fn pop(&mut self, at: usize) -> Option<Frame> { // essai
        let neighbor = self.neighbors.get_mut(at)?; // essai
        let frame = neighbor.queue.pop_front()?; // essai
        neighbor.bytes = neighbor.bytes.saturating_sub(frame.bytes.len()); // essai
        Some(frame) // essai
    } // essai

    /// Retire la plus ancienne trame à donner au moteur. Une composite est découpée : le moteur ne
    /// dit pas quel lien une échéance a débloqué, et les voisins en attente reprennent d'autant
    /// plus vite qu'une trame différée demande peu de vérifications. Un élément en demande une,
    /// sauf un accusé de garde dont l'empreinte désigne plusieurs clés.
    ///
    /// Le booléen dit qu'une trame reçue est entamée : les éléments suivants ne comptent pas.
    fn next_item(&mut self, at: usize) -> Option<(Frame, bool)> { // essai
        if let Some(part) = self.neighbors.get_mut(at)?.parts.pop_front() { // essai
            return Some((part, false)); // essai
        } // essai
        let frame = self.pop(at)?; // essai
        let mut parts = split(&frame); // essai
        let Some(first) = parts.pop_front() else { // essai
            return Some((frame, true)); // essai
        }; // essai
        self.neighbors.get_mut(at)?.parts = parts; // essai
        Some((first, true)) // essai
    } // essai

    /// Donne au moteur la plus ancienne trame de ce voisin, ou l'élément suivant d'une composite.
    /// Rend 1 si une trame reçue est entamée, 0 sinon.
    fn give(&mut self, at: usize, now: HostTime) -> Result<usize, NodeError> { // essai
        let Some((frame, started)) = self.next_item(at) else { // essai
            return Ok(0); // essai
        }; // essai
        let Some(neighbor) = self.neighbors.get(at) else { // essai
            return Ok(0); // essai
        }; // essai
        let (from, peer) = (neighbor.link, neighbor.id); // essai
        let output = self
            .engine
            .handle(Event::FrameReceived { // essai
                from, // essai
                peer, // essai
                frame, // essai
                now, // essai
            }) // essai
            .map_err(|error| self.fail(error))?; // essai
        if output.ingestions.contains(&Ingestion::Deferred) { // essai
            if let Some(neighbor) = self.neighbors.get_mut(at) { // essai
                neighbor.waiting = true; // essai
            } // essai
        } // essai
        self.apply(output); // essai
        Ok(usize::from(started)) // essai
    } // essai

    /// Prochain voisin, à partir de `turn`, dont une trame peut être donnée au moteur.
    fn ready(&self) -> Option<usize> { // essai
        (self.turn..self.neighbors.len()) // essai
            .chain(0..self.turn) // essai
            .find(|&at| self.can_give(at)) // essai
    } // essai

    /// Donne au moteur les trames des files à tour de rôle, au plus [`FRAMES_PER_STEP`] par pas.
    /// Le compte est à part de celui des files pleines : un voisin qui inonde ne prend pas le
    /// tour des autres.
    fn serve(&mut self, served: &mut usize, now: HostTime) -> Result<(), NodeError> { // essai
        while *served < FRAMES_PER_STEP { // essai
            let Some(at) = self.ready() else { // essai
                break; // essai
            }; // essai
            self.turn = at + 1; // essai
            *served += self.give(at, now)?; // essai
        } // essai
        Ok(()) // essai
    } // essai

    /// Le moteur ne dit pas de quel lien est la trame qu'une échéance a traitée : les voisins en
    /// attente reprennent ensemble, quand il n'en garde plus aucune.
    fn release(&mut self) { // essai
        if self.neighbors.iter().any(|n| n.waiting) // essai
            && self.engine.metrics().levels().deferred_frames == 0
        { // essai
            for neighbor in &mut self.neighbors { // essai
                neighbor.waiting = false; // essai
            } // essai
        } // essai
    } // essai

    fn local_write(&mut self, write: LocalWrite, now: HostTime) -> Result<(), NodeError> { // essai
        match self.engine.handle(Event::LocalWrite { // essai
            write: write.clone(), // essai
            now, // essai
        }) { // essai
            Ok(output) => self.apply(output), // essai
            Err(error) => { // essai
                let storage = storage_failure(&error).cloned(); // essai
                self.notices.push(Notice::WriteRejected { write, error }); // essai
                if let Some(cause) = storage { // essai
                    return Err(self.halt(cause)); // essai
                } // essai
            } // essai
        } // essai
        Ok(()) // essai
    } // essai

    fn handle(&mut self, event: Event) -> Result<(), EngineError> { // essai
        let output = self.engine.handle(event)?; // essai
        self.apply(output); // essai
        Ok(()) // essai
    } // essai

    fn apply(&mut self, output: Output) { // essai
        for action in output.actions { // essai
            match action { // essai
                Action::Send { to, frame } => { // essai
                    // Le moteur n'émet que sur les liens des voisins, ouverts par `step` ou
                    // désignés par une trame reçue.
                    let Some(to) = self.neighbors.iter().find(|n| n.link == to).map(|n| n.id) // essai
                    else { // essai
                        continue; // essai
                    }; // essai
                    if let Err(error) = self.transport.send(&Destination::Peer(to), frame) { // essai
                        self.notices.push(Notice::SendFailed { to, error }); // essai
                    } // essai
                } // essai
                Action::Publish(update) => { // essai
                    self.notices.cancel_retracts(&update.entity); // essai
                    self.adapter.publish(update); // essai
                } // essai
                other => self.notices.push(Notice::Action(other)), // essai
            } // essai
        } // essai
    } // essai
} // essai

#[cfg(test)]
mod tests { // essai
    use super::*;

    #[test]
    fn publications_examine_no_more_notices_than_the_retractions_they_cancel() { // essai
        let name =
            |n: usize| -> EntityName { format!("/t1/c42/obs/track/{n}").parse().expect("nom") }; // essai
        let other = Notice::UnknownPeer(NodeId([9; 32])); // essai
        let mut notices = Notices::default(); // essai
        for n in 0..1_000 { // essai
            notices.push(other.clone()); // essai
            notices.push(Notice::Action(Action::Retract(name(n)))); // essai
        } // essai
        // Deux retraits du même nom, puis des publications sans retrait et les mêmes reprises.
        notices.push(Notice::Action(Action::Retract(name(0)))); // essai
        let examined: usize = (0..2_000) // essai
            .chain(0..2_000) // essai
            .map(|n| notices.cancel_retracts(&name(n))) // essai
            .sum(); // essai
        assert_eq!(examined, 1_001); // essai
        assert_eq!(notices.take(), vec![other; 1_000]); // essai
        assert_eq!( // essai
            notices.cancel_retracts(&name(0)), // essai
            0, // essai
            "rien ne reste après remise"
        ); // essai
        assert_eq!(notices.take(), []); // essai
    } // essai

    #[test]
    fn a_storage_failure_is_recognised_in_both_its_forms() { // essai
        let cause = StoreError::Corrupted; // essai
        for error in [
            EngineError::Store(cause.clone()), // essai
            EngineError::Reconcile(ReconcileError::Store(cause.clone())), // essai
        ] { // essai
            assert_eq!(storage_failure(&error), Some(&cause), "{error}"); // essai
        } // essai
        for error in [
            EngineError::Reconcile(ReconcileError::Malformed), // essai
            EngineError::UnsupportedClass(mx_core::DataClass::Order), // essai
        ] { // essai
            assert_eq!(storage_failure(&error), None, "{error}"); // essai
        } // essai
    } // essai
} // essai
