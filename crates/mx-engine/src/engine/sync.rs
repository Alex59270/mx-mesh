use alloc::collections::{BTreeSet, VecDeque};
use alloc::vec::Vec;
use core::num::NonZeroU32;

use mx_core::{Millis, OpId, Priority, UnixMillis, VerifiedOp};
use mx_ports::{
    AccessPolicy, CustodyPolicy, Outgoing, ReconcileError, Reconciler, Scheduler, Signer, Store,
    SyncMessage,
};
use mx_sync::{is_request, message_priority, message_session, send_window};

use super::registry_link::Demand;
use super::{
    op_meta, operation_item, Engine, EngineError, Ingestion, LinkId, Output, Refusal,
    DEFAULT_SYNC_RESEND_MAX_BACKOFF, DEFAULT_SYNC_RESEND_MIN,
};
use crate::bucket::ShareBucket;
use crate::clock_guard::shifted;
use crate::emission::encode_reply_body;
use crate::frame::{encode_parents_request_body, FrameError, ParentsRequest, MAX_REQUEST_REFS};
use crate::link_table::LinkTable;

#[derive(Debug, Clone, Copy, Default)]
struct Session {
    finished: bool,
    differed: bool,
    useful: bool,
}

impl Session {
    fn is_vain(self) -> bool {
        self.finished && self.differed && !self.useful
    }
}

// Sans aller-retour mesuré : rien ne dit que le lien répond en moins de deux secondes.
const INITIAL_RESEND_DELAY: u64 = 2_000;
const MAX_RESEND_DELAY: u64 = 120_000;
const MAX_RESENDS: u8 = 4;
const DELAY_PER_ROUND_TRIP: u64 = 4;
// Identifiants écartés retenus par lien et par fenêtre ; au-delà, un descendant peut partir seul.
const MAX_CUT_PER_WINDOW: usize = 4_096;

/// Les réglages de renvoi d'[`EngineConfig`](super::EngineConfig).
#[derive(Debug, Clone, Copy)]
pub(super) struct ResendDelays {
    pub(super) min: Millis,
    pub(super) max_backoff: NonZeroU32,
}

impl Default for ResendDelays {
    fn default() -> Self {
        Self {
            min: DEFAULT_SYNC_RESEND_MIN,
            max_backoff: DEFAULT_SYNC_RESEND_MAX_BACKOFF,
        }
    }
}

impl ResendDelays {
    /// Jamais nul : quatre renvois partiraient au même instant.
    fn measured(self, round_trip: u64) -> u64 {
        round_trip
            .saturating_mul(DELAY_PER_ROUND_TRIP)
            .clamp(self.min.0.clamp(1, MAX_RESEND_DELAY), MAX_RESEND_DELAY)
    }

    fn longest(self, round_trip: Option<u64>) -> u64 {
        round_trip.map_or(MAX_RESEND_DELAY, |round_trip| {
            self.measured(round_trip)
                .saturating_mul(u64::from(self.max_backoff.get()))
                .min(MAX_RESEND_DELAY)
        })
    }
}

#[derive(Debug)]
struct Awaiting {
    request: SyncMessage,
    session: u32,
    floor: Option<Priority>,
    sent: Option<UnixMillis>,
    resends: u8,
    // Une opération `Flash` est entrée au journal depuis la construction de la requête.
    outdated: bool,
}

impl Awaiting {
    /// Compte un renvoi et rend ce qui est à remettre en file.
    fn resend(&mut self) -> (SyncMessage, Option<Priority>) {
        self.resends = self.resends.saturating_add(1);
        self.sent = None;
        (self.request.clone(), self.floor)
    }
}

#[derive(Debug)]
// Un renvoi inutile (réponse lente) provoque une réponse en double. `RangeReconciler` ignore celle
// d'une étape franchie (numéro de session) ; `NaiveIds` et `NaiveHeads` ne contrôlent que la passe
// et l'empreinte, et mèneraient la session deux fois : l'écho ne sert qu'à eux.
struct Echo {
    reply: Vec<u8>,
    left: u8,
}

#[derive(Debug)]
struct LinkSync {
    opened: UnixMillis,
    period: Millis,
    session: Session,
    awaiting: Option<Awaiting>,
    // Sans réponse du pair, aucun renvoi : la période rouvre la session, ce qui évite d'armer une
    // échéance à chaque ouverture de lien.
    heard: bool,
    delay: Millis,
    round_trip: Option<u64>,
    echo: Option<Echo>,
    // Session ouverte à la place d'une requête devenue vieille d'une alerte : la remplacer à son
    // tour, sur un lien long, l'empêcherait d'aboutir tant que des alertes circulent.
    renewed: bool,
}

/// Les débits de réconciliation d'un lien : chaque rafale se remplit entièrement en `refill` au plus,
/// plus vite quand joue l'arrondi au nombre entier de jetons par seconde supérieur (au moins un).
#[derive(Debug, Clone, Copy)]
pub(super) struct Pace {
    pub(super) messages: usize,
    pub(super) frames: usize,
    pub(super) requests: usize,
    pub(super) refill: Millis,
    /// Budget de trame du lien, en octets.
    pub(super) frame: usize,
}

/// Seaux d'un lien, chacun à un seul membre.
#[derive(Debug)]
struct Buckets {
    messages: ShareBucket,
    /// En octets de corps d'opération ; peut finir endetté.
    bytes: ShareBucket,
    requests: ShareBucket,
    frame: u64,
}

impl Buckets {
    fn new(pace: Pace, monotonic: Millis) -> Self {
        let bucket = |burst: usize| {
            let burst = u32::try_from(burst).unwrap_or(u32::MAX);
            let per_second = u64::from(burst)
                .saturating_mul(1_000)
                .div_ceil(pace.refill.0.max(1));
            let mut bucket = ShareBucket::new(burst, u32::try_from(per_second).unwrap_or(u32::MAX));
            bucket.join(None);
            bucket.refill(monotonic);
            bucket
        };
        Self {
            messages: bucket(pace.messages),
            bytes: bucket(pace.frames.saturating_mul(pace.frame)),
            requests: bucket(pace.requests),
            // La rafale d'un seau tient dans un `u32` : une trame plus grande ne serait jamais admise.
            frame: u64::try_from(pace.frame)
                .unwrap_or(u64::MAX)
                .min(u64::from(u32::MAX)),
        }
    }

