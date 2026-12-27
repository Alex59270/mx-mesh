use mx_core::{NodeId, OpId, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    Action, Engine, EngineError, Event, HostTime, LinkId, Output, DEFAULT_SYNC_PERIOD,
};
use mx_ports::{
    Adapter, Destination, Frame, LocalWrite, ReconcileError, Store, StoreError, Transport,
    TransportError,
};
use mx_store_mem::MemStore;

pub(crate) type NodeEngine<S> = Engine<S, Ed25519Signer>;

const WRITES_PER_STEP: usize = 64;
const FRAMES_PER_STEP: usize = 64;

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

/// Nœud assemblé par [`NodeBuilder`](crate::NodeBuilder), piloté par la boucle de l'hôte : aucun
/// fil d'exécution, aucune lecture d'horloge.
#[derive(Debug)]
pub struct Node<A, T, S = MemStore> {
    engine: NodeEngine<S>,
    adapter: A,
    transport: T,
    neighbors: Vec<(LinkId, NodeId)>,
    opened: bool,
    /// Le dernier `step` s'est arrêté à une de ses bornes.
    backlog: bool,
    /// Heure murale du dernier appel daté.
    last: Option<UnixMillis>,
    stopped: Option<Stop>,
    notices: Vec<Notice>,
}

fn storage_failure(error: &EngineError) -> Option<&StoreError> {
    match error {
        EngineError::Store(cause) | EngineError::Reconcile(ReconcileError::Store(cause)) => {
            Some(cause)
        }
        _ => None,
    }
}

impl<A: Adapter, T: Transport, S: Store> Node<A, T, S> {
    pub(crate) fn new(
        engine: NodeEngine<S>,
        adapter: A,
        transport: T,
        neighbors: Vec<NodeId>,
        notices: Vec<Notice>,
    ) -> Self {
        Self {
            engine,
            adapter,
            transport,
            neighbors: (0..).map(LinkId).zip(neighbors).collect(),
            opened: false,
            backlog: false,
            last: None,
            stopped: None,
            notices,
        }
    }

    /// Fait tout ce qui est prêt à `now` puis rend la main : au premier appel, ouvre un lien par
    /// voisin ; puis au plus 64 écritures de l'adaptateur, au plus 64 trames reçues, puis les
    /// échéances. Les publications vont à l'adaptateur, les trames au transport. Ce que
    /// [`NodeBuilder::build`](crate::NodeBuilder::build) signale du journal est rendu une fois, en
    /// tête, par le premier `step` réussi, par [`shutdown`](Self::shutdown) s'il est appelé avant
    /// tout `step`, ou dans [`NodeError::Storage`] si le stockage échoue avant.
    ///
    /// Rend ce que ni l'un ni l'autre ne peut porter. `Ok` ne dit pas que les trames sont
    /// arrivées, ni que les écritures sont faites : voir [`Notice`]. Une opération reçue que le
    /// moteur refuse n'est pas signalée.
    ///
    /// # Errors
    ///
    /// [`NodeError::Stopped`] après [`shutdown`](Self::shutdown). [`NodeError::Storage`] si le
    /// stockage échoue : le nœud s'arrête à cet échec, sans autre écriture, trame ni échéance, et
    /// tout appel suivant rend la même cause. Ce qui n'a pas été retiré de l'adaptateur ou du
    /// transport y reste. Rien de ce qui a échoué n'est émis ni publié, mais le journal peut en
    /// avoir enregistré une partie ; ce qui a été émis ou publié plus tôt dans le même `step`
    /// l'était. [`NodeError::Engine`] si le moteur échoue autrement sur une ouverture de lien,
    /// une trame ou l'échéance : le nœud continue, et les notifications déjà recueillies sont
    /// rendues par le prochain `step` ou `shutdown` réussi.
    pub fn step(&mut self, now: HostTime) -> Result<Vec<Notice>, NodeError> {
        self.running()?;
        self.last = Some(now.unix);
        if !self.opened {
            for (link, _) in self.neighbors.clone() {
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
        let mut frames = 0;
        while frames < FRAMES_PER_STEP {
            let Some((peer, frame)) = self.transport.poll_recv() else {
                break;
            };
            frames += 1;
            self.receive(peer, frame, now)
                .map_err(|error| self.fail(error))?;
        }
        self.backlog = writes == WRITES_PER_STEP || frames == FRAMES_PER_STEP;
        self.handle(Event::Tick { now })
            .map_err(|error| self.fail(error))?;
        Ok(core::mem::take(&mut self.notices))
    }

    /// Arrête le nœud : fait les écritures que l'adaptateur a en attente, jusqu'à ce que
    /// `poll_write` rende `None` (l'hôte doit donc avoir cessé d'en produire), puis refuse tout
    /// appel. Aucune trame reçue n'est plus lue. Appelé avant tout `step`, il rend aussi ce que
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
        Ok(core::mem::take(&mut self.notices))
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
            notices: core::mem::take(&mut self.notices),
        }
    }

    fn fail(&mut self, error: EngineError) -> NodeError {
        match storage_failure(&error) {
            Some(cause) => self.halt(cause.clone()),
            None => NodeError::Engine(error),
        }
    }

    fn receive(&mut self, peer: NodeId, frame: Frame, now: HostTime) -> Result<(), EngineError> {
        let Some((from, _)) = self.neighbors.iter().find(|n| n.1 == peer).copied() else {
            self.notices.push(Notice::UnknownPeer(peer));
            return Ok(());
        };
        let output = self.engine.handle(Event::FrameReceived {
            from,
            peer,
            frame,
            now,
        })?;
        self.apply(output);
        Ok(())
    }

    fn local_write(&mut self, write: LocalWrite, now: HostTime) -> Result<(), NodeError> {
        match self.engine.handle(Event::LocalWrite {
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

    fn handle(&mut self, event: Event) -> Result<(), EngineError> {
        let output = self.engine.handle(event)?;
        self.apply(output);
        Ok(())
    }

    fn apply(&mut self, output: Output) {
        for action in output.actions {
            match action {
                Action::Send { to, frame } => {
                    // Le moteur n'émet que sur les liens des voisins, ouverts par `step` ou
                    // désignés par une trame reçue.
                    let Some((_, to)) = self.neighbors.iter().find(|n| n.0 == to).copied() else {
                        continue;
                    };
                    if let Err(error) = self.transport.send(&Destination::Peer(to), frame) {
                        self.notices.push(Notice::SendFailed { to, error });
                    }
                }
                Action::Publish(update) => self.adapter.publish(update),
                other => self.notices.push(Notice::Action(other)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
