use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;

use mx_core::{
    AuthorFingerprint, DataClass, EntityName, Envelope, Hlc, HlcError, Millis, OpId, Operation,
    OperationError, ParentPrefix, Priority, PublicKey, ShortNameId, UnixMillis, VerifiedOp,
    DEFAULT_MAX_DRIFT_MS,
};
use mx_crypto::{
    author_fingerprint, envelope_digest, open, open_batch, open_compressed, open_compressed_batch,
    open_compressed_proof, open_proof, seal, BatchResolveError, EnvelopeDigest, NameDictionary,
    OpenError, ResolveError, SealError,
};
use mx_dag::{entity_ops, fold_heads, parents_by_prefix, Admission, DagError, WaitingBuffer};
use mx_ports::{EntityUpdate, Frame, Inserted, LocalWrite, Signer, Store, StoreError};
use mx_registry::{Registry, RegistryError, RESERVED_CELL};

use crate::emission::{encode_op_frame, encode_reply_frame, short_name_suffices};
use crate::frame::{
    decode_frame, encode_parents_request_frame, FrameBody, FrameError, ParentsRequest,
    MAX_REQUEST_REFS,
};
use crate::resolver::EngineResolver;

/// Identifiant d'un lien du nœud. Le moteur ne l'interprète pas : l'appelant associe chaque
/// identifiant à une instance de `Transport`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LinkId(pub u32);

/// Budget de trame, en octets, en-tête de transport non compris.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameBudget(pub usize);

/// Budget de trame par défaut : 200 o.
pub const DEFAULT_FRAME_BUDGET: FrameBudget = FrameBudget(200);

/// Nombre de noms que le dictionnaire du moteur retient par défaut.
pub const DEFAULT_NAME_DICTIONARY_CAPACITY: NonZeroUsize = match NonZeroUsize::new(1_024) {
    Some(capacity) => capacity,
    None => NonZeroUsize::MIN,
};

/// Nombre d'opérations vérifiées que le moteur garde en attente de parents par défaut.
pub const DEFAULT_PARENTS_WAIT_CAPACITY: NonZeroUsize = match NonZeroUsize::new(64) {
    Some(capacity) => capacity,
    None => NonZeroUsize::MIN,
};

/// Nombre de trames non vérifiées que le moteur garde en attente de références par défaut.
pub const DEFAULT_UNVERIFIED_WAIT_CAPACITY: NonZeroUsize = match NonZeroUsize::new(16) {
    Some(capacity) => capacity,
    None => NonZeroUsize::MIN,
};

/// Nombre de relances d'une demande de parents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryLimit(pub u32);

/// Nombre de relances par défaut avant l'abandon d'une opération en attente.
pub const DEFAULT_PARENTS_RETRY_LIMIT: RetryLimit = RetryLimit(3);

/// Délai par défaut avant la première relance d'une demande de parents.
pub const DEFAULT_PARENTS_RETRY_DELAY: Millis = Millis(1_000);

/// Durée par défaut sans opération reçue ni écrite au bout de laquelle une entité est marquée
/// inactive dans le dictionnaire de noms (5 minutes).
pub const DEFAULT_ENTITY_INACTIVITY: Millis = Millis(300_000);

