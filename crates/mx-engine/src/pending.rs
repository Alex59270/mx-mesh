use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use mx_core::{Millis, OpId, UnixMillis, VerifiedOp};
use mx_crypto::EnvelopeDigest;
use mx_ports::Frame;

use crate::engine::{Action, LinkId, RetryLimit};

#[derive(Debug)]
pub(crate) struct ReadyOp {
    pub(crate) op: VerifiedOp,
    pub(crate) origin: LinkId,
}

/// Tampons d'attente bornés des opérations vérifiées en attente de parents et des trames non
/// vérifiées en attente de références ou d'auteur, avec leur calendrier de relances et leurs
/// compteurs d'évictions et d'abandons.
#[derive(Debug)]
pub(crate) struct Pending {
    awaiting: Buffer<OpId, Awaiting>,
    unverified: Buffer<EnvelopeDigest, Unresolved>,
    deferred: Buffer<u64, Deferred>,
    deferred_seq: u64,
    retry_limit: RetryLimit,
    retry_delay: Millis,
    abandoned: u64,
    evicted: u64,
}

impl Pending {
    #[must_use]
    pub(crate) fn new(
        parents_capacity: NonZeroUsize,
        unverified_capacity: NonZeroUsize,
        retry_limit: RetryLimit,
        retry_delay: Millis,
    ) -> Self {
        Self {
            awaiting: Buffer::new(parents_capacity),
            unverified: Buffer::new(unverified_capacity),
            deferred: Buffer::new(unverified_capacity),
            deferred_seq: 0,
            retry_limit,
            retry_delay,
            abandoned: 0,
            evicted: 0,
        }
    }

    #[must_use]
    pub(crate) fn next_deadline(&self) -> Option<UnixMillis> {
        let verified = self.awaiting.iter().map(|(_, entry)| entry.retry.due);
        let unverified = self.unverified.iter().map(|(_, entry)| entry.retry.due);
        let deferred = self.deferred.iter().map(|(_, entry)| entry.queued_at);
        verified.chain(unverified).chain(deferred).min()
    }

    /// Met une trame reçue en attente du `Tick` suivant, faute de budget de vérifications.
    pub(crate) fn defer(&mut self, frame: Frame, origin: LinkId, now: UnixMillis) {
        let seq = self.deferred_seq;
        self.deferred_seq = self.deferred_seq.saturating_add(1);
        let entry = Deferred {
            frame,
            origin,
            queued_at: now,
        };
        if self.deferred.insert_fair(seq, entry, |entry| entry.origin) == InsertOutcome::Evicted {
            self.evicted = self.evicted.saturating_add(1);
        }
    }

    /// Retire et rend la plus ancienne trame en attente de budget.
    pub(crate) fn take_deferred(&mut self) -> Option<Deferred> {
        self.deferred.pop_front().map(|(_, entry)| entry)
    }

    #[must_use]
    pub(crate) fn abandoned(&self) -> u64 {
        self.abandoned
    }

    #[must_use]
    pub(crate) fn evicted(&self) -> u64 {
        self.evicted
    }

    /// Met une opération vérifiée en attente de ses parents ; retourne la demande initiale à
    /// envoyer au lien d'origine, ou `None` si l'opération attend déjà.
    pub(crate) fn park_op(
        &mut self,
        op: VerifiedOp,
        origin: LinkId,
        request: Frame,
        now: UnixMillis,
    ) -> Option<Action> {
        let id = op.id();
        let entry = Awaiting {
            op,
            retry: Retry::new(origin, Some(request.clone()), self.retry_delay, now),
        };
        match self.awaiting.insert(id, entry) {
            InsertOutcome::Duplicate => None,
            InsertOutcome::Added => Some(Action::Send {
                to: origin,
                frame: request,
            }),
            InsertOutcome::Evicted => {
                self.evicted = self.evicted.saturating_add(1);
                Some(Action::Send {
                    to: origin,
                    frame: request,
                })
            }
        }
    }

