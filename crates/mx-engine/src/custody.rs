use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::vec::Vec;

use mx_core::{
    Hlc, Millis, NodeId, OpId, OpMeta, ParentPrefix, Priority, PublicKey, UnixMillis,
    MAX_CUSTODY_PREFIXES,
};
use mx_ports::CustodyPolicy;

use crate::clock_guard::shifted;
use crate::engine::LinkId;
use crate::link_table::LinkTable;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeferredSend {
    pub(crate) op: OpId,
    pub(crate) link: LinkId,
}

#[derive(Debug)]
pub(crate) struct CustodyState<C> {
    policy: C,
    reported: BTreeSet<OpId>,
    pending: LinkTable<AckBatch>,
    deferred: VecDeque<DeferredSend>,
    deferred_at: Option<UnixMillis>,
    /// Temps physique du dernier événement daté.
    seen: UnixMillis,
    guardian_expiries: BTreeMap<PublicKey, Hlc>,
    skew: i128,
}

#[derive(Debug)]
struct AckBatch {
    prefixes: BTreeSet<ParentPrefix>,
    priority: Priority,
    due: UnixMillis,
}

impl<C: CustodyPolicy> CustodyState<C> {
    pub(crate) fn new(policy: C) -> Self {
        Self {
            policy,
            reported: BTreeSet::new(),
            pending: LinkTable::default(),
            deferred: VecDeque::new(),
            deferred_at: None,
            seen: UnixMillis(0),
            guardian_expiries: BTreeMap::new(),
            skew: 0,
        }
    }

    /// La politique date ses échéances dans un temps que les corrections d'horloge ne déplacent
    /// pas : le temps physique moins l'écart cumulé des corrections.
    fn steady(&self, now: Millis) -> Millis {
        Millis(shifted(UnixMillis(now.0), self.skew.saturating_neg()).0)
    }

    /// Une correction de `shift` du temps physique : les échéances de la politique, que le moteur
    /// ne voit pas, suivent par l'écart cumulé, et la réémission différée et les lots d'accusés
    /// sont déplacés.
    pub(crate) fn shift(&mut self, shift: i128) {
        self.skew = self.skew.saturating_add(shift);
        self.deferred_at = self.deferred_at.map(|at| shifted(at, shift));
        self.seen = shifted(self.seen, shift);
        for batch in self.pending.values_mut() {
            batch.due = shifted(batch.due, shift);
        }
    }

    pub(crate) fn is_secured(&self, op: &OpId) -> bool {
        self.policy.is_secured(op)
    }

    pub(crate) fn take_custody(&mut self, op: &OpMeta, from: &NodeId, now: Millis) -> bool {
        self.policy.take_custody(op, from, self.steady(now))
    }

    pub(crate) fn on_custody_ack(&mut self, op: &OpId, guardian: &NodeId, hlc: Hlc) -> bool {
        self.policy.on_custody_ack(op, guardian, hlc);
        self.policy.is_secured(op) && self.reported.insert(*op)
    }

    pub(crate) fn on_guardian_revoked(&mut self, guardian: &NodeId, horizon: Hlc) -> Vec<OpId> {
        let unsecured = self.policy.on_guardian_revoked(guardian, horizon);
        for id in &unsecured {
            self.reported.remove(id);
        }
        unsecured
    }

    pub(crate) fn is_k_unreachable(&self) -> bool {
        self.policy.is_k_unreachable()
    }

    pub(crate) fn is_retransmit_stopped(&self, op: &OpId) -> bool {
        self.policy.is_retransmit_stopped(op)
    }

    pub(crate) fn set_guardian_expiry(&mut self, guardian: PublicKey, cutoff: Option<Hlc>) {
        match cutoff {
            Some(horizon) if horizon > Hlc::from_raw(0) => {
                self.guardian_expiries.insert(guardian, horizon);
            }
            Some(_) => {
                self.guardian_expiries.remove(&guardian);
            }
            None => {
                self.guardian_expiries.remove(&guardian);
                self.policy.set_guardian_expired(&NodeId(guardian.0), false);
            }
        }
    }