    /// Prend le jeton d'un travail. Un message de réconciliation n'est traité qu'avec la dette
    /// d'octets payée, de quoi envoyer une trame d'opérations et demander un identifiant.
    fn admit(&mut self, work: &Work) -> bool {
        let ready = self.messages.ready(None)
            && (!work.is_sync()
                || (self.bytes.available(None) >= self.frame && self.requests.ready(None)));
        if ready {
            self.messages.spend(None);
        }
        ready
    }

    fn wait(&mut self, work: &Work) -> Millis {
        let mut wait = self.messages.wait(None);
        if work.is_sync() {
            wait = wait
                .max(self.bytes.wait_for(None, self.frame))
                .max(self.requests.wait(None));
        }
        wait
    }
}

/// Travail qu'un voisin demande sur son lien.
#[derive(Debug, Clone)]
pub(super) enum Work {
    Sync(SyncMessage),
    Parents(ParentsRequest),
}

impl Work {
    fn is_sync(&self) -> bool {
        matches!(self, Self::Sync(_))
    }
}

/// Range une demande de parents dans celles qui attendent ; rend le travail qui reste à mettre en
/// file.
fn join_waiting(queue: &mut VecDeque<Work>, work: Work) -> Option<Work> {
    let Work::Parents(mut request) = work else {
        return Some(work);
    };
    for held in queue.iter_mut() {
        if let Work::Parents(held) = held {
            request = held.absorb(request)?;
        }
    }
    Some(Work::Parents(request))
}

#[derive(Debug, Default)]
pub(super) struct SyncSchedule {
    links: LinkTable<LinkSync>,
    buckets: LinkTable<Buckets>,
    /// Instant monotone du dernier remplissage.
    monotonic: Millis,
    cut: LinkTable<BTreeSet<OpId>>,
    deferred: LinkTable<VecDeque<Work>>,
    due: Option<UnixMillis>,
    resend: ResendDelays,
}

impl SyncSchedule {
    pub(super) fn new(resend: ResendDelays) -> Self {
        Self {
            resend,
            ..Self::default()
        }
    }

    fn is_due(&self, link: LinkId, now: UnixMillis) -> bool {
        self.links.get(&link).is_none_or(|sync| {
            let queued = sync
                .awaiting
                .as_ref()
                .is_some_and(|awaiting| awaiting.sent.is_none());
            let progressing = sync.heard && sync.awaiting.is_some();
            let waiting_rtt = sync.round_trip.is_some()
                && sync
                    .awaiting
                    .as_ref()
                    .and_then(|awaiting| awaiting.sent)
                    .is_some_and(|sent| sent <= now && now.0 < sent.0.saturating_add(sync.delay.0));
            !queued
                && !progressing
                && !waiting_rtt
                && (sync.opened > now || sync.opened.0.saturating_add(sync.period.0) <= now.0)
        })
    }

    pub(super) fn shift(&mut self, shift: i128) {
        for sync in self.links.values_mut() {
            sync.opened = shifted(sync.opened, shift);
            if let Some(awaiting) = sync.awaiting.as_mut() {
                awaiting.sent = awaiting.sent.map(|sent| shifted(sent, shift));
            }
        }
        self.due = self.due.map(|due| shifted(due, shift));
    }

    pub(super) fn next_resend(&self) -> Option<UnixMillis> {
        self.links
            .values()
            .filter_map(|sync| {
                let awaiting = sync.awaiting.as_ref().filter(|_| sync.heard)?;
                let sent = awaiting.sent?;
                Some(UnixMillis(sent.0.saturating_add(sync.delay.0)))
            })
            .min()
    }

    fn await_reply(
        &mut self,
        link: LinkId,
        request: &SyncMessage,
        session: u32,
        floor: Option<Priority>,
    ) {
        if let Some(sync) = self.links.get_mut(&link) {
            sync.awaiting = Some(Awaiting {
                request: request.clone(),
                session,
                floor,
                sent: None,
                resends: 0,
                outdated: false,
            });
        }
    }

    /// Note qu'aucune des requêtes en attente ne dit plus toutes les opérations `Flash` du nœud.
    pub(super) fn outdate_requests(&mut self) {
        for sync in self.links.values_mut() {
            if let Some(awaiting) = sync.awaiting.as_mut() {
                awaiting.outdated = true;
            }
        }
    }

    pub(super) fn on_sync_sent(&mut self, link: LinkId, message: &SyncMessage, now: UnixMillis) {
        let Some(sync) = self.links.get_mut(&link) else {
            return;
        };
        let Some(awaiting) = sync.awaiting.as_mut() else {
            return;
        };
        if awaiting.request.bytes == message.bytes {
            awaiting.sent = Some(now);
            if !sync.heard {
                sync.opened = now;
            }
        }
    }

    /// Libère une requête en file qui dépasse le nouveau budget du lien : l'ordonnanceur va
    /// l'écarter par `drop_oversized` sans jamais l'émettre.
    pub(super) fn drop_oversized_awaiting(&mut self, link: LinkId, budget: usize) {
        let Some(sync) = self.links.get_mut(&link) else {
            return;
        };
        let oversized = sync.awaiting.as_ref().is_some_and(|awaiting| {
            awaiting.sent.is_none() && awaiting.request.bytes.len().max(1) > budget
        });
        if oversized {
            sync.awaiting = None;
        }
    }

    fn is_echo(&mut self, link: LinkId, reply: &SyncMessage) -> bool {
        let Some(echo) = self
            .links
            .get_mut(&link)
            .and_then(|sync| sync.echo.as_mut())
            .filter(|echo| echo.reply == reply.bytes && echo.left > 0)
        else {
            return false;
        };
        echo.left = echo.left.saturating_sub(1);
        true
    }