/// Réglages du moteur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct EngineConfig {
    /// Avance maximale du HLC d'une opération reçue sur le temps de l'événement.
    pub max_drift: Millis,
    /// Taille maximale d'une trame émise.
    pub frame_budget: FrameBudget,
    /// Capacité du dictionnaire des noms d'entité appris.
    pub name_dictionary_capacity: NonZeroUsize,
    /// Durée sans opération reçue ni écrite avant qu'une entité soit marquée inactive.
    pub entity_inactivity: Millis,
    /// Capacité du tampon des opérations vérifiées en attente de parents.
    pub parents_wait_capacity: NonZeroUsize,
    /// Capacité du tampon des trames non vérifiées, en attente d'une référence ou d'un auteur.
    pub unverified_wait_capacity: NonZeroUsize,
    /// Relances d'une demande de parents sans réponse, avant l'abandon de l'opération.
    pub parents_retry_limit: RetryLimit,
    /// Délai avant la première relance ; il double à chaque relance.
    pub parents_retry_delay: Millis,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_drift: Millis(DEFAULT_MAX_DRIFT_MS),
            frame_budget: DEFAULT_FRAME_BUDGET,
            name_dictionary_capacity: DEFAULT_NAME_DICTIONARY_CAPACITY,
            entity_inactivity: DEFAULT_ENTITY_INACTIVITY,
            parents_wait_capacity: DEFAULT_PARENTS_WAIT_CAPACITY,
            unverified_wait_capacity: DEFAULT_UNVERIFIED_WAIT_CAPACITY,
            parents_retry_limit: DEFAULT_PARENTS_RETRY_LIMIT,
            parents_retry_delay: DEFAULT_PARENTS_RETRY_DELAY,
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
    /// L'opération est vérifiée mais des parents manquent : elle attend dans le tampon, et ces
    /// parents ont été demandés au lien d'origine.
    AwaitingParents {
        id: OpId,
        missing: Vec<OpId>,
    },
    /// La trame n'est pas vérifiable : une référence (nom, parent) ou l'auteur n'est pas résolu.
    /// Elle attend dans le tampon des trames non vérifiées ; les noms et parents ont été
    /// demandés au lien d'origine, l'auteur jamais.
    AwaitingReferences {
        digest: EnvelopeDigest,
        missing: MissingData,
    },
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
    #[error("opération de registre refusée à la réception : {0}")]
    Registry(#[from] RegistryError),
    #[error("le parent {parent:?} n'appartient pas à l'entité {entity:?}")]
    ForeignParent { parent: OpId, entity: EntityName },
    #[error("forme compressée refusée : {0}")]
    Resolve(#[from] ResolveError),
    #[error("lot compressé refusé : {0}")]
    ResolveBatch(#[from] BatchResolveError),
}

/// Références d'une forme compressée que le récepteur ne sait pas résoudre, dans l'ordre du
/// fil et sans doublon.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissingData {
    pub names: Vec<ShortNameId>,
    pub authors: Vec<AuthorFingerprint>,
    pub parents: Vec<ParentPrefix>,
}

impl MissingData {
    fn push_unique<T: PartialEq>(into: &mut Vec<T>, items: impl IntoIterator<Item = T>) {
        for item in items {
            if !into.contains(&item) {
                into.push(item);
            }
        }
    }
}

/// Ce qu'ouvrir le corps d'une trame donne : les opérations vérifiées, ou ce qu'il manque pour
/// les vérifier.
enum Opened {
    Ops(Vec<VerifiedOp>),
    Unresolved(MissingData),
}

fn single(result: Result<VerifiedOp, ResolveError>) -> Result<Opened, Refusal> {
    match result {
        Ok(verified) => Ok(Opened::Ops(vec![verified])),
        Err(ResolveError::Unresolved {
            name,
            author,
            parents,
        }) => Ok(Opened::Unresolved(MissingData {
            names: name.into_iter().collect(),
            authors: author.into_iter().collect(),
            parents,
        })),
        Err(other) => Err(Refusal::Resolve(other)),
    }
}

fn batch(result: Result<Vec<VerifiedOp>, BatchResolveError>) -> Result<Opened, Refusal> {
    match result {
        Ok(ops) => Ok(Opened::Ops(ops)),
        Err(BatchResolveError::Unresolved { entries }) => {
            let mut missing = MissingData::default();
            for entry in entries {
                MissingData::push_unique(&mut missing.names, entry.name);
                MissingData::push_unique(&mut missing.authors, entry.author);
                MissingData::push_unique(&mut missing.parents, entry.parents);
            }
            Ok(Opened::Unresolved(missing))
        }
        Err(other) => Err(Refusal::ResolveBatch(other)),
    }
}

/// Résultat de [`Engine::handle`] : les actions, dans l'ordre, et le sort de chaque opération
/// présentée au journal par l'événement, dans l'ordre du fil (une trame refusée avant toute
/// opération compte pour un refus).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Output {
    pub actions: Vec<Action>,
    pub ingestions: Vec<Ingestion>,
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
    #[error("écriture de registre refusée : {0}")]
    Registry(#[from] RegistryError),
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
    names: NameDictionary,
    active_entities: BTreeMap<EntityName, ActiveEntity>,
    name_stamp: u64,
    config: EngineConfig,
    links: BTreeSet<LinkId>,
    clock: Hlc,
    awaiting: WaitingBuffer<OpId, Awaiting>,
    unverified: WaitingBuffer<EnvelopeDigest, Unresolved>,
    abandoned: u64,
    evicted: u64,
    deactivated: u64,
    equivocations: BTreeMap<PublicKey, u64>,
}

impl<S: Store, G: Signer> Engine<S, G> {
    /// `registry` décide quels auteurs sont admis à la réception.
    #[must_use]
    pub fn new(store: S, signer: G, registry: Registry, config: EngineConfig) -> Self {
        Self {
            store,
            signer,
            registry,
            names: NameDictionary::new(config.name_dictionary_capacity),
            active_entities: BTreeMap::new(),
            name_stamp: 0,
            config,
            links: BTreeSet::new(),
            clock: Hlc::default(),
            awaiting: WaitingBuffer::new(config.parents_wait_capacity),
            unverified: WaitingBuffer::new(config.unverified_wait_capacity),
            abandoned: 0,
            evicted: 0,
            deactivated: 0,
            equivocations: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Instant du prochain `Tick` utile : la prochaine relance ou le prochain abandon dû.
    /// `None` quand rien n'attend dans les deux tampons.
    #[must_use]
    pub fn next_deadline(&self) -> Option<UnixMillis> {
        let verified = self.awaiting.iter().map(|(_, entry)| entry.retry.due);
        let unverified = self.unverified.iter().map(|(_, entry)| entry.retry.due);
        verified.chain(unverified).min()
    }

    /// Entrées abandonnées faute de réponse après toutes les relances, depuis la création,
    /// dans les deux tampons d'attente.
    #[must_use]
    pub fn abandoned(&self) -> u64 {
        self.abandoned
    }

    /// Entrées évincées d'un tampon d'attente plein, depuis la création, dans les deux
    /// tampons ; distinct de [`Engine::abandoned`].
    #[must_use]
    pub fn evicted(&self) -> u64 {
        self.evicted
    }

    /// Entités marquées inactives dans le dictionnaire de noms sur `Tick`, depuis la création.
    #[must_use]
    pub fn deactivated(&self) -> u64 {
        self.deactivated
    }

    /// Équivoques détectées à l'insertion pour `author`, depuis la création.
    #[must_use]
    pub fn equivocations(&self, author: &PublicKey) -> u64 {
        self.equivocations.get(author).copied().unwrap_or(0)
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
            Event::FrameReceived { from, frame, now } => self.receive(from, &frame, now),
            Event::Tick { now } => Ok(self.tick(now)),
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
        let registry = self.stage_registry(&last.verified)?;
        let update = update_of(last.verified.op());
        let id = last.verified.id();
        built.push(last);
        let mut actions = Vec::new();
        if registry.is_none() {
            actions.push(Action::Publish(update));
        }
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
        self.learn_name(&write.entity, now);
        if let Some(registry) = registry {
            self.registry = registry;
        }
        Ok(Output {
            actions,
            ingestions: vec![Ingestion::Inserted(id)],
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
        let short_name = short_name_suffices(&self.names, &write.entity);
        let mut clock = self.clock;
        let mut merges = Vec::new();
        let parents = fold_heads(parents, |group| {
            clock = clock.local_write(now)?;
            let merge = self.build(
                &write.entity,
                group,
                clock,
                write.priority,
                Vec::new(),
                short_name,
            )?;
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
            short_name,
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
        short_name: bool,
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
        let frame = encode_op_frame(&envelope, short_name, self.config.frame_budget.0)?;
        let verified = open(envelope)?;
        Ok(Built { verified, frame })
    }

    fn receive(
        &mut self,
        from: LinkId,
        frame: &Frame,
        now: UnixMillis,
    ) -> Result<Output, EngineError> {
        let body = match decode_frame(frame) {
            Ok(FrameBody::ParentsRequest(request)) => return self.answer(from, &request),
            Ok(body) => body,
            Err(error) => return Ok(refused(error.into())),
        };
        let opened = match self.open_body(&body)? {
            Ok(opened) => opened,
            Err(refusal) => return Ok(refused(refusal)),
        };
        let mut output = Output::default();
        match opened {
            Opened::Ops(ops) => {
                for verified in ops {
                    let ingestion = self.ingest(verified, from, now, &mut output.actions)?;
                    output.ingestions.push(ingestion);
                }
            }
            Opened::Unresolved(missing) => {
                let ingestion = self.wait_for_references(frame, missing, from, now, &mut output)?;
                output.ingestions.push(ingestion);
            }
        }
        self.settle(now, &mut output)?;
        Ok(output)
    }

    fn tick(&mut self, now: UnixMillis) -> Output {
        let limit = self.config.parents_retry_limit.0;
        let mut actions = Vec::new();
        let mut given_up = Vec::new();
        for (id, entry) in self.awaiting.iter_mut() {
            match entry.retry.step(now, limit) {
                Step::Idle => {}
                Step::Resend(action) => actions.push(action),
                Step::GiveUp => given_up.push(*id),
            }
        }
        let mut given_up_frames = Vec::new();
        for (digest, entry) in self.unverified.iter_mut() {
            match entry.retry.step(now, limit) {
                Step::Idle => {}
                Step::Resend(action) => actions.push(action),
                Step::GiveUp => given_up_frames.push(*digest),
            }
        }
        for id in given_up {
            self.awaiting.remove(&id);
            self.abandoned = self.abandoned.saturating_add(1);
        }
        for digest in given_up_frames {
            self.unverified.remove(&digest);
            self.abandoned = self.abandoned.saturating_add(1);
        }
        self.deactivate_inactive(now);
        Output {
            actions,
            ingestions: Vec::new(),
        }
    }

    fn learn_name(&mut self, entity: &EntityName, now: UnixMillis) {
        self.names.learn(entity);
        self.name_stamp = self.name_stamp.saturating_add(1);
        let due = UnixMillis(now.0.saturating_add(self.config.entity_inactivity.0));
        self.active_entities.insert(
            entity.clone(),
            ActiveEntity {
                due,
                stamp: self.name_stamp,
            },
        );
        if self.active_entities.len() > self.config.name_dictionary_capacity.get() {
            if let Some(victim) = self
                .active_entities
                .iter()
                .min_by_key(|(_, entry)| entry.stamp)
                .map(|(name, _)| name.clone())
            {
                self.active_entities.remove(&victim);
            }
        }
    }

    fn deactivate_inactive(&mut self, now: UnixMillis) {
        let mut inactive = Vec::new();
        for (entity, entry) in &self.active_entities {
            if entry.due <= now {
                inactive.push(entity.clone());
            }
        }
        for entity in inactive {
            self.active_entities.remove(&entity);
            self.names.deactivate(&entity);
            self.deactivated = self.deactivated.saturating_add(1);
        }
    }

    fn answer(&self, to: LinkId, request: &ParentsRequest) -> Result<Output, EngineError> {
        let mut actions = Vec::new();
        for &prefix in request.prefixes() {
            for id in parents_by_prefix(&self.store, prefix)? {
                let Some(held) = self.store.get(&id)? else {
                    continue;
                };
                if let Some(frame) =
                    encode_reply_frame(&held.to_envelope(), self.config.frame_budget.0)
                {
                    actions.push(Action::Send { to, frame });
                }
            }
        }
        for &short in request.names() {
            if let Some(frame) = self.name_reply(short)? {
                let reply = Action::Send { to, frame };
                if !actions.contains(&reply) {
                    actions.push(reply);
                }
            }
        }
        Ok(Output {
            actions,
            ingestions: Vec::new(),
        })
    }

    fn name_reply(&self, short: ShortNameId) -> Result<Option<Frame>, EngineError> {
        let candidates = self.names.name_candidates(short);
        let [entity] = candidates.as_slice() else {
            return Ok(None);
        };
        let mut replies = Vec::new();
        for id in entity_ops(&self.store, entity)? {
            let Some(held) = self.store.get(&id)? else {
                continue;
            };
            if let Ok(frame) =
                encode_op_frame(&held.to_envelope(), false, self.config.frame_budget.0)
            {
                replies.push((frame.bytes.len(), id, frame));
            }
        }
        Ok(replies
            .into_iter()
            .min_by_key(|(len, id, _)| (*len, *id))
            .map(|(_, _, frame)| frame))
    }

    fn settle(&mut self, now: UnixMillis, output: &mut Output) -> Result<(), EngineError> {
        if !output
            .ingestions
            .iter()
            .any(|ingestion| matches!(ingestion, Ingestion::Inserted(_)))
        {
            return Ok(());
        }
        for _ in 0..=self.unverified.len() {
            while let Some(entry) = self.take_ready()? {
                let ingestion =
                    self.ingest(entry.op, entry.retry.origin, now, &mut output.actions)?;
                output.ingestions.push(ingestion);
            }
            let waiting = self.unverified.len();
            self.reopen_unverified(now, output)?;
            if self.unverified.len() == waiting {
                break;
            }
        }
        Ok(())
    }

    fn reopen_unverified(
        &mut self,
        now: UnixMillis,
        output: &mut Output,
    ) -> Result<(), EngineError> {
        let digests: Vec<EnvelopeDigest> =
            self.unverified.iter().map(|(digest, _)| *digest).collect();
        for digest in digests {
            let Some((frame, origin)) = self
                .unverified
                .get(&digest)
                .map(|entry| (entry.frame.clone(), entry.retry.origin))
            else {
                continue;
            };
            let opened = match decode_frame(&frame) {
                Ok(body) => self.open_body(&body)?,
                Err(error) => Err(Refusal::Frame(error)),
            };
            match opened {
                Ok(Opened::Unresolved(missing)) => {
                    let request = self.request_frame(&missing)?;
                    if let Some(entry) = self.unverified.get_mut(&digest) {
                        entry.retry.request = request;
                    }
                }
                Ok(Opened::Ops(ops)) => {
                    self.unverified.remove(&digest);
                    for verified in ops {
                        let ingestion = self.ingest(verified, origin, now, &mut output.actions)?;
                        output.ingestions.push(ingestion);
                    }
                }
                Err(refusal) => {
                    self.unverified.remove(&digest);
                    output.ingestions.push(Ingestion::Refused(refusal));
                }
            }
        }
        Ok(())
    }

    fn request_frame(&self, missing: &MissingData) -> Result<Option<Frame>, EngineError> {
        let names: Vec<ShortNameId> = missing
            .names
            .iter()
            .copied()
            .take(MAX_REQUEST_REFS)
            .collect();
        let room = MAX_REQUEST_REFS.saturating_sub(names.len());
        let prefixes: Vec<ParentPrefix> = missing.parents.iter().copied().take(room).collect();
        match ParentsRequest::new(prefixes, names) {
            Ok(request) => Ok(Some(encode_parents_request_frame(
                &request,
                self.config.frame_budget.0,
            )?)),
            Err(FrameError::EmptyRequest) => Ok(None),
            Err(other) => Err(other.into()),
        }
    }

    fn wait_for_references(
        &mut self,
        frame: &Frame,
        missing: MissingData,
        origin: LinkId,
        now: UnixMillis,
        output: &mut Output,
    ) -> Result<Ingestion, EngineError> {
        let digest = envelope_digest(frame.bytes.get(1..).unwrap_or_default());
        let request = self.request_frame(&missing)?;
        let entry = Unresolved {
            frame: frame.clone(),
            retry: Retry::new(
                origin,
                request.clone(),
                self.config.parents_retry_delay,
                now,
            ),
        };
        match self.unverified.insert(digest, entry) {
            Admission::Duplicate => {}
            admission => {
                if matches!(admission, Admission::Evicted(..)) {
                    self.evicted = self.evicted.saturating_add(1);
                }
                output
                    .actions
                    .extend(request.map(|frame| Action::Send { to: origin, frame }));
            }
        }
        Ok(Ingestion::AwaitingReferences { digest, missing })
    }

    fn take_ready(&mut self) -> Result<Option<Awaiting>, EngineError> {
        let mut ready = None;
        for (id, entry) in self.awaiting.iter() {
            if self.parents_present(&entry.op)? {
                ready = Some(*id);
                break;
            }
        }
        Ok(ready.and_then(|id| self.awaiting.remove(&id)))
    }

    fn parents_present(&self, op: &VerifiedOp) -> Result<bool, EngineError> {
        for parent in op.op().parents() {
            if self.store.get(parent)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn wait_for_parents(
        &mut self,
        verified: VerifiedOp,
        missing: Vec<OpId>,
        origin: LinkId,
        now: UnixMillis,
        actions: &mut Vec<Action>,
    ) -> Result<Ingestion, EngineError> {
        let id = verified.id();
        let request = ParentsRequest::new(missing.iter().map(OpId::prefix).collect(), Vec::new())?;
        let frame = encode_parents_request_frame(&request, self.config.frame_budget.0)?;
        let entry = Awaiting {
            op: verified,
            retry: Retry::new(
                origin,
                Some(frame.clone()),
                self.config.parents_retry_delay,
                now,
            ),
        };
        match self.awaiting.insert(id, entry) {
            Admission::Duplicate => {}
            admission => {
                if matches!(admission, Admission::Evicted(..)) {
                    self.evicted = self.evicted.saturating_add(1);
                }
                actions.push(Action::Send { to: origin, frame });
            }
        }
        Ok(Ingestion::AwaitingParents { id, missing })
    }

    fn open_body(&self, body: &FrameBody) -> Result<Result<Opened, Refusal>, EngineError> {
        let resolver = EngineResolver::new(&self.names, &self.registry, &self.store);
        let opened = match body {
            FrameBody::Envelope(envelope @ Envelope::Unit { .. }) => open(envelope.clone())
                .map(|verified| Opened::Ops(vec![verified]))
                .map_err(Refusal::Unverified),
            FrameBody::Envelope(batch @ Envelope::Batch { .. }) => open_batch(batch.clone())
                .map(Opened::Ops)
                .map_err(Refusal::Unverified),
            FrameBody::Envelope(proof @ Envelope::BatchProof { .. }) => open_proof(proof.clone())
                .map(|verified| Opened::Ops(vec![verified]))
                .map_err(Refusal::Unverified),
            FrameBody::CompressedUnit(unit) => single(open_compressed(unit, &resolver)),
            FrameBody::CompressedBatch(compressed) => {
                batch(open_compressed_batch(compressed, &resolver))
            }
            FrameBody::CompressedProof(proof) => single(open_compressed_proof(proof, &resolver)),
            FrameBody::ParentsRequest(_) => Ok(Opened::Ops(Vec::new())),
        };
        if let Some(error) = resolver.failure() {
            return Err(error.into());
        }
        Ok(opened.map(|opened| match opened {
            Opened::Ops(ops) => self.hold_for_unknown_author(ops),
            unresolved @ Opened::Unresolved(_) => unresolved,
        }))
    }

    fn hold_for_unknown_author(&self, ops: Vec<VerifiedOp>) -> Opened {
        let unknown = ops.iter().find(|verified| {
            let author = verified.op().author();
            verified.op().id().cell() != RESERVED_CELL
                && !self.registry.is_anchor(&author)
                && !self
                    .registry
                    .author_candidates(author_fingerprint(&author))
                    .contains(&author)
        });
        match unknown {
            Some(verified) => Opened::Unresolved(MissingData {
                authors: vec![author_fingerprint(&verified.op().author())],
                ..MissingData::default()
            }),
            None => Opened::Ops(ops),
        }
    }

    fn ingest(
        &mut self,
        verified: VerifiedOp,
        origin: LinkId,
        now: UnixMillis,
        actions: &mut Vec<Action>,
    ) -> Result<Ingestion, EngineError> {
        let Admitted { clock, registry } = match self.admit(&verified, now) {
            Ok(admitted) => admitted,
            Err(refusal) => return Ok(Ingestion::Refused(refusal)),
        };
        let id = verified.id();
        let update = update_of(verified.op());
        let entity = verified.op().id().clone();
        let kept = verified.clone();
        let author = verified.op().author();
        let insertion = match mx_dag::insert_detecting(&mut self.store, verified) {
            Ok(insertion) => insertion,
            Err(DagError::MissingParents(missing)) => {
                return self.wait_for_parents(kept, missing, origin, now, actions)
            }
            Err(DagError::ForeignParent { parent, entity }) => {
                return Ok(Ingestion::Refused(Refusal::ForeignParent {
                    parent,
                    entity,
                }))
            }
            Err(other) => return Err(other.into()),
        };
        self.clock = clock;
        if insertion.equivocation {
            let count = self.equivocations.entry(author).or_insert(0);
            *count = count.saturating_add(1);
        }
        let inserted = insertion.inserted;
        self.learn_name(&entity, now);
        let is_registry = registry.is_some();
        if let Some(registry) = registry {
            self.registry = registry;
        }
        match inserted {
            Inserted::AlreadyPresent => Ok(Ingestion::AlreadyPresent(id)),
            Inserted::New => {
                let publish = match entity.class() {
                    DataClass::Obs => self
                        .store
                        .latest_obs(&entity)?
                        .is_some_and(|latest| latest.id() == id),
                    DataClass::State | DataClass::Order => true,
                };
                if publish && !is_registry {
                    actions.push(Action::Publish(update));
                }
                Ok(Ingestion::Inserted(id))
            }
        }
    }

    fn admit(&self, verified: &VerifiedOp, now: UnixMillis) -> Result<Admitted, Refusal> {
        let op = verified.op();
        if op.class() == DataClass::Order {
            return Err(Refusal::UnsupportedClass(op.class()));
        }
        let registry = self.stage_registry(verified)?;
        if registry.is_none() && !self.registry.is_authorized(&op.author(), op.hlc()) {
            return Err(Refusal::Unauthorized {
                author: op.author(),
                hlc: op.hlc(),
            });
        }
        let clock = self
            .clock
            .receive(op.hlc(), now, self.config.max_drift.0)
            .map_err(Refusal::Clock)?;
        Ok(Admitted { clock, registry })
    }

    fn stage_registry(&self, verified: &VerifiedOp) -> Result<Option<Registry>, RegistryError> {
        if verified.op().id().cell() != RESERVED_CELL {
            return Ok(None);
        }
        let mut staged = self.registry.clone();
        staged.admit(verified)?;
        Ok(Some(staged))
    }
}

/// Ce que l'admission d'une opération reçue décide : l'horloge après réception et, pour une
/// opération de registre, le registre qui la contient, à installer une fois l'insertion faite.
struct Admitted {
    clock: Hlc,
    registry: Option<Registry>,
}

#[derive(Debug, Clone, Copy)]
struct ActiveEntity {
    due: UnixMillis,
    stamp: u64,
}

#[derive(Debug)]
struct Awaiting {
    op: VerifiedOp,
    retry: Retry,
}

#[derive(Debug)]
struct Unresolved {
    frame: Frame,
    retry: Retry,
}

/// Calendrier des relances d'une entrée en attente : la demande, quand il y en a une, repart
/// au lien d'origine à chaque échéance, jusqu'à l'abandon.
#[derive(Debug)]
struct Retry {
    origin: LinkId,
    request: Option<Frame>,
    retries: u32,
    delay: Millis,
    due: UnixMillis,
}

enum Step {
    Idle,
    Resend(Action),
    GiveUp,
}

impl Retry {
    fn new(origin: LinkId, request: Option<Frame>, delay: Millis, now: UnixMillis) -> Self {
        Self {
            origin,
            request,
            retries: 0,
            delay,
            due: UnixMillis(now.0.saturating_add(delay.0)),
        }
    }

    fn step(&mut self, now: UnixMillis, limit: u32) -> Step {
        if self.due > now {
            return Step::Idle;
        }
        if self.retries >= limit {
            return Step::GiveUp;
        }
        self.retries = self.retries.saturating_add(1);
        self.delay = Millis(self.delay.0.saturating_mul(2));
        self.due = UnixMillis(now.0.saturating_add(self.delay.0));
        match &self.request {
            Some(frame) => Step::Resend(Action::Send {
                to: self.origin,
                frame: frame.clone(),
            }),
            None => Step::Idle,
        }
    }
}

struct Built {
    verified: VerifiedOp,
    frame: Frame,
}

fn refused(refusal: Refusal) -> Output {
    Output {
        actions: Vec::new(),
        ingestions: vec![Ingestion::Refused(refusal)],
    }
}

fn update_of(op: &Operation) -> EntityUpdate {
    EntityUpdate {
        entity: op.id().clone(),
        hlc: op.hlc(),
        value: op.payload().to_vec(),
    }
}