    /// Met une trame non vérifiée en attente ; retourne la demande initiale à envoyer au lien
    /// d'origine s'il y en a une et que la trame n'était pas déjà en attente.
    pub(crate) fn park_frame(
        &mut self,
        digest: EnvelopeDigest,
        frame: Frame,
        origin: LinkId,
        request: Option<Frame>,
        now: UnixMillis,
    ) -> Option<Action> {
        let entry = Unresolved {
            frame,
            retry: Retry::new(origin, request.clone(), self.retry_delay, now),
        };
        match self
            .unverified
            .insert_fair(digest, entry, |entry| entry.retry.origin)
        {
            InsertOutcome::Duplicate => None,
            InsertOutcome::Added => request.map(|frame| Action::Send { to: origin, frame }),
            InsertOutcome::Evicted => {
                self.evicted = self.evicted.saturating_add(1);
                request.map(|frame| Action::Send { to: origin, frame })
            }
        }
    }

    /// Fait avancer les relances des deux tampons à `now`, renvoie les demandes dues et
    /// abandonne les entrées ayant épuisé leurs relances.
    pub(crate) fn tick(&mut self, now: UnixMillis) -> Vec<Action> {
        let limit = self.retry_limit.0;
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
        actions
    }

    /// Retire et rend la première opération en attente pour laquelle `is_ready` répond vrai.
    ///
    /// # Errors
    ///
    /// Propage l'erreur de `is_ready` sans modifier le tampon.
    pub(crate) fn take_ready_op<E>(
        &mut self,
        mut is_ready: impl FnMut(&VerifiedOp) -> Result<bool, E>,
    ) -> Result<Option<ReadyOp>, E> {
        let mut ready = None;
        for (id, entry) in self.awaiting.iter() {
            if is_ready(&entry.op)? {
                ready = Some(*id);
                break;
            }
        }
        Ok(ready
            .and_then(|id| self.awaiting.remove(&id))
            .map(|entry| ReadyOp {
                op: entry.op,
                origin: entry.retry.origin,
            }))
    }

    #[must_use]
    pub(crate) fn unverified_len(&self) -> usize {
        self.unverified.len()
    }

    #[must_use]
    pub(crate) fn unverified_digests(&self) -> Vec<EnvelopeDigest> {
        self.unverified.iter().map(|(digest, _)| *digest).collect()
    }

    #[must_use]
    pub(crate) fn unverified_entry(&self, digest: &EnvelopeDigest) -> Option<(Frame, LinkId)> {
        self.unverified
            .get(digest)
            .map(|entry| (entry.frame.clone(), entry.retry.origin))
    }

    pub(crate) fn update_unverified_request(
        &mut self,
        digest: &EnvelopeDigest,
        request: Option<Frame>,
    ) {
        if let Some(entry) = self.unverified.get_mut(digest) {
            entry.retry.request = request;
        }
    }