    fn answered(&mut self, link: LinkId, reply: &SyncMessage, session: u32, now: UnixMillis) {
        let resend = self.resend;
        let Some(sync) = self.links.get_mut(&link) else {
            return;
        };
        if sync
            .awaiting
            .as_ref()
            .is_none_or(|awaiting| awaiting.session != session)
        {
            return;
        }
        let Some(awaiting) = sync.awaiting.take() else {
            return;
        };
        sync.heard = true;
        sync.echo = Some(Echo {
            reply: reply.bytes.clone(),
            left: awaiting.resends,
        });
        if awaiting.resends == 0 {
            if let Some(sent) = awaiting.sent {
                let sample = now.0.saturating_sub(sent.0);
                let smoothed = match sync.round_trip {
                    Some(previous) => previous.saturating_mul(3).saturating_add(sample) / 4,
                    None => sample,
                };
                sync.round_trip = Some(smoothed);
                sync.delay = Millis(resend.measured(smoothed));
            }
        }
    }

    fn due_resends(&mut self, now: UnixMillis) -> Vec<(LinkId, SyncMessage, Option<Priority>)> {
        let mut due = Vec::new();
        let resend = self.resend;
        for (link, sync) in self.links.iter_mut() {
            let Some(awaiting) = sync.awaiting.as_mut().filter(|_| sync.heard) else {
                continue;
            };
            let Some(sent) = awaiting.sent else {
                continue;
            };
            let due_at = sent.0.saturating_add(sync.delay.0);
            if sent <= now && now.0 < due_at {
                continue;
            }
            if awaiting.resends >= MAX_RESENDS {
                sync.awaiting = None;
                continue;
            }
            let (request, floor) = awaiting.resend();
            let longest = resend.longest(sync.round_trip);
            sync.delay = Millis(sync.delay.0.saturating_mul(2).min(longest));
            due.push((*link, request, floor));
        }
        due
    }

    fn open(&mut self, link: LinkId, now: UnixMillis, base: Millis, max: Millis) {
        let (delay, round_trip) = self
            .links
            .get(&link)
            .map_or((Millis(INITIAL_RESEND_DELAY), None), |previous| {
                (previous.delay, previous.round_trip)
            });
        let period = match self.links.get(&link) {
            Some(previous) if previous.session.is_vain() => {
                Millis(previous.period.0.saturating_mul(2).min(max.0).max(base.0))
            }
            Some(previous) => previous.period,
            None => base,
        };
        self.links.insert(
            link,
            LinkSync {
                opened: now,
                period,
                session: Session::default(),
                awaiting: None,
                heard: false,
                delay,
                round_trip,
                echo: None,
                renewed: false,
            },
        );
    }

    fn note_step(&mut self, link: LinkId, finished: bool, differed: bool) {
        if let Some(sync) = self.links.get_mut(&link) {
            sync.session.finished |= finished;
            sync.session.differed |= differed;
        }
    }

    fn note_useful(&mut self, link: LinkId) {
        if let Some(sync) = self.links.get_mut(&link) {
            sync.session.useful = true;
        }
    }

    pub(super) fn restart(&mut self, base: Millis) {
        for sync in self.links.values_mut() {
            sync.period = base;
            sync.session.useful = true;
        }
    }

    pub(super) fn forget(&mut self, link: LinkId) {
        self.links.remove(&link);
        self.buckets.remove(&link);
        self.cut.remove(&link);
        self.deferred.remove(&link);
        if self.waiting_links().is_empty() {
            self.due = None;
        }
    }

    /// Les seaux du lien repartent pleins, à la mesure de son nouveau budget de trame.
    pub(super) fn drop_buckets(&mut self, link: LinkId) {
        self.buckets.remove(&link);
    }

    fn buckets<R>(&mut self, link: LinkId, pace: Pace, f: impl FnOnce(&mut Buckets) -> R) -> R {
        let monotonic = self.monotonic;
        self.buckets
            .update_or_insert_with(link, || Buckets::new(pace, monotonic), f)
    }

    pub(super) fn refill(&mut self, monotonic: Millis) {
        self.monotonic = self.monotonic.max(monotonic);
        for buckets in self.buckets.values_mut() {
            for bucket in [
                &mut buckets.messages,
                &mut buckets.bytes,
                &mut buckets.requests,
            ] {
                bucket.refill(monotonic);
            }
        }
    }

    /// Compte les octets d'une opération qui part ; le seau peut finir endetté.
    fn charge_operation(&mut self, link: LinkId, bytes: usize, pace: Pace) {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.buckets(link, pace, |buckets| {
            buckets.bytes.spend_owing(None, bytes);
        });
    }

    /// Les opérations de ce lien écartées faute de tenir dans son budget de trame, ou dont un parent
    /// l'est : leurs descendants ne partent pas seuls dans un message suivant de la même fenêtre.
    fn take_cut(&mut self, link: LinkId) -> BTreeSet<OpId> {
        self.cut.remove(&link).unwrap_or_default()
    }

    /// Rend l'ensemble pris par [`Self::take_cut`], limité à `MAX_CUT_PER_WINDOW` identifiants.
    fn keep_cut(&mut self, link: LinkId, skipped: BTreeSet<OpId>) {
        let kept: BTreeSet<OpId> = skipped.into_iter().take(MAX_CUT_PER_WINDOW).collect();
        self.cut.insert(link, kept);
    }

    /// Un identifiant n'a pas été demandé : la session reste utile, et la reprise attend la période
    /// de base, pas celle qu'une suite de sessions vaines a pu allonger.
    fn note_cut(&mut self, link: LinkId, base: Millis) {
        if let Some(sync) = self.links.get_mut(&link) {
            sync.session.useful = true;
            sync.period = base;
        }
    }

    fn admit_requests(&mut self, link: LinkId, wanted: usize, pace: Pace) -> usize {
        self.buckets(link, pace, |buckets| {
            let left = usize::try_from(buckets.requests.available(None)).unwrap_or(usize::MAX);
            let granted = wanted.min(left);
            buckets
                .requests
                .spend_many(None, u64::try_from(granted).unwrap_or(u64::MAX));
            granted
        })
    }