    pub(crate) fn sync_guardian_expiries(&mut self, now: UnixMillis) {
        self.seen = now;
        if self.guardian_expiries.is_empty() {
            return;
        }
        let max_millis = u64::MAX >> 16;
        let at = Hlc::from_raw(now.0.min(max_millis) << 16);
        for (&guardian, &cutoff) in &self.guardian_expiries {
            self.policy
                .set_guardian_expired(&NodeId(guardian.0), at > cutoff);
        }
    }

    pub(crate) fn pending_guardians(&self, op: &OpId) -> Vec<NodeId> {
        self.policy.pending_guardians(op)
    }

    pub(crate) fn on_link_up(&mut self, neighbor: &NodeId, now: Millis) {
        self.policy.on_link_up(neighbor, self.steady(now));
    }

    /// Jamais avant le dernier événement daté : une opération que la politique remet à
    /// l'échéancier garde sa date, qui a pu passer pendant l'arrêt.
    pub(crate) fn next_retransmit_deadline(&self) -> Option<UnixMillis> {
        let deadline = self.policy.next_retransmit_deadline()?;
        Some(shifted(UnixMillis(deadline.0), self.skew).max(self.seen))
    }

    pub(crate) fn due_ops(&mut self, now: Millis) -> Vec<OpId> {
        self.policy.due_for_retransmit(self.steady(now))
    }

    pub(crate) fn take_deferred_sends(&mut self) -> Vec<DeferredSend> {
        self.deferred_at = None;
        core::mem::take(&mut self.deferred).into_iter().collect()
    }

    pub(crate) fn defer_sends(
        &mut self,
        sends: impl IntoIterator<Item = DeferredSend>,
        at: UnixMillis,
    ) {
        let mut deferred = false;
        for send in sends {
            self.deferred.push_back(send);
            deferred = true;
        }
        if deferred {
            self.deferred_at = Some(at);
        }
    }

    /// `None` si aucun envoi différé n'attend, ou seulement ceux d'opérations arrêtées.
    pub(crate) fn deferred_deadline(&self) -> Option<UnixMillis> {
        self.deferred
            .iter()
            .any(|send| !self.policy.is_retransmit_stopped(&send.op))
            .then_some(self.deferred_at?)
            .map(|at| at.max(self.seen))
    }

    pub(crate) fn drop_deferred_for_link(&mut self, link: LinkId) {
        self.deferred.retain(|send| send.link != link);
        if self.deferred.is_empty() {
            self.deferred_at = None;
        }
    }

    pub(crate) fn drop_pending_acks_for_link(&mut self, link: LinkId) {
        self.pending.remove(&link);
    }

    /// Met `prefix` dans le lot d'accusés de `link` ; `due` est l'échéance d'un lot créé par cet
    /// appel, un lot déjà ouvert garde la sienne. Rend le lot, à émettre aussitôt, s'il est plein
    /// ou `Flash`.
    pub(crate) fn queue_ack(
        &mut self,
        link: LinkId,
        prefix: ParentPrefix,
        priority: Priority,
        due: UnixMillis,
    ) -> Option<(Vec<ParentPrefix>, Priority)> {
        let empty = || AckBatch {
            prefixes: BTreeSet::new(),
            priority,
            due,
        };
        let ready = self.pending.update_or_insert_with(link, empty, |batch| {
            batch.prefixes.insert(prefix);
            batch.priority = batch.priority.max(priority);
            batch.prefixes.len() >= MAX_CUSTODY_PREFIXES || batch.priority == Priority::Flash
        });
        if ready {
            let batch = self.pending.remove(&link)?;
            Some((batch.prefixes.into_iter().collect(), batch.priority))
        } else {
            None
        }
    }

    pub(crate) fn next_ack_deadline(&self) -> Option<UnixMillis> {
        self.pending.values().map(|batch| batch.due).min()
    }