    pub(crate) fn remove_unverified(&mut self, digest: &EnvelopeDigest) {
        self.unverified.remove(digest);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InsertOutcome {
    Added,
    Duplicate,
    Evicted,
}

/// Tampon d'attente borné par ordre d'arrivée ; plein, il évince la plus ancienne entrée.
#[derive(Debug, Clone)]
struct Buffer<K, V> {
    capacity: NonZeroUsize,
    entries: VecDeque<(K, V)>,
}

impl<K: PartialEq + Clone, V> Buffer<K, V> {
    fn new(capacity: NonZeroUsize) -> Self {
        Self {
            capacity,
            entries: VecDeque::new(),
        }
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn get(&self, key: &K) -> Option<&V> {
        self.entries
            .iter()
            .find_map(|(held, value)| (held == key).then_some(value))
    }

    fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.entries
            .iter_mut()
            .find_map(|(held, value)| (held == key).then_some(value))
    }

    fn insert(&mut self, key: K, value: V) -> InsertOutcome {
        self.insert_evicting(key, value, |entries| {
            entries.iter().next().map(|(held, _)| held.clone())
        })
    }

    /// Plein, évince la plus ancienne entrée du pair qui en détient le plus (`origin_of` donne le
    /// pair d'une entrée), l'entrée entrante comptée pour son pair ; à égalité, le pair
    /// entrant d'abord, sinon celui dont l'entrée est la plus ancienne.
    fn insert_fair(&mut self, key: K, value: V, origin_of: fn(&V) -> LinkId) -> InsertOutcome {
        let incoming = origin_of(&value);
        self.insert_evicting(key, value, |entries| {
            let mut loads: BTreeMap<LinkId, usize> = BTreeMap::new();
            for (_, entry) in entries.iter() {
                let count = loads.entry(origin_of(entry)).or_insert(0);
                *count = count.saturating_add(1);
            }
            let load = |peer: LinkId| {
                let count = loads.get(&peer).copied().unwrap_or(0);
                if peer == incoming {
                    count.saturating_add(1)
                } else {
                    count
                }
            };
            let heaviest = loads
                .keys()
                .copied()
                .chain(core::iter::once(incoming))
                .map(load)
                .max()?;
            let victim = if loads.contains_key(&incoming) && load(incoming) == heaviest {
                incoming
            } else {
                entries
                    .iter()
                    .map(|(_, entry)| origin_of(entry))
                    .find(|peer| load(*peer) == heaviest)?
            };
            entries
                .iter()
                .find(|(_, entry)| origin_of(entry) == victim)
                .map(|(held, _)| held.clone())
        })
    }

    fn insert_evicting(
        &mut self,
        key: K,
        value: V,
        victim: impl FnOnce(&Self) -> Option<K>,
    ) -> InsertOutcome {
        if self.get(&key).is_some() {
            return InsertOutcome::Duplicate;
        }
        let evicted = if self.entries.len() >= self.capacity.get() {
            victim(self).is_some_and(|oldest| self.remove(&oldest).is_some())
        } else {
            false
        };
        self.entries.push_back((key, value));
        if evicted {
            InsertOutcome::Evicted
        } else {
            InsertOutcome::Added
        }
    }

    fn pop_front(&mut self) -> Option<(K, V)> {
        self.entries.pop_front()
    }

    fn remove(&mut self, key: &K) -> Option<V> {
        let at = self.entries.iter().position(|(held, _)| held == key)?;
        self.entries.remove(at).map(|(_, value)| value)
    }

    fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries.iter().map(|(key, value)| (key, value))
    }

    fn iter_mut(&mut self) -> impl Iterator<Item = (&K, &mut V)> {
        self.entries.iter_mut().map(|(key, value)| (&*key, value))
    }
}

#[derive(Debug)]
struct Awaiting {
    op: VerifiedOp,
    retry: Retry,
}

#[derive(Debug)]
pub(crate) struct Deferred {
    pub(crate) frame: Frame,
    pub(crate) origin: LinkId,
    queued_at: UnixMillis,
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

#[cfg(test)]
mod tests {
    use alloc::vec;
    use core::num::NonZeroUsize;

    use mx_core::{Hlc, Millis, Operation, Priority, UnixMillis, VerifiedOp};
    use mx_crypto::{envelope_digest, seal_verified, Ed25519Signer, EnvelopeDigest};
    use mx_ports::{Frame, Signer};

    use super::*;

    const LINK_A: LinkId = LinkId(1);
    const LINK_B: LinkId = LinkId(2);

    fn cap(n: usize) -> NonZeroUsize {
        NonZeroUsize::new(n).expect("capacité non nulle")
    }

    fn frame(tag: u8) -> Frame {
        Frame { bytes: vec![tag] }
    }

    fn digest(tag: u8) -> EnvelopeDigest {
        envelope_digest(&[tag])
    }

