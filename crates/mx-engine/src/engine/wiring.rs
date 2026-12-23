use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use mx_core::{Hlc, OpId, Priority, UnixMillis, VerifiedOp};
use mx_ports::{
    AccessPolicy, CustodyPolicy, Outgoing, ReconcileError, ReconcileStep, Reconciler, Scheduler,
    Signer, Store, SyncMessage,
};

use super::{op_meta, Engine, EngineError, LinkId};
use crate::emission::encode_reply_body;
use crate::frame::{encode_parents_request_body, ParentsRequest, MAX_REQUEST_REFS};
use crate::parents::{AnswerQueue, PushOutcome};

impl<
        S: Store,
        G: Signer,
        A: AccessPolicy,
        Q: Scheduler + Clone,
        C: CustodyPolicy,
        R: Reconciler,
    > Engine<S, G, A, Q, C, R>
{
    /// Un lien ouvert, libéré de son amorçage, dont le voisin s'est fait connaître.
    pub(super) fn sync_eligible(&self, link: LinkId) -> bool {
        self.schedulers.contains_key(&link)
            && !self.bootstraps.contains_key(&link)
            && self.peers.contains_key(&link)
    }

    pub(super) fn initiate_due(&mut self, now: UnixMillis) -> Result<(), EngineError> {
        let due: Vec<LinkId> = self
            .sync
            .due_links(now)
            .filter(|link| self.sync_eligible(*link))
            .collect();
        for link in due {
            let Some(peer) = self.peers.get(&link).copied() else {
                continue;
            };
            self.sync.rearm(link, now);
            let message = self
                .reconciler
                .initiate(&self.store, &peer, self.budget_of(link))?;
            self.queue_sync(link, &message);
        }
        Ok(())
    }

    pub(super) fn on_sync(
        &mut self,
        from: LinkId,
        message: &SyncMessage,
        now: UnixMillis,
    ) -> Result<(), EngineError> {
        let Some(peer) = self.peers.get(&from).copied() else {
            return Ok(());
        };
        if !self.schedulers.contains_key(&from) {
            return Ok(());
        }
        let Ok(priority) = mx_sync::message_priority(message) else {
            return Ok(());
        };
        if !self.sync.admit_message(peer, now) {
            return Ok(());
        }
        let step = match self
            .reconciler
            .handle(&self.store, &peer, message, self.budget_of(from))
        {
            Ok(step) => step,
            Err(ReconcileError::Store(error)) => return Err(error.into()),
            Err(_) => return Ok(()),
        };
        self.apply_step(from, priority, step)?;
        self.drain_outbox(from)
    }

    fn apply_step(
        &mut self,
        link: LinkId,
        priority: Priority,
        step: ReconcileStep,
    ) -> Result<(), EngineError> {
        if let Some(reply) = &step.reply {
            self.queue_sync(link, reply);
        }
        self.plan_sends(link, &step.to_send)?;
        self.request_missing(link, priority, &step.to_request)
    }

    fn queue_sync(&mut self, link: LinkId, message: &SyncMessage) {
        let Ok(priority) = mx_sync::message_priority(message) else {
            return;
        };
        let Some(body) = message.bytes.get(1..) else {
            return;
        };
        let item = Outgoing::Sync {
            priority,
            bytes: body.to_vec(),
        };
        self.queue(link, item, &[]);
    }

    /// Met en file d'envoi, dans l'ordre des HLC, les opérations que le pair n'a pas et que ce
    /// lien peut porter : relayables, tenant dans son budget, et sans ancêtre qui n'y tient pas.
    fn plan_sends(&mut self, link: LinkId, to_send: &[OpId]) -> Result<(), EngineError> {
        let budget = self.budget_of(link);
        let mut candidates: Vec<(Hlc, OpId, VerifiedOp)> = Vec::new();
        for id in to_send {
            if let Some(held) = self.relayable(id)? {
                candidates.push((held.op().hlc(), *id, held));
            }
        }
        candidates.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
        let mut excluded: BTreeSet<OpId> = BTreeSet::new();
        for (_, id, held) in candidates {
            let under_excluded = held
                .op()
                .parents()
                .iter()
                .any(|parent| excluded.contains(parent) || self.sync.is_blocked(link, parent));
            if under_excluded || encode_reply_body(&held.to_envelope(), budget).is_none() {
                excluded.insert(id);
                self.sync.block(link, id);
                continue;
            }
            self.sync.push_send(link, id);
        }
        Ok(())
    }

    /// Demande au pair, par préfixe, les opérations qu'il a et que le journal n'a pas.
    fn request_missing(
        &mut self,
        link: LinkId,
        priority: Priority,
        wanted: &[OpId],
    ) -> Result<(), EngineError> {
        let mut prefixes = Vec::new();
        for id in wanted {
            if self.store.get(id)?.is_none() {
                prefixes.push(id.prefix());
            }
        }
        prefixes.sort();
        prefixes.dedup();
        for chunk in prefixes.chunks(MAX_REQUEST_REFS) {
            let Ok(request) = ParentsRequest::new(chunk.to_vec(), Vec::new()) else {
                continue;
            };
            let Ok(bytes) = encode_parents_request_body(&request, self.budget_of(link)) else {
                continue;
            };
            self.queue(link, Outgoing::ParentRequest { priority, bytes }, &[]);
        }
        Ok(())
    }

    /// Verse la file d'envoi dans celle des réponses du lien, tant qu'elle a de la place.
    pub(super) fn drain_outbox(&mut self, link: LinkId) -> Result<(), EngineError> {
        if !self.schedulers.contains_key(&link) || self.bootstraps.contains_key(&link) {
            return Ok(());
        }
        let budget = self.budget_of(link);
        let capacity = self.config.parents_answer_capacity;
        while self.sync.has_outbox(link)
            && !self
                .answer_queues
                .get(&link)
                .is_some_and(AnswerQueue::is_full)
        {
            let Some(id) = self.sync.pop_send(link) else {
                break;
            };
            let Some(held) = self.relayable(&id)? else {
                continue;
            };
            let Some(body) = encode_reply_body(&held.to_envelope(), budget) else {
                self.sync.block(link, id);
                continue;
            };
            let item = Outgoing::Operation {
                meta: op_meta(&held, body.len()),
                bytes: body,
            };
            let queue = self
                .answer_queues
                .entry(link)
                .or_insert_with(|| AnswerQueue::new(capacity));
            if queue.push(item) == PushOutcome::Dropped {
                self.answers_dropped = self.answers_dropped.saturating_add(1);
            }
        }
        Ok(())
    }

    pub(super) fn drain_outboxes(&mut self) -> Result<(), EngineError> {
        let links: Vec<LinkId> = self.schedulers.keys().copied().collect();
        for link in links {
            self.drain_outbox(link)?;
        }
        Ok(())
    }

    /// Oublie ce que la réconciliation retenait pour `link` et, si plus aucun lien ouvert ne mène
    /// à son voisin, ferme les sessions ouvertes avec lui.
    pub(super) fn drop_link_sync(&mut self, link: LinkId) {
        self.sync.disarm(link);
        let Some(peer) = self.peers.get(&link).copied() else {
            return;
        };
        let still_reachable = self
            .schedulers
            .keys()
            .any(|other| self.peers.get(other) == Some(&peer));
        if !still_reachable {
            self.reconciler.close_sessions(&peer);
        }
    }
}