    /// Vrai si `work` est à faire maintenant ; sinon il attend son tour, derrière ceux qui
    /// attendent déjà sur ce lien. Une demande de parents rejoint d'abord les demandes en attente
    /// qui ont de la place ; ce qui n'y tient pas, comme un message de réconciliation, est écarté
    /// si la file contient déjà `pace.messages` travaux.
    fn admit_or_defer(&mut self, link: LinkId, work: &Work, pace: Pace) -> bool {
        let behind = self
            .deferred
            .get(&link)
            .is_some_and(|queue| !queue.is_empty());
        if !behind && self.buckets(link, pace, |buckets| buckets.admit(work)) {
            return true;
        }
        self.deferred
            .update_or_insert_with(link, VecDeque::new, |queue| {
                let Some(work) = join_waiting(queue, work.clone()) else {
                    return;
                };
                if queue.len() < pace.messages {
                    queue.push_back(work);
                }
            });
        false
    }

    /// Les liens où un travail attend.
    pub(super) fn waiting_links(&self) -> Vec<LinkId> {
        self.deferred
            .iter()
            .filter_map(|(link, queue)| (!queue.is_empty()).then_some(*link))
            .collect()
    }

    fn waiting_len(&self, link: LinkId) -> usize {
        self.deferred.get(&link).map_or(0, VecDeque::len)
    }

    /// Retire le travail en tête de file si les seaux le permettent.
    fn take_ready(&mut self, link: LinkId, pace: Pace) -> Option<Work> {
        let work = self.deferred.get(&link)?.front()?.clone();
        if !self.buckets(link, pace, |buckets| buckets.admit(&work)) {
            return None;
        }
        self.deferred.get_mut(&link)?.pop_front()
    }

    /// Temps à écouler pour que le travail en tête de la file du lien puisse être fait.
    fn wait(&mut self, link: LinkId, pace: Pace) -> Millis {
        let Some(work) = self.deferred.get(&link).and_then(VecDeque::front).cloned() else {
            return Millis(0);
        };
        self.buckets(link, pace, |buckets| buckets.wait(&work))
    }

    /// Instant où un travail en attente pourra être fait, au dernier [`Engine::arm_sync`].
    pub(super) fn next_work(&self) -> Option<UnixMillis> {
        self.due
    }

    /// Les opérations écartées sont oubliées : un descendant peut à nouveau les attendre.
    pub(super) fn forget_cut(&mut self) {
        self.cut.clear();
    }
}