    fn verified_op(seq: u64) -> VerifiedOp {
        let signer = Ed25519Signer::from_seed([7; 32]);
        let op = Operation::new(
            "/t1/c42/state/track/1".parse().expect("nom"),
            Vec::new(),
            Hlc::from_raw((100 + seq) << 16),
            signer.public_key(),
            Priority::Routine,
            vec![u8::try_from(seq).expect("petit")],
        )
        .expect("opération");
        seal_verified(op, &signer).expect("scellement").1
    }

    #[test]
    fn park_op_emits_initial_request_ignores_duplicates_and_tracks_eviction() {
        let mut pending = Pending::new(cap(2), cap(2), RetryLimit(2), Millis(100));
        let op1 = verified_op(1);
        let op2 = verified_op(2);
        let op3 = verified_op(3);

        assert_eq!(
            pending.park_op(op1.clone(), LINK_A, frame(1), UnixMillis(1_000)),
            Some(Action::Send {
                to: LINK_A,
                frame: frame(1),
            })
        );
        assert_eq!(
            pending.park_op(op1, LINK_B, frame(9), UnixMillis(1_010)),
            None
        );
        assert_eq!(pending.evicted(), 0);

        assert_eq!(
            pending.park_op(op2, LINK_A, frame(2), UnixMillis(1_020)),
            Some(Action::Send {
                to: LINK_A,
                frame: frame(2),
            })
        );
        assert_eq!(pending.evicted(), 0);

        assert_eq!(
            pending.park_op(op3, LINK_B, frame(3), UnixMillis(1_030)),
            Some(Action::Send {
                to: LINK_B,
                frame: frame(3),
            })
        );
        assert_eq!(pending.evicted(), 1);
        assert_eq!(pending.next_deadline(), Some(UnixMillis(1_120)));
    }

    #[test]
    fn park_frame_handles_absent_request_duplicates_and_eviction() {
        let mut pending = Pending::new(cap(2), cap(2), RetryLimit(1), Millis(50));

        assert_eq!(
            pending.park_frame(digest(1), frame(10), LINK_A, None, UnixMillis(100)),
            None
        );
        assert_eq!(
            pending.park_frame(
                digest(1),
                frame(10),
                LINK_B,
                Some(frame(99)),
                UnixMillis(110)
            ),
            None
        );
        assert_eq!(pending.unverified_len(), 1);
        assert_eq!(pending.evicted(), 0);

        assert_eq!(
            pending.park_frame(
                digest(2),
                frame(20),
                LINK_B,
                Some(frame(2)),
                UnixMillis(120)
            ),
            Some(Action::Send {
                to: LINK_B,
                frame: frame(2),
            })
        );
        assert_eq!(
            pending.park_frame(
                digest(3),
                frame(30),
                LINK_A,
                Some(frame(3)),
                UnixMillis(130)
            ),
            Some(Action::Send {
                to: LINK_A,
                frame: frame(3),
            })
        );
        assert_eq!(pending.evicted(), 1);
        assert_eq!(pending.unverified_digests(), vec![digest(2), digest(3)]);
    }

    #[test]
    fn next_deadline_picks_earliest_across_both_buffers() {
        let mut pending = Pending::new(cap(4), cap(4), RetryLimit(2), Millis(100));
        assert_eq!(pending.next_deadline(), None);

        pending.park_op(verified_op(1), LINK_A, frame(1), UnixMillis(500));
        assert_eq!(pending.next_deadline(), Some(UnixMillis(600)));

        pending.park_frame(
            digest(1),
            frame(10),
            LINK_B,
            Some(frame(2)),
            UnixMillis(450),
        );
        assert_eq!(pending.next_deadline(), Some(UnixMillis(550)));
    }

