use mx_core::{NodeId, OpId, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    Action, Engine, EngineError, Event, HostTime, LinkId, Output, DEFAULT_SYNC_PERIOD,
};
use mx_ports::{Adapter, Destination, Frame, LocalWrite, Store, Transport, TransportError};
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
}

/// Ce que ni l'[`Adapter`] ni le [`Transport`] ne portent : ce que le nœud n'a pas pu leur
/// remettre, et ce qu'il signale du journal relu au démarrage.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Notice {
    /// Action du moteur autre que `Send` et `Publish`, qui sont traitées par le nœud.
    Action(Action),
    /// Écriture retirée de l'adaptateur sur laquelle le moteur a échoué. Refusée, elle n'a rien
    /// changé ; sur une panne du stockage, elle a pu être enregistrée en partie.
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
    /// Clé visée par une révocation du journal signée hors de l'ancre, et que le registre rebâti
    /// ne révoque pas, même si des clés de l'ancre l'avaient aussi signée sans suffire. La clé
    /// peut n'avoir jamais été révoquée, si la signature retirée ne suffisait pas
    /// ([`Registry::lost_revocation`]).
    ///
    /// [`Registry::lost_revocation`]: mx_registry::Registry::lost_revocation
    RevocationLost(PublicKey),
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
    stopped: bool,
    notices: Vec<Notice>,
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
            stopped: false,
            notices,
        }
    }

    /// Fait tout ce qui est prêt à `now` puis rend la main : au premier appel, ouvre un lien par
    /// voisin ; puis au plus 64 écritures de l'adaptateur, au plus 64 trames reçues, puis les
    /// échéances. Les publications vont à l'adaptateur, les trames au transport. Ce que
    /// [`NodeBuilder::build`](crate::NodeBuilder::build) signale du journal est rendu une fois, en
    /// tête, par le premier `step` réussi.
    ///
    /// Rend ce que ni l'un ni l'autre ne peut porter. `Ok` ne dit pas que les trames sont
    /// arrivées, ni que les écritures sont faites : voir [`Notice`]. Une opération reçue que le
    /// moteur refuse n'est pas signalée.
    ///
    /// # Errors
    ///
    /// [`NodeError::Stopped`] après [`shutdown`](Self::shutdown). [`NodeError::Engine`] si le
    /// moteur échoue sur une ouverture de lien, une trame ou l'échéance : les notifications déjà
    /// recueillies sont alors rendues par le prochain `step` ou `shutdown` réussi.
    pub fn step(&mut self, now: HostTime) -> Result<Vec<Notice>, NodeError> {
        self.running()?;
        self.last = Some(now.unix);
        if !self.opened {
            for (link, _) in self.neighbors.clone() {
                self.handle(Event::LinkUp { link, now })?;
            }
            self.opened = true;
        }
        let mut writes = 0;
        while writes < WRITES_PER_STEP {
            let Some(write) = self.adapter.poll_write() else {
                break;
            };
            writes += 1;
            self.local_write(write, now);
        }
        let mut frames = 0;
        while frames < FRAMES_PER_STEP {
            let Some((peer, frame)) = self.transport.poll_recv() else {
                break;
            };
            frames += 1;
            self.receive(peer, frame, now)?;
        }
        self.backlog = writes == WRITES_PER_STEP || frames == FRAMES_PER_STEP;
        self.handle(Event::Tick { now })?;
        Ok(core::mem::take(&mut self.notices))
    }

    /// Arrête le nœud : fait les écritures que l'adaptateur a en attente, jusqu'à ce que
    /// `poll_write` rende `None` (l'hôte doit donc avoir cessé d'en produire), puis refuse tout
    /// appel. Aucune trame reçue n'est plus lue.
    ///
    /// `Ok` ne dit pas que les voisins les ont reçues : une écriture `Routine` reste dans la file
    /// d'émission et ne partira pas, un lien que le voisin n'a pas encore ouvert n'émet rien, et
    /// avec le journal en mémoire tout est perdu à la destruction du nœud.
    ///
    /// # Errors
    ///
    /// [`NodeError::Stopped`] si le nœud est déjà arrêté. Une écriture refusée n'est pas une
    /// erreur : c'est un [`Notice::WriteRejected`].
    pub fn shutdown(&mut self, now: HostTime) -> Result<Vec<Notice>, NodeError> {
        self.running()?;
        while let Some(write) = self.adapter.poll_write() {
            self.local_write(write, now);
        }
        self.stopped = true;
        Ok(core::mem::take(&mut self.notices))
    }

    /// L'hôte confirme le temps Unix de `now`, après une correction NTP ou GPS
    /// ([`Engine::confirm_wall_clock`]).
    ///
    /// # Errors
    ///
    /// [`NodeError::Stopped`] après [`shutdown`](Self::shutdown).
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
        if self.stopped {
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
        if self.stopped {
            Err(NodeError::Stopped)
        } else {
            Ok(())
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

    fn local_write(&mut self, write: LocalWrite, now: HostTime) {
        match self.engine.handle(Event::LocalWrite {
            write: write.clone(),
            now,
        }) {
            Ok(output) => self.apply(output),
            Err(error) => self.notices.push(Notice::WriteRejected { write, error }),
        }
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
