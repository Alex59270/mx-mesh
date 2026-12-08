use std::collections::BTreeSet;

use mx_core::{
    DataClass, EntityName, Hlc, HlcError, Millis, OpId, Operation, OperationError, Priority,
    PublicKey, UnixMillis, VerifiedOp, DEFAULT_MAX_DRIFT_MS,
};
use mx_crypto::{open, seal, OpenError, SealError};
use mx_dag::{fold_heads, DagError};
use mx_ports::{EntityUpdate, Frame, Inserted, LocalWrite, Signer, Store, StoreError};
use mx_registry::Registry;

use crate::frame::{decode_frame, encode_envelope_frame, FrameBody, FrameError};

/// Identifiant d'un lien du nœud. Le moteur ne l'interprète pas : l'appelant associe chaque
/// identifiant à une instance de `Transport`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LinkId(pub u32);

/// Budget de trame, en octets, en-tête de transport non compris.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameBudget(pub usize);

/// Budget de trame par défaut : 200 o.
pub const DEFAULT_FRAME_BUDGET: FrameBudget = FrameBudget(200);

/// Réglages du moteur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct EngineConfig {
    /// Avance maximale du HLC d'une opération reçue sur le temps de l'événement.
    pub max_drift: Millis,
    /// Taille maximale d'une trame émise.
    pub frame_budget: FrameBudget,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_drift: Millis(DEFAULT_MAX_DRIFT_MS),
            frame_budget: DEFAULT_FRAME_BUDGET,
        }
    }
}

/// Ce que l'appelant remet au moteur. `now` est le temps physique de l'appelant.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    LocalWrite {
        write: LocalWrite,
        now: UnixMillis,
    },
    /// `from` est le lien d'où la trame est arrivée.
    FrameReceived {
        from: LinkId,
        frame: Frame,
        now: UnixMillis,
    },
    Tick {
        now: UnixMillis,
    },
    LinkUp {
        link: LinkId,
    },
    LinkDown {
        link: LinkId,
    },
}

/// Ce que le moteur demande à l'appelant de faire.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Action {
    Send { to: LinkId, frame: Frame },
    Publish(EntityUpdate),
}

/// Sort de l'opération présentée au journal.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Ingestion {
    Inserted(OpId),
    AlreadyPresent(OpId),
    Refused(Refusal),
}

/// Motif pour lequel une trame reçue n'entre pas dans le journal.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Refusal {
    #[error("trame refusée : {0}")]
    Frame(#[from] FrameError),
    #[error("enveloppe non vérifiée : {0}")]
    Unverified(OpenError),
    #[error("opération de classe {0:?}, que cette version du moteur ne traite pas")]
    UnsupportedClass(DataClass),
    #[error("auteur {author:?} non autorisé à {hlc:?}")]
    Unauthorized { author: PublicKey, hlc: Hlc },
    #[error("horloge : {0}")]
    Clock(HlcError),
    #[error("parents absents du journal : {0:?}")]
    MissingParents(Vec<OpId>),
    #[error("le parent {parent:?} n'appartient pas à l'entité {entity:?}")]
    ForeignParent { parent: OpId, entity: EntityName },
}

