use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use mx_core::{Millis, OpId, Priority, UnixMillis, VerifiedOp};
use mx_ports::{
    AccessPolicy, CustodyPolicy, Outgoing, ReconcileError, Reconciler, Scheduler, Signer, Store,
    SyncMessage,
};
use mx_sync::message_priority;

use super::{op_meta, operation_item, Engine, EngineError, Ingestion, LinkId, Output, Refusal};
use crate::clock_guard::shifted;
use crate::emission::encode_reply_body;
use crate::frame::{encode_parents_request_body, FrameError, ParentsRequest, MAX_REQUEST_REFS};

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

#[derive(Debug)]
struct LinkSync {
    opened: UnixMillis,
    period: Millis,
    session: Session,
}

#[derive(Debug, Default)]
pub(super) struct SyncSchedule {
    links: BTreeMap<LinkId, LinkSync>,
    window: BTreeMap<LinkId, usize>,
}

impl SyncSchedule {
    fn is_due(&self, link: LinkId, now: UnixMillis) -> bool {
        self.links.get(&link).is_none_or(|sync| {
            sync.opened > now || sync.opened.0.saturating_add(sync.period.0) <= now.0
        })
    }

    pub(super) fn shift(&mut self, shift: i128) {
        for sync in self.links.values_mut() {
            sync.opened = shifted(sync.opened, shift);
        }
    }

    fn open(&mut self, link: LinkId, now: UnixMillis, base: Millis, max: Millis) {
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
        self.window.remove(&link);
    }

    pub(super) fn admit(&mut self, link: LinkId, cap: usize) -> bool {
        let handled = self.window.entry(link).or_insert(0);
        if *handled >= cap {
            return false;
        }
        *handled = handled.saturating_add(1);
        true
    }

    pub(super) fn new_window(&mut self) {
        self.window.clear();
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
        if !self.config.reconcile
            || !self.schedulers.contains_key(&link)
            || self.bootstraps.contains_key(&link)
            || self.registry_syncs.contains_key(&link)
            || !self.syncs.is_due(link, now)
        {
            return Ok(());
        }
        let Some(peer) = self.peers.get(&link).copied() else {
            return Ok(());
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
        self.enqueue_sync(link, &message)
    }

    fn enqueue_sync(&mut self, link: LinkId, message: &SyncMessage) -> Result<(), EngineError> {
        let priority = message_priority(message)?;
        let bytes = message.bytes.get(1..).unwrap_or_default().to_vec();
        self.queue(link, Outgoing::Sync { priority, bytes }, &[]);
        Ok(())
    }

    pub(super) fn on_sync(
        &mut self,
        from: LinkId,
        message: &SyncMessage,
        output: &mut Output,
    ) -> Result<(), EngineError> {
        let Some(peer) = self
            .peers
            .get(&from)
            .copied()
            .filter(|_| self.config.reconcile)
        else {
            return Ok(());
        };
        if !self
            .syncs
            .admit(from, self.config.sync_messages_per_tick.get())
        {
            return Ok(());
        }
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
        let differed = !step.to_send.is_empty() || !step.to_request.is_empty();
        self.syncs.note_step(from, step.reply.is_none(), differed);
        if let Some(reply) = &step.reply {
            self.enqueue_sync(from, reply)?;
        }
        self.enqueue_sync_operations(from, &step.to_send)?;
        self.request_missing(from, &step.to_request, priority)
    }

    fn enqueue_sync_operations(&mut self, link: LinkId, ids: &[OpId]) -> Result<(), EngineError> {
        let budget = self.budget_of(link);
        let mut held = Vec::new();
        for id in ids {
            if let Some(op) = self.relayable(id)? {
                held.push(op);
            }
        }
        held.sort_by_key(|op| (op.op().hlc(), op.id()));
        let mut skipped = BTreeSet::new();
        let mut queued = false;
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
            let item = operation_item(&op_meta(&op, body.len()), body);
            self.queue(link, item, op.op().parents());
            queued = true;
        }
        if queued {
            self.syncs.note_useful(link);
        }
        Ok(())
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
        for chunk in ids.chunks(MAX_REQUEST_REFS) {
            let request =
                ParentsRequest::new(chunk.iter().map(OpId::prefix).collect(), Vec::new())?;
            let bytes = encode_parents_request_body(&request, self.budget_of(link))?;
            self.queue(link, Outgoing::ParentRequest { priority, bytes }, &[]);
        }
        Ok(())
    }
}