    /// Retire les lots échus à `now`.
    pub(crate) fn take_due_acks(
        &mut self,
        now: UnixMillis,
    ) -> Vec<(LinkId, Vec<ParentPrefix>, Priority)> {
        let due: Vec<LinkId> = self
            .pending
            .iter()
            .filter(|(_, batch)| batch.due <= now)
            .map(|(&link, _)| link)
            .collect();
        due.into_iter()
            .filter_map(|link| {
                let batch = self.pending.remove(&link)?;
                Some((link, batch.prefixes.into_iter().collect(), batch.priority))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use mx_custody::StaticPolicy;

    #[test]
    fn ack_batch_keeps_the_highest_priority_and_flushes_at_five_prefixes() {
        const DUE: UnixMillis = UnixMillis(1_000);
        let link = LinkId(1);
        let mut state = CustodyState::new(StaticPolicy::unsecured());
        assert_eq!(state.pending.keys().next().copied(), None);
        assert_eq!(
            state.queue_ack(link, ParentPrefix([1; 16]), Priority::Routine, DUE),
            None
        );
        assert_eq!(
            state.pending.keys().copied().collect::<Vec<_>>(),
            vec![link]
        );
        state.drop_pending_acks_for_link(LinkId(2));
        assert_eq!(
            state.pending.keys().copied().collect::<Vec<_>>(),
            vec![link]
        );
        state.drop_pending_acks_for_link(link);
        assert_eq!(state.pending.keys().next().copied(), None);
        assert_eq!(
            state.queue_ack(link, ParentPrefix([1; 16]), Priority::Routine, DUE),
            None
        );
        assert_eq!(
            state.queue_ack(link, ParentPrefix([2; 16]), Priority::Immediate, DUE),
            None
        );
        assert_eq!(
            state.queue_ack(link, ParentPrefix([3; 16]), Priority::Routine, DUE),
            None
        );
        assert_eq!(
            state.take_due_acks(DUE),
            vec![(
                link,
                vec![
                    ParentPrefix([1; 16]),
                    ParentPrefix([2; 16]),
                    ParentPrefix([3; 16])
                ],
                Priority::Immediate
            )]
        );
        assert!(state.take_due_acks(DUE).is_empty());

        for byte in 0..4_u8 {
            assert_eq!(
                state.queue_ack(link, ParentPrefix([byte; 16]), Priority::Routine, DUE),
                None
            );
        }
        let (prefixes, priority) = state
            .queue_ack(link, ParentPrefix([9; 16]), Priority::Flash, DUE)
            .expect("lot complet");
        assert_eq!(prefixes.len(), 5);
        assert_eq!(priority, Priority::Flash);
        assert!(state.take_due_acks(DUE).is_empty());
    }

    #[test]
    fn ack_batches_keep_their_first_date_and_are_taken_once_due() {
        let mut state = CustodyState::new(StaticPolicy::unsecured());
        assert_eq!(state.next_ack_deadline(), None);
        let routine = |state: &mut CustodyState<StaticPolicy>, link, byte, due| {
            assert_eq!(
                state.queue_ack(
                    LinkId(link),
                    ParentPrefix([byte; 16]),
                    Priority::Routine,
                    UnixMillis(due)
                ),
                None
            );
        };
        routine(&mut state, 1, 1, 500);
        routine(&mut state, 2, 2, 300);
        routine(&mut state, 2, 3, 900);
        assert_eq!(state.next_ack_deadline(), Some(UnixMillis(300)));
        assert!(state.take_due_acks(UnixMillis(299)).is_empty());
        assert_eq!(
            state.take_due_acks(UnixMillis(300)),
            vec![(
                LinkId(2),
                vec![ParentPrefix([2; 16]), ParentPrefix([3; 16])],
                Priority::Routine
            )]
        );
        assert_eq!(state.next_ack_deadline(), Some(UnixMillis(500)));

        state.shift(-100);
        assert_eq!(state.next_ack_deadline(), Some(UnixMillis(400)));
        state.shift(i128::MAX);
        assert_eq!(state.next_ack_deadline(), Some(UnixMillis(u64::MAX)));
        assert_eq!(state.take_due_acks(UnixMillis(u64::MAX)).len(), 1);
        assert_eq!(state.next_ack_deadline(), None);
    }

    #[test]
    fn dropping_deferred_sends_for_a_link_keeps_the_other_links() {
        let op = OpId([1; 32]);
        let link_a = LinkId(1);
        let link_b = LinkId(2);
        let mut state = CustodyState::new(StaticPolicy::unsecured());
        state.defer_sends(
            [
                DeferredSend { op, link: link_a },
                DeferredSend { op, link: link_b },
            ],
            UnixMillis(100),
        );
        assert_eq!(state.deferred_deadline(), Some(UnixMillis(100)));
        state.drop_deferred_for_link(link_a);
        assert_eq!(
            state.take_deferred_sends(),
            vec![DeferredSend { op, link: link_b }]
        );
        assert_eq!(state.deferred_deadline(), None);

        state.defer_sends([DeferredSend { op, link: link_b }], UnixMillis(200));
        state.drop_deferred_for_link(link_b);
        assert!(state.take_deferred_sends().is_empty());
        assert_eq!(state.deferred_deadline(), None);
    }

    #[derive(Default)]
    struct RecordingPolicy {
        expired: BTreeMap<NodeId, bool>,
    }

    impl CustodyPolicy for RecordingPolicy {
        fn take_custody(&mut self, _op: &OpMeta, _from: &NodeId, _now: Millis) -> bool {
            false
        }
        fn on_ack(&mut self, _op: &OpId, _guardian: &NodeId) {}
        fn on_custody_ack(&mut self, _op: &OpId, _guardian: &NodeId, _hlc: Hlc) {}
        fn is_secured(&self, _op: &OpId) -> bool {
            false
        }
        fn due_for_retransmit(&mut self, _now: Millis) -> Vec<OpId> {
            Vec::new()
        }
        fn on_guardian_revoked(&mut self, _guardian: &NodeId, _horizon: Hlc) -> Vec<OpId> {
            Vec::new()
        }
        fn pending_guardians(&self, _op: &OpId) -> Vec<NodeId> {
            Vec::new()
        }
        fn on_link_up(&mut self, _neighbor: &NodeId, _now: Millis) {}
        fn set_guardian_expired(&mut self, guardian: &NodeId, expired: bool) {
            self.expired.insert(*guardian, expired);
        }
    }

    #[test]
    fn guardian_expiry_zero_horizon_and_exact_cutoff_boundaries() {
        let guardian = PublicKey([7; 32]);
        let node = NodeId(guardian.0);
        let mut state = CustodyState::new(RecordingPolicy::default());

        // Horizon 0 : non enregistré comme expiration horaire.
        state.set_guardian_expiry(guardian, Some(Hlc::from_raw(0)));
        state.sync_guardian_expiries(UnixMillis(1));
        assert_eq!(state.policy.expired.get(&node), None);

        // Cutoff strict : pas encore expiré à l'instant exact, expiré 1 ms après.
        state.set_guardian_expiry(guardian, Some(Hlc::from_raw(10_000 << 16)));
        state.sync_guardian_expiries(UnixMillis(10_000));
        assert_eq!(state.policy.expired.get(&node), Some(&false));
        state.sync_guardian_expiries(UnixMillis(10_001));
        assert_eq!(state.policy.expired.get(&node), Some(&true));

        // Saturation `u64::MAX` : doit rester au-dessus d'un cutoff proche du plafond HLC.
        let high_cutoff = Hlc::from_raw(0xFFFF_FFFF_8000_0000);
        state.set_guardian_expiry(guardian, Some(high_cutoff));
        state.sync_guardian_expiries(UnixMillis(u64::MAX));
        assert_eq!(state.policy.expired.get(&node), Some(&true));

        // Effacement du cutoff : remet le gardien valide.
        state.set_guardian_expiry(guardian, None);
        assert_eq!(state.policy.expired.get(&node), Some(&false));
    }
}