/// Résultat de [`Engine::handle`] : les actions, dans l'ordre, et le sort de l'opération
/// présentée au journal par l'événement, s'il y en avait une.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Output {
    pub actions: Vec<Action>,
    pub ingestion: Option<Ingestion>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EngineError {
    #[error("écriture locale de classe {0:?}, que cette version du moteur ne traite pas")]
    UnsupportedClass(DataClass),
    #[error("horloge : {0}")]
    Clock(#[from] HlcError),
    #[error("opération locale invalide : {0}")]
    Operation(#[from] OperationError),
    #[error("scellement de l'opération locale : {0}")]
    Seal(#[from] SealError),
    #[error("ouverture de l'opération locale : {0}")]
    Open(#[from] OpenError),
    #[error("stockage : {0}")]
    Store(#[from] StoreError),
    #[error("trame de l'opération locale : {0}")]
    Frame(#[from] FrameError),
    #[error("journal : {0}")]
    Journal(DagError),
}

impl From<DagError> for EngineError {
    fn from(error: DagError) -> Self {
        match error {
            DagError::Store(error) => Self::Store(error),
            other => Self::Journal(other),
        }
    }
}

/// Nœud mx sans entrées-sorties : une machine à états synchrone.
#[derive(Debug)]
pub struct Engine<S, G> {
    store: S,
    signer: G,
    registry: Registry,
    config: EngineConfig,
    links: BTreeSet<LinkId>,
    clock: Hlc,
}

impl<S: Store, G: Signer> Engine<S, G> {
    /// `registry` décide quels auteurs sont admis à la réception.
    #[must_use]
    pub fn new(store: S, signer: G, registry: Registry, config: EngineConfig) -> Self {
        Self {
            store,
            signer,
            registry,
            config,
            links: BTreeSet::new(),
            clock: Hlc::default(),
        }
    }

    #[must_use]
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Traite un événement.
    ///
    /// # Errors
    ///
    /// [`EngineError`] pour une écriture locale impossible ou une panne du stockage. Une
    /// trame reçue refusée n'est pas une erreur : c'est [`Ingestion::Refused`].
    pub fn handle(&mut self, event: Event) -> Result<Output, EngineError> {
        match event {
            Event::LocalWrite { write, now } => self.local_write(write, now),
            Event::FrameReceived { frame, now, .. } => self.receive(&frame, now),
            Event::Tick { .. } => Ok(Output::default()),
            Event::LinkUp { link } => {
                self.links.insert(link);
                Ok(Output::default())
            }
            Event::LinkDown { link } => {
                self.links.remove(&link);
                Ok(Output::default())
            }
        }
    }

    fn local_write(&mut self, write: LocalWrite, now: UnixMillis) -> Result<Output, EngineError> {
        let (mut built, last) = self.plan_write(&write, now)?;
        let update = update_of(last.verified.op());
        let id = last.verified.id();
        built.push(last);
        let mut actions = vec![Action::Publish(update)];
        for item in &built {
            actions.extend(self.links.iter().map(|&to| Action::Send {
                to,
                frame: item.frame.clone(),
            }));
        }
        for item in built {
            let hlc = item.verified.op().hlc();
            mx_dag::insert(&mut self.store, item.verified)?;
            self.clock = hlc;
        }
        Ok(Output {
            actions,
            ingestion: Some(Ingestion::Inserted(id)),
        })
    }

    fn plan_write(
        &self,
        write: &LocalWrite,
        now: UnixMillis,
    ) -> Result<(Vec<Built>, Built), EngineError> {
        let class = write.entity.class();
        let parents = match class {
            DataClass::Obs => Vec::new(),
            DataClass::State => self.store.heads(&write.entity)?,
            DataClass::Order => return Err(EngineError::UnsupportedClass(class)),
        };
        let mut clock = self.clock;
        let mut merges = Vec::new();
        let parents = fold_heads(parents, |group| {
            clock = clock.local_write(now)?;
            let merge = self.build(&write.entity, group, clock, write.priority, Vec::new())?;
            let id = merge.verified.id();
            merges.push(merge);
            Ok::<_, EngineError>(id)
        })?;
        clock = clock.local_write(now)?;
        let last = self.build(
            &write.entity,
            &parents,
            clock,
            write.priority,
            write.payload.clone(),
        )?;
        Ok((merges, last))
    }

    fn build(
        &self,
        entity: &EntityName,
        parents: &[OpId],
        hlc: Hlc,
        priority: Priority,
        payload: Vec<u8>,
    ) -> Result<Built, EngineError> {
        let op = Operation::new(
            entity.clone(),
            parents.to_vec(),
            hlc,
            self.signer.public_key(),
            priority,
            payload,
        )?;
        let envelope = seal(&op, &self.signer)?;
        let frame = encode_envelope_frame(&envelope, self.config.frame_budget.0)?;
        let verified = open(envelope)?;
        Ok(Built { verified, frame })
    }

    fn receive(&mut self, frame: &Frame, now: UnixMillis) -> Result<Output, EngineError> {
        let (verified, clock) = match self.admit(frame, now) {
            Ok(admitted) => admitted,
            Err(refusal) => return Ok(refused(refusal)),
        };
        let id = verified.id();
        let update = update_of(verified.op());
        let entity = verified.op().id().clone();
        let inserted = match mx_dag::insert(&mut self.store, verified) {
            Ok(inserted) => inserted,
            Err(DagError::MissingParents(missing)) => {
                return Ok(refused(Refusal::MissingParents(missing)))
            }
            Err(DagError::ForeignParent { parent, entity }) => {
                return Ok(refused(Refusal::ForeignParent { parent, entity }))
            }
            Err(other) => return Err(other.into()),
        };
        self.clock = clock;
        match inserted {
            Inserted::AlreadyPresent => Ok(Output {
                actions: Vec::new(),
                ingestion: Some(Ingestion::AlreadyPresent(id)),
            }),
            Inserted::New => {
                let publish = match entity.class() {
                    DataClass::Obs => self
                        .store
                        .latest_obs(&entity)?
                        .is_some_and(|latest| latest.id() == id),
                    DataClass::State | DataClass::Order => true,
                };
                Ok(Output {
                    actions: if publish {
                        vec![Action::Publish(update)]
                    } else {
                        Vec::new()
                    },
                    ingestion: Some(Ingestion::Inserted(id)),
                })
            }
        }
    }

    fn admit(&self, frame: &Frame, now: UnixMillis) -> Result<(VerifiedOp, Hlc), Refusal> {
        let FrameBody::Envelope(envelope) = decode_frame(frame)?;
        let verified = open(envelope).map_err(Refusal::Unverified)?;
        let op = verified.op();
        if op.class() == DataClass::Order {
            return Err(Refusal::UnsupportedClass(op.class()));
        }
        if !self.registry.is_authorized(&op.author(), op.hlc()) {
            return Err(Refusal::Unauthorized {
                author: op.author(),
                hlc: op.hlc(),
            });
        }
        let clock = self
            .clock
            .receive(op.hlc(), now, self.config.max_drift.0)
            .map_err(Refusal::Clock)?;
        Ok((verified, clock))
    }
}

struct Built {
    verified: VerifiedOp,
    frame: Frame,
}

fn refused(refusal: Refusal) -> Output {
    Output {
        actions: Vec::new(),
        ingestion: Some(Ingestion::Refused(refusal)),
    }
}

fn update_of(op: &Operation) -> EntityUpdate {
    EntityUpdate {
        entity: op.id().clone(),
        hlc: op.hlc(),
        value: op.payload().to_vec(),
    }
}