impl<
        S: Store,
        G: Signer,
        A: AccessPolicy,
        Q: Scheduler + Clone,
        C: CustodyPolicy,
        R: Reconciler,
    > Engine<S, G, A, Q, C, R>
{
    pub(super) fn start_sync_all(&mut self, now: UnixMillis) -> Result<(), EngineError> {
        let links: Vec<LinkId> = self.schedulers.keys().copied().collect();
        for link in links {
            self.start_sync(link, now)?;
        }
        Ok(())
    }

    pub(super) fn start_sync(&mut self, link: LinkId, now: UnixMillis) -> Result<(), EngineError> {
        if !self.syncs.is_due(link, now) {
            return Ok(());
        }
        self.open_sync(link, now).map(drop)
    }

    /// Ouvre une session sans attendre la période, sauf si une requête attend encore en file. Si
    /// l'hôte ne l'a pas demandé, une requête partie et restée sans réponse est renvoyée au lieu
    /// d'être remplacée, tant qu'il lui reste des renvois : un aller plus long que l'écart entre
    /// deux relances ferait sinon remplacer chaque requête avant sa réponse. Elle n'est pas
    /// renvoyée si elle est partie après la réception qui demande la relance, dans une session à
    /// laquelle le voisin a déjà répondu : sa réponse est attendue, le renvoi à l'échéance couvre
    /// sa perte. Une requête partie est en revanche remplacée, renvois épuisés ou non, si une
    /// opération `Flash` est entrée au journal depuis sa construction, sauf dans une session
    /// qu'un tel remplacement a ouverte.
    pub(super) fn reopen_sync(
        &mut self,
        link: LinkId,
        now: UnixMillis,
        demand: Demand,
    ) -> Result<(), EngineError> {
        let sync = self.syncs.links.get_mut(&link);
        let heard = sync.as_ref().is_some_and(|sync| sync.heard);
        let renewed = sync.as_ref().is_some_and(|sync| sync.renewed);
        match (sync.and_then(|sync| sync.awaiting.as_mut()), demand) {
            (Some(awaiting), _) if awaiting.sent.is_none() => Ok(()),
            (Some(awaiting), Demand::Reception { returned }) if renewed || !awaiting.outdated => {
                let sent_since_the_return = returned
                    .zip(awaiting.sent)
                    .is_some_and(|(returned, sent)| sent > returned);
                if (heard && sent_since_the_return) || awaiting.resends >= MAX_RESENDS {
                    return Ok(());
                }
                let (request, floor) = awaiting.resend();
                self.queue_sync(link, &request, floor)
            }
            (awaiting, demand) => {
                let renewal = awaiting.is_some() && matches!(demand, Demand::Reception { .. });
                let opened = self.open_sync(link, now)?;
                if let Some(sync) = self
                    .syncs
                    .links
                    .get_mut(&link)
                    .filter(|_| renewal && opened)
                {
                    sync.renewed = true;
                }
                Ok(())
            }
        }
    }

    /// Vrai si une session a été ouverte.
    fn open_sync(&mut self, link: LinkId, now: UnixMillis) -> Result<bool, EngineError> {
        if !self.config.reconcile
            || !self.schedulers.contains_key(&link)
            || self.bootstraps.contains_key(&link)
            || self.registry_syncs.contains_key(&link)
        {
            return Ok(false);
        }
        let Some(peer) = self.peers.get(&link).copied() else {
            return Ok(false);
        };
        let message = self
            .reconciler
            .initiate(&self.store, &peer, self.budget_of(link))?;
        self.syncs.open(
            link,
            now,
            self.config.sync_period,
            self.config.sync_period_max,
        );
        self.enqueue_sync(link, &message, None)?;
        Ok(true)
    }

    fn pace(&self, link: LinkId) -> Pace {
        Pace {
            messages: self.config.sync_messages_per_tick.get(),
            frames: self.config.sync_frames_per_tick.get(),
            requests: self.config.sync_requests_per_tick.get(),
            refill: self.config.sync_refill,
            frame: self.budget_of(link),
        }
    }

    /// Fait, lien par lien, les travaux en attente que les seaux permettent.
    pub(super) fn handle_deferred_work(
        &mut self,
        now: UnixMillis,
        output: &mut Output,
    ) -> Result<(), EngineError> {
        for link in self.syncs.waiting_links() {
            // Ce qui est remis en file pendant ce parcours attend le suivant.
            for _ in 0..self.syncs.waiting_len(link) {
                let pace = self.pace(link);
                match self.syncs.take_ready(link, pace) {
                    Some(Work::Sync(message)) => {
                        // L'original a pu être traité pendant que son double attendait.
                        if !self.is_echo_reply(link, &message) {
                            self.run_sync(link, &message, now, output)?;
                        }
                    }
                    Some(Work::Parents(request)) => self.answer(link, &request)?,
                    None => break,
                }
            }
        }
        Ok(())
    }

    /// Annonce l'instant où le premier travail en attente pourra être fait.
    pub(super) fn arm_sync(&mut self, now: UnixMillis) {
        let mut first: Option<Millis> = None;
        for link in self.syncs.waiting_links() {
            let pace = self.pace(link);
            let wait = self.syncs.wait(link, pace);
            first = Some(first.map_or(wait, |first| first.min(wait)));
        }
        self.syncs.due = first.map(|wait| UnixMillis(now.0.saturating_add(wait.0)));
    }

    pub(super) fn on_parents_request(
        &mut self,
        from: LinkId,
        request: ParentsRequest,
    ) -> Result<(), EngineError> {
        let pace = self.pace(from);
        let work = Work::Parents(request);
        if !self.syncs.admit_or_defer(from, &work, pace) {
            return Ok(());
        }
        let Work::Parents(request) = work else {
            return Ok(());
        };
        self.answer(from, &request)
    }

    fn enqueue_sync(
        &mut self,
        link: LinkId,
        message: &SyncMessage,
        floor: Option<Priority>,
    ) -> Result<(), EngineError> {
        self.queue_sync(link, message, floor)?;
        if is_request(message)? {
            self.syncs
                .await_reply(link, message, message_session(message)?, floor);
        }
        Ok(())
    }

    /// Met un message de réconciliation en file. `floor` est la plus basse priorité des
    /// opérations que le même message vient de mettre en file : le message ne passe jamais avant
    /// elles, ce qui fait attendre la suite de la session derrière ce qu'elle a fait envoyer.
    fn queue_sync(
        &mut self,
        link: LinkId,
        message: &SyncMessage,
        floor: Option<Priority>,
    ) -> Result<(), EngineError> {
        let own = message_priority(message)?;
        let priority = floor.map_or(own, |floor| floor.min(own));
        let bytes = message.bytes.get(1..).unwrap_or_default().to_vec();
        self.queue(link, Outgoing::Sync { priority, bytes }, &[]);
        Ok(())
    }

    pub(super) fn resend_due(&mut self, now: UnixMillis) -> Result<(), EngineError> {
        for (link, request, floor) in self.syncs.due_resends(now) {
            self.queue_sync(link, &request, floor)?;
        }
        Ok(())
    }

    pub(super) fn on_sync(
        &mut self,
        from: LinkId,
        message: &SyncMessage,
        now: UnixMillis,
        output: &mut Output,
    ) -> Result<(), EngineError> {
        if !self.config.reconcile || !self.peers.contains_key(&from) {
            return Ok(());
        }
        if self.is_echo_reply(from, message) {
            return Ok(());
        }
        let pace = self.pace(from);
        if !self
            .syncs
            .admit_or_defer(from, &Work::Sync(message.clone()), pace)
        {
            return Ok(());
        }
        self.run_sync(from, message, now, output)
    }

    /// Vrai si `message` double une réponse déjà traitée après un renvoi ; compte ce double.
    fn is_echo_reply(&mut self, link: LinkId, message: &SyncMessage) -> bool {
        matches!(is_request(message), Ok(false)) && self.syncs.is_echo(link, message)
    }

    fn run_sync(
        &mut self,
        from: LinkId,
        message: &SyncMessage,
        now: UnixMillis,
        output: &mut Output,
    ) -> Result<(), EngineError> {
        let Some(peer) = self.peers.get(&from).copied() else {
            return Ok(());
        };
        let is_reply = matches!(is_request(message), Ok(false));
        let Ok(priority) = message_priority(message) else {
            output.ingestions.push(Ingestion::Refused(Refusal::Frame(
                FrameError::MalformedSync,
            )));
            return Ok(());
        };
        let step = match self
            .reconciler
            .handle(&self.store, &peer, message, self.budget_of(from))
        {
            Ok(step) => step,
            Err(ReconcileError::Store(error)) => return Err(error.into()),
            Err(_) => {
                output.ingestions.push(Ingestion::Refused(Refusal::Frame(
                    FrameError::MalformedSync,
                )));
                return Ok(());
            }
        };
        if let (true, Ok(session)) = (is_reply, message_session(message)) {
            self.syncs.answered(from, message, session, now);
        }
        let differed = !step.to_send.is_empty() || !step.to_request.is_empty();
        self.syncs.note_step(from, step.reply.is_none(), differed);
        let paced = step.to_send.len() >= send_window(self.budget_of(from));
        let floor = self
            .enqueue_sync_operations(from, &step.to_send)?
            .filter(|_| paced);
        if let Some(reply) = &step.reply {
            self.enqueue_sync(from, reply, floor)?;
        }
        self.request_missing(from, &step.to_request, priority)
    }

    fn enqueue_sync_operations(
        &mut self,
        link: LinkId,
        ids: &[OpId],
    ) -> Result<Option<Priority>, EngineError> {
        let budget = self.budget_of(link);
        let mut held = Vec::new();
        for id in ids {
            if let Some(op) = self.relayable(id)? {
                held.push(op);
            }
        }
        let held = topo_sort_ops(held);
        let pace = self.pace(link);
        let mut skipped = self.syncs.take_cut(link);
        let mut lowest: Option<Priority> = None;
        for op in held {
            let body = if self.parent_skipped(&op, &skipped, budget)? {
                None
            } else {
                encode_reply_body(&op.to_envelope(), budget)
            };
            let Some(body) = body else {
                skipped.insert(op.id());
                continue;
            };
            // Le message part en entier : couper ici laisserait un trou causal chez le voisin.
            self.syncs.charge_operation(link, body.len(), pace);
            let item = operation_item(&op_meta(&op, body.len()), body);
            self.queue(link, item, op.op().parents());
            lowest = Some(lowest.map_or(op.op().priority(), |low| low.min(op.op().priority())));
        }
        self.syncs.keep_cut(link, skipped);
        if lowest.is_some() {
            self.syncs.note_useful(link);
        }
        Ok(lowest)
    }

    pub(super) fn close_sessions_if_gone(&mut self, link: LinkId) {
        let Some(peer) = self.peers.get(&link).copied() else {
            return;
        };
        let reachable = self
            .schedulers
            .keys()
            .any(|open| self.peers.get(open) == Some(&peer));
        if !reachable {
            self.reconciler.close_sessions(&peer);
        }
    }

    fn parent_skipped(
        &self,
        op: &VerifiedOp,
        skipped: &BTreeSet<OpId>,
        budget: usize,
    ) -> Result<bool, EngineError> {
        for parent in op.op().parents() {
            let too_big = || -> Result<bool, EngineError> {
                Ok(self
                    .store
                    .get(parent)?
                    .is_some_and(|held| encode_reply_body(&held.to_envelope(), budget).is_none()))
            };
            if skipped.contains(parent) || too_big()? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn request_missing(
        &mut self,
        link: LinkId,
        ids: &[OpId],
        priority: Priority,
    ) -> Result<(), EngineError> {
        let pace = self.pace(link);
        let granted = self.syncs.admit_requests(link, ids.len(), pace);
        if granted < ids.len() {
            self.syncs.note_cut(link, self.config.sync_period);
        }
        let ids = ids.get(..granted).unwrap_or_default();
        for chunk in ids.chunks(MAX_REQUEST_REFS) {
            let request =
                ParentsRequest::new(chunk.iter().map(OpId::prefix).collect(), Vec::new())?;
            let bytes = encode_parents_request_body(&request, self.budget_of(link))?;
            self.queue(link, Outgoing::ParentRequest { priority, bytes }, &[]);
        }
        Ok(())
    }
}

/// Ordonne `held` parents avant enfants, selon les seuls parents présents dans `held` : à chaque
/// pas, la première opération prête par `(hlc, id)`. L'`HLC` n'ordonne pas la causalité : un
/// enfant peut porter un `HLC` plus petit que son parent. Une opération répétée n'est rendue
/// qu'une fois. Si un cycle ne laisse aucune opération prête, la première par `(hlc, id)` sort.
///
/// Le tri est fait sur place. Il coûte `n log n` quand l'ordre `(hlc, id)` respecte déjà les
/// parents, et de l'ordre de `n²` quand il les inverse.
fn topo_sort_ops(mut held: Vec<VerifiedOp>) -> Vec<VerifiedOp> {
    mx_core::sort::sort_by(&mut held, |left, right| {
        (left.op().hlc(), left.id()).cmp(&(right.op().hlc(), right.id()))
    });
    held.dedup_by_key(|op| op.id());
    let mut ids: Vec<OpId> = held.iter().map(VerifiedOp::id).collect();
    mx_core::sort::sort(&mut ids);
    let mut sent = alloc::vec![false; ids.len()];
    for done in 0..held.len() {
        let Some(rest) = held.get_mut(done..) else {
            break;
        };
        let ready = |op: &VerifiedOp| {
            op.op().parents().iter().all(|parent| {
                let place = ids.binary_search(parent).ok();
                place.is_none_or(|at| sent.get(at) == Some(&true))
            })
        };
        let next = rest.iter().position(ready).unwrap_or(0);
        if let Some(head) = rest.get_mut(..=next) {
            head.rotate_right(1);
        }
        if let Some(Ok(at)) = rest.first().map(|op| ids.binary_search(&op.id())) {
            if let Some(flag) = sent.get_mut(at) {
                *flag = true;
            }
        }
    }
    held
}

#[cfg(test)]
mod tests {
    use super::*;
    use mx_core::Hlc;

    const LINK: LinkId = LinkId(1);

    /// Une requête partie, une session déjà entendue : il ne manque que l'échéance.
    fn awaiting_reply(round_trip: Option<u64>, delay: u64) -> SyncSchedule {
        let mut syncs = SyncSchedule::default();
        syncs.open(LINK, UnixMillis(0), Millis(30_000), Millis(3_600_000));
        let request = SyncMessage {
            bytes: alloc::vec![6, 1],
        };
        syncs.await_reply(LINK, &request, 1, None);
        syncs.on_sync_sent(LINK, &request, UnixMillis(0));
        if let Some(sync) = syncs.links.get_mut(&LINK) {
            sync.heard = true;
            sync.round_trip = round_trip;
            sync.delay = Millis(delay);
        }
        syncs
    }

    fn delay_after_a_resend(round_trip: Option<u64>, delay: u64) -> Option<u64> {
        let mut syncs = awaiting_reply(round_trip, delay);
        assert_eq!(syncs.due_resends(UnixMillis(u64::MAX)).len(), 1);
        syncs.links.get(&LINK).map(|sync| sync.delay.0)
    }

    #[test]
    fn without_a_measured_round_trip_the_delay_starts_at_two_seconds_and_doubles_to_two_minutes() {
        let mut syncs = SyncSchedule::default();
        syncs.open(LINK, UnixMillis(0), Millis(30_000), Millis(3_600_000));
        assert_eq!(syncs.links.get(&LINK).map(|s| s.delay), Some(Millis(2_000)));

        assert_eq!(delay_after_a_resend(None, 2_000), Some(4_000));
        assert_eq!(delay_after_a_resend(None, 59_999), Some(119_998));
        assert_eq!(delay_after_a_resend(None, 80_000), Some(120_000));
    }

    #[test]
    fn a_configured_minimum_above_two_seconds_leaves_the_unmeasured_start_alone() {
        let mut syncs = SyncSchedule::new(ResendDelays {
            min: Millis(5_000),
            max_backoff: NonZeroU32::MIN,
        });
        syncs.open(LINK, UnixMillis(0), Millis(30_000), Millis(3_600_000));

        assert_eq!(syncs.links.get(&LINK).map(|s| s.delay), Some(Millis(2_000)));
    }

    #[test]
    fn the_longest_round_trip_saturates_at_two_minutes() {
        assert_eq!(delay_after_a_resend(Some(u64::MAX), 120_000), Some(120_000));
        assert_eq!(delay_after_a_resend(Some(10_000), 80_000), Some(120_000));
    }

    #[test]
    fn a_resent_request_keeps_the_priority_floor_it_was_first_sent_with() {
        let mut syncs = SyncSchedule::default();
        syncs.open(LINK, UnixMillis(0), Millis(30_000), Millis(3_600_000));
        let request = SyncMessage {
            bytes: alloc::vec![6, 1],
        };
        syncs.await_reply(LINK, &request, 3, Some(Priority::Routine));
        syncs.on_sync_sent(LINK, &request, UnixMillis(0));
        if let Some(sync) = syncs.links.get_mut(&LINK) {
            sync.heard = true;
        }

        let due = syncs.due_resends(UnixMillis(60_000));

        assert_eq!(due, alloc::vec![(LINK, request, Some(Priority::Routine))]);
    }

    #[test]
    fn the_cut_identifiers_of_a_window_are_kept_up_to_the_cap_and_forgotten_with_the_window() {
        let mut syncs = SyncSchedule::default();
        let many: BTreeSet<OpId> = (0..MAX_CUT_PER_WINDOW + 5)
            .map(|index| {
                let mut id = [0_u8; 32];
                id[..8].copy_from_slice(&(index as u64).to_be_bytes());
                OpId(id)
            })
            .collect();

        syncs.keep_cut(LINK, many);
        let kept = syncs.take_cut(LINK);
        assert_eq!(kept.len(), MAX_CUT_PER_WINDOW);
        assert!(syncs.take_cut(LINK).is_empty(), "pris, il n'est plus là");

        syncs.keep_cut(LINK, kept);
        syncs.forget_cut();
        assert!(syncs.take_cut(LINK).is_empty());
    }

    #[test]
    fn is_due_waits_strictly_until_sent_plus_delay_when_round_trip_is_known() {
        let mut syncs = SyncSchedule::default();
        syncs.open(LINK, UnixMillis(1_000), Millis(1_000), Millis(60_000));
        if let Some(sync) = syncs.links.get_mut(&LINK) {
            sync.round_trip = Some(500);
            sync.delay = Millis(2_000);
        }
        let request = SyncMessage {
            bytes: alloc::vec![6, 1],
        };
        syncs.await_reply(LINK, &request, 1, None);
        syncs.on_sync_sent(LINK, &request, UnixMillis(1_000));

        assert!(!syncs.is_due(LINK, UnixMillis(2_500)));
        assert!(!syncs.is_due(LINK, UnixMillis(2_999)));
        assert!(syncs.is_due(LINK, UnixMillis(3_000)));
        assert!(syncs.is_due(LINK, UnixMillis(3_001)));
    }

    #[test]
    fn on_sync_sent_shifts_opened_only_before_first_reply() {
        let mut syncs = SyncSchedule::default();
        syncs.open(LINK, UnixMillis(1_000), Millis(1_000), Millis(60_000));
        let request = SyncMessage {
            bytes: alloc::vec![6, 1],
        };
        syncs.await_reply(LINK, &request, 1, None);
        syncs.on_sync_sent(LINK, &request, UnixMillis(1_500));

        assert!(!syncs.is_due(LINK, UnixMillis(2_000)));
        assert!(syncs.is_due(LINK, UnixMillis(2_500)));

        if let Some(sync) = syncs.links.get_mut(&LINK) {
            sync.heard = true;
            sync.opened = UnixMillis(1_000);
        }
        syncs.await_reply(LINK, &request, 2, None);
        syncs.on_sync_sent(LINK, &request, UnixMillis(1_800));
        assert_eq!(
            syncs.links.get(&LINK).map(|s| s.opened),
            Some(UnixMillis(1_000))
        );
    }

    #[test]
    fn drop_oversized_awaiting_keeps_exact_budget_and_drops_strictly_larger() {
        let mut syncs = SyncSchedule::default();
        syncs.open(LINK, UnixMillis(0), Millis(1_000), Millis(60_000));
        let request = SyncMessage {
            bytes: alloc::vec![6; 10],
        };
        syncs.await_reply(LINK, &request, 1, None);

        syncs.drop_oversized_awaiting(LINK, 10);
        assert!(syncs
            .links
            .get(&LINK)
            .and_then(|s| s.awaiting.as_ref())
            .is_some());

        syncs.drop_oversized_awaiting(LINK, 9);
        assert!(syncs
            .links
            .get(&LINK)
            .and_then(|s| s.awaiting.as_ref())
            .is_none());
    }

    fn fake_op(id_byte: u8, hlc: u64, parents: &[u8]) -> VerifiedOp {
        let entity: mx_core::EntityName = "/t1/c42/state/track/a".parse().expect("nom valide");
        let mut parent_ids: Vec<OpId> = parents.iter().map(|b| OpId([*b; 32])).collect();
        parent_ids.sort();
        let op = mx_core::Operation::new(
            entity,
            parent_ids,
            Hlc::from_raw(hlc),
            mx_core::PublicKey([9; 32]),
            Priority::Routine,
            alloc::vec![],
        )
        .expect("opération valide");
        VerifiedOp::assume_verified(
            OpId([id_byte; 32]),
            op,
            mx_core::Attestation::Unit(mx_core::Signature([0; 64])),
        )
    }

    fn ids_of(ops: &[VerifiedOp]) -> Vec<u8> {
        ops.iter().map(|op| op.id().0[0]).collect()
    }

    #[test]
    fn topo_sort_handles_empty_and_single_operation() {
        assert!(topo_sort_ops(Vec::new()).is_empty());
        let one = alloc::vec![fake_op(1, 50, &[])];
        assert_eq!(ids_of(&topo_sort_ops(one)), alloc::vec![1]);
    }

    #[test]
    fn topo_sort_places_parents_before_children_even_with_inverted_hlcs() {
        let grandparent = fake_op(1, 300, &[]);
        let parent = fake_op(2, 200, &[1]);
        let child = fake_op(3, 100, &[2]);
        let sorted = topo_sort_ops(alloc::vec![child, parent, grandparent]);
        assert_eq!(ids_of(&sorted), alloc::vec![1, 2, 3]);
    }

    #[test]
    fn topo_sort_orders_diamond_and_breaks_ties_deterministically_by_hlc_then_id() {
        let root = fake_op(1, 500, &[]);
        let left = fake_op(3, 200, &[1]);
        let right = fake_op(2, 200, &[1]);
        let leaf = fake_op(4, 100, &[2, 3]);
        let external = fake_op(5, 50, &[99]);
        let sorted = topo_sort_ops(alloc::vec![leaf, left, right, root, external]);
        assert_eq!(
            ids_of(&sorted),
            alloc::vec![5, 1, 2, 3, 4],
            "parent absent ignoré (5 d'abord), puis racine 1, tie-break id 2 < 3 à HLC égal, enfin feuille 4"
        );
    }

    #[test]
    fn topo_sort_loses_no_operation_on_a_cycle_and_returns_a_repeated_one_once() {
        let ops = alloc::vec![
            fake_op(4, 10, &[3]),
            fake_op(3, 20, &[2]),
            fake_op(2, 30, &[3]),
            fake_op(5, 40, &[5]),
            fake_op(1, 50, &[]),
            fake_op(1, 50, &[]),
        ];
        let mut sent = ids_of(&topo_sort_ops(ops));
        sent.sort_unstable();
        assert_eq!(sent, alloc::vec![1, 2, 3, 4, 5]);
    }

    /// Demande d'au plus huit références distinctes, préfixes puis noms.
    fn request() -> impl proptest::strategy::Strategy<Value = ParentsRequest> {
        use proptest::strategy::Strategy;
        (
            proptest::collection::btree_set(0_u8..24, 0..=4),
            proptest::collection::btree_set(0_u8..24, 1..=4),
        )
            .prop_filter_map("au plus huit", |(prefixes, names)| {
                ParentsRequest::new(
                    prefixes
                        .into_iter()
                        .map(|b| mx_core::ParentPrefix([b; 16]))
                        .collect(),
                    names
                        .into_iter()
                        .map(|b| mx_core::ShortNameId([b; 8]))
                        .collect(),
                )
                .ok()
            })
    }

    proptest::proptest! {
        #[test]
        fn joining_waiting_requests_loses_no_reference_while_one_has_room(
            requests in proptest::collection::vec(request(), 1..24),
        ) {
            let mut queue = VecDeque::new();
            let (mut prefixes, mut names) = (BTreeSet::new(), BTreeSet::new());
            for request in requests {
                prefixes.extend(request.prefixes().iter().copied());
                names.extend(request.names().iter().copied());
                if let Some(work) = join_waiting(&mut queue, Work::Parents(request)) {
                    queue.push_back(work);
                }
            }
            let (mut held_prefixes, mut held_names) = (BTreeSet::new(), BTreeSet::new());
            let mut open = 0;
            for work in &queue {
                let Work::Parents(held) = work else { continue };
                let size = held.prefixes().len() + held.names().len();
                proptest::prop_assert!((1..=MAX_REQUEST_REFS).contains(&size));
                proptest::prop_assert!(held.prefixes().windows(2).all(|w| w[0] < w[1]));
                proptest::prop_assert!(held.names().windows(2).all(|w| w[0] < w[1]));
                open += usize::from(size < MAX_REQUEST_REFS);
                held_prefixes.extend(held.prefixes().iter().copied());
                held_names.extend(held.names().iter().copied());
            }
            // Une demande n'est ouverte que si ce qui l'a suivie tenait dans elle ou était déjà là.
            proptest::prop_assert!(open <= 1);
            proptest::prop_assert_eq!(held_prefixes, prefixes);
            proptest::prop_assert_eq!(held_names, names);
        }
    }

    /// Un `HLC` par opération et un masque de ses parents parmi les précédentes.
    fn dag() -> impl proptest::strategy::Strategy<Value = Vec<(u64, u16)>> {
        proptest::collection::vec((0_u64..4, proptest::num::u16::ANY), 0..12)
    }

    proptest::proptest! {
        #[test]
        fn topo_sort_is_a_parents_first_permutation_that_ignores_the_input_order(
            nodes in dag(),
            turn in 0_usize..12,
        ) {
            let id_at = |at: u8| 100 - at;
            let parents: Vec<Vec<u8>> = (0_u8..)
                .zip(&nodes)
                .map(|(at, (_, mask))| {
                    (0..at)
                        .filter(|parent| mask & (1 << parent) != 0)
                        .take(mx_core::MAX_PARENTS)
                        .map(id_at)
                        .collect()
                })
                .collect();
            let mut held: Vec<VerifiedOp> = (0_u8..)
                .zip(nodes.iter().zip(&parents))
                .map(|(at, ((hlc, _), parents))| fake_op(id_at(at), *hlc, parents))
                .collect();

            let sorted = ids_of(&topo_sort_ops(held.clone()));
            if !held.is_empty() {
                let turn = turn % held.len();
                held.rotate_left(turn);
                held.reverse();
            }
            proptest::prop_assert_eq!(&ids_of(&topo_sort_ops(held)), &sorted);
            let mut found = sorted.clone();
            found.sort_unstable();
            let mut expected: Vec<u8> = (0_u8..).take(nodes.len()).map(id_at).collect();
            expected.sort_unstable();
            proptest::prop_assert_eq!(found, expected);
            let place = |id: u8| sorted.iter().position(|sent| *sent == id);
            for (at, parents) in (0_u8..).zip(&parents) {
                for parent in parents {
                    proptest::prop_assert!(place(*parent) < place(id_at(at)));
                }
            }
        }
    }
}