    #[test]
    fn tick_retries_with_exponential_backoff_and_abandons_after_limit() {
        let mut pending = Pending::new(cap(4), cap(4), RetryLimit(2), Millis(100));
        pending.park_op(verified_op(1), LINK_A, frame(1), UnixMillis(1_000));

        assert!(pending.tick(UnixMillis(1_099)).is_empty());
        assert_eq!(pending.abandoned(), 0);

        assert_eq!(
            pending.tick(UnixMillis(1_100)),
            vec![Action::Send {
                to: LINK_A,
                frame: frame(1),
            }]
        );
        assert_eq!(pending.next_deadline(), Some(UnixMillis(1_300)));

        assert!(pending.tick(UnixMillis(1_299)).is_empty());
        assert_eq!(
            pending.tick(UnixMillis(1_300)),
            vec![Action::Send {
                to: LINK_A,
                frame: frame(1),
            }]
        );
        assert_eq!(pending.next_deadline(), Some(UnixMillis(1_700)));
        assert_eq!(pending.abandoned(), 0);

        assert!(pending.tick(UnixMillis(1_700)).is_empty());
        assert_eq!(pending.abandoned(), 1);
        assert_eq!(pending.next_deadline(), None);
    }

    #[test]
    fn unverified_without_request_still_expires_and_counts_as_abandoned() {
        let mut pending = Pending::new(cap(4), cap(4), RetryLimit(1), Millis(100));
        pending.park_frame(digest(1), frame(10), LINK_A, None, UnixMillis(1_000));

        assert!(pending.tick(UnixMillis(1_100)).is_empty());
        assert_eq!(pending.abandoned(), 0);
        assert_eq!(pending.next_deadline(), Some(UnixMillis(1_300)));

        assert!(pending.tick(UnixMillis(1_300)).is_empty());
        assert_eq!(pending.abandoned(), 1);
        assert_eq!(pending.unverified_len(), 0);
        assert_eq!(pending.next_deadline(), None);
    }

    #[test]
    fn take_ready_op_removes_the_first_matching_op_and_preserves_origin() {
        let mut pending = Pending::new(cap(4), cap(4), RetryLimit(2), Millis(100));
        let op1 = verified_op(1);
        let op2 = verified_op(2);
        let target = op2.id();
        pending.park_op(op1.clone(), LINK_A, frame(1), UnixMillis(1_000));
        pending.park_op(op2, LINK_B, frame(2), UnixMillis(1_050));

        let ready = pending
            .take_ready_op::<()>(|op| Ok(op.id() == target))
            .expect("sans erreur")
            .expect("op2 prête");
        assert_eq!(ready.op.id(), target);
        assert_eq!(ready.origin, LINK_B);

        let none = pending
            .take_ready_op::<()>(|op| Ok(op.id() == target))
            .expect("sans erreur");
        assert!(none.is_none());

        let first = pending
            .take_ready_op::<()>(|op| Ok(op.id() == op1.id()))
            .expect("sans erreur")
            .expect("op1 prête");
        assert_eq!(first.origin, LINK_A);
        assert_eq!(pending.next_deadline(), None);
    }

    #[test]
    fn unverified_request_can_be_updated_and_entry_removed() {
        let mut pending = Pending::new(cap(4), cap(4), RetryLimit(2), Millis(100));
        pending.park_frame(
            digest(1),
            frame(10),
            LINK_A,
            Some(frame(1)),
            UnixMillis(1_000),
        );
        assert_eq!(
            pending.unverified_entry(&digest(1)),
            Some((frame(10), LINK_A))
        );

        pending.update_unverified_request(&digest(1), Some(frame(2)));
        assert_eq!(
            pending.tick(UnixMillis(1_100)),
            vec![Action::Send {
                to: LINK_A,
                frame: frame(2),
            }]
        );

        pending.remove_unverified(&digest(1));
        assert_eq!(pending.unverified_entry(&digest(1)), None);
        assert_eq!(pending.unverified_len(), 0);
        assert_eq!(pending.next_deadline(), None);
    }
}
