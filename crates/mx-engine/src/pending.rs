use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use mx_core::{splitmix64, Millis, OpId, PublicKey, UnixMillis, VerifiedOp};
use mx_crypto::EnvelopeDigest;
use mx_ports::Frame;

use crate::clock_guard::shifted;
use crate::engine::{body_cites, FailoverAfter, LinkId, RetryLimit};
use crate::frame::decode_frame;
use crate::parents::{other_open_link, ParentRequest, ParentRequestEmission};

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
    retry_seed: u64,
    failover_after: FailoverAfter,
    entries_seen: u64,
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
        retry_seed: u64,
        failover_after: FailoverAfter,
    ) -> Self {
        Self {
            awaiting: Buffer::new(parents_capacity),
            unverified: Buffer::new(unverified_capacity),
            deferred: Buffer::new(unverified_capacity),
            deferred_seq: 0,
            retry_limit,
            retry_delay,
            retry_seed,
            failover_after,
            entries_seen: 0,
            abandoned: 0,
            evicted: 0,
        }
    }

    #[must_use]
    pub(crate) fn next_deadline(&self) -> Option<UnixMillis> {
        let verified = self.awaiting.iter().map(|(_, entry)| entry.retry.due);
        let unverified = self.unverified.iter().map(|(_, entry)| entry.retry.due);
        verified.chain(unverified).min()
    }

    /// Déplace de `shift` chaque relance armée. Les délais, mesurés entre deux dates, ne changent
    /// pas.
    pub(crate) fn shift(&mut self, shift: i128) {
        for (_, entry) in self.awaiting.iter_mut() {
            entry.retry.due = shifted(entry.retry.due, shift);
        }
        for (_, entry) in self.unverified.iter_mut() {
            entry.retry.due = shifted(entry.retry.due, shift);
        }
    }

    /// Pour chaque identifiant, le rang de la plus ancienne attente qui le cite comme parent :
    /// les opérations vérifiées dans leur ordre d'arrivée, puis les trames non vérifiées.
    /// `usize::MAX` : aucune.
    pub(crate) fn cited_ranks(&self, ids: &[OpId]) -> Vec<usize> {
        let mut ranks = Vec::new();
        ranks.resize(ids.len(), usize::MAX);
        let mut rank = 0usize;
        for (_, entry) in self.awaiting.iter() {
            let parents = entry.op.op().parents();
            for (id, found) in ids.iter().zip(&mut ranks) {
                if parents.contains(id) {
                    *found = rank.min(*found);
                }
            }
            rank = rank.saturating_add(1);
        }
        for (_, entry) in self.unverified.iter() {
            if let Ok(body) = decode_frame(&entry.frame) {
                for (id, found) in ids.iter().zip(&mut ranks) {
                    if body_cites(&body, id) {
                        *found = rank.min(*found);
                    }
                }
            }
            rank = rank.saturating_add(1);
        }
        ranks
    }

    /// Vrai si une attente, vérifiée ou non, cite `id` comme parent.
    pub(crate) fn cites(&self, id: &OpId) -> bool {
        self.cited_ranks(&[*id]) != [usize::MAX]
    }

    /// Met une trame reçue en attente d'un jeton de vérification de son lien.
    pub(crate) fn defer(&mut self, frame: Frame, origin: LinkId, progress: Progress) {
        let (seq, entry) = self.deferred_entry(frame, origin, progress);
        if self.deferred.insert_fair(seq, entry, |entry| entry.origin) == InsertOutcome::Evicted {
            self.evicted = self.evicted.saturating_add(1);
        }
    }

    /// Comme [`Pending::defer`], mais en tête de file et sans éviction : l'appelant garantit que
    /// la file est vide ou qu'il vient d'en retirer la trame.
    pub(crate) fn defer_first(&mut self, frame: Frame, origin: LinkId, progress: Progress) {
        let (seq, entry) = self.deferred_entry(frame, origin, progress);
        self.deferred.push_front(seq, entry);
    }

    fn deferred_entry(
        &mut self,
        frame: Frame,
        origin: LinkId,
        progress: Progress,
    ) -> (u64, Deferred) {
        let seq = self.deferred_seq;
        self.deferred_seq = self.deferred_seq.saturating_add(1);
        let entry = Deferred {
            frame,
            origin,
            progress,
        };
        (seq, entry)
    }

    /// Retire et rend la plus ancienne trame en attente dont le lien répond vrai à `ready` :
    /// l'ordre d'arrivée d'un lien est gardé.
    pub(crate) fn take_deferred(
        &mut self,
        mut ready: impl FnMut(LinkId) -> bool,
    ) -> Option<Deferred> {
        self.deferred
            .take_first(|entry| ready(entry.origin))
            .map(|(_, entry)| entry)
    }

    pub(crate) fn has_deferred_from(&self, origin: LinkId) -> bool {
        self.deferred
            .iter()
            .any(|(_, entry)| entry.origin == origin)
    }

    pub(crate) fn deferred_origins(&self) -> impl Iterator<Item = LinkId> + '_ {
        self.deferred.iter().map(|(_, entry)| entry.origin)
    }

    #[cfg(test)]
    fn unverified_due(&self, digest: &EnvelopeDigest) -> Option<UnixMillis> {
        self.unverified.get(digest).map(|entry| entry.retry.due)
    }

    #[must_use]
    pub(crate) fn abandoned(&self) -> u64 {
        self.abandoned
    }

    #[must_use]
    pub(crate) fn evicted(&self) -> u64 {
        self.evicted
    }

    /// Calendrier d'une nouvelle entrée : chaque entrée tire son aléa d'un flux propre, dérivé de
    /// la graine de l'appelant et du rang d'arrivée.
    fn new_retry(
        &mut self,
        origin: LinkId,
        request: Option<ParentRequest>,
        now: UnixMillis,
    ) -> Retry {
        self.entries_seen = self.entries_seen.wrapping_add(1);
        let stream = splitmix64(self.retry_seed ^ self.entries_seen.wrapping_mul(GOLDEN));
        Retry::new(origin, request, self.retry_delay, stream, now)
    }

    /// Met une opération vérifiée en attente de ses parents ; retourne la demande initiale à
    /// émettre vers le lien d'origine, ou `None` si l'opération attend déjà.
    pub(crate) fn park_op(
        &mut self,
        op: VerifiedOp,
        origin: LinkId,
        request: ParentRequest,
        now: UnixMillis,
    ) -> Option<ParentRequestEmission> {
        let id = op.id();
        let initial = ParentRequestEmission {
            to: origin,
            request: request.clone(),
        };
        let entry = Awaiting {
            op,
            retry: self.new_retry(origin, Some(request), now),
        };
        match self.awaiting.insert(id, entry) {
            InsertOutcome::Duplicate => None,
            InsertOutcome::Added => Some(initial),
            InsertOutcome::Evicted => {
                self.evicted = self.evicted.saturating_add(1);
                Some(initial)
            }
        }
    }

    /// Met une trame non vérifiée en attente ; retourne la demande initiale à émettre vers le
    /// lien d'origine s'il y en a une et que la trame n'était pas déjà en attente.
    pub(crate) fn park_frame(
        &mut self,
        digest: EnvelopeDigest,
        frame: Frame,
        origin: LinkId,
        request: Option<ParentRequest>,
        now: UnixMillis,
    ) -> Option<ParentRequestEmission> {
        let initial = request.clone().map(|request| ParentRequestEmission {
            to: origin,
            request,
        });
        let entry = Unresolved {
            frame,
            sender: origin,
            retry: self.new_retry(origin, request.clone(), now),
        };
        match self
            .unverified
            .insert_fair(digest, entry, |entry| entry.retry.current)
        {
            InsertOutcome::Duplicate => None,
            InsertOutcome::Added => initial,
            InsertOutcome::Evicted => {
                self.evicted = self.evicted.saturating_add(1);
                initial
            }
        }
    }

    /// Fait avancer les relances des deux tampons à `now`, renvoie les demandes dues vers un
    /// lien ouvert et abandonne les entrées ayant épuisé leurs relances.
    pub(crate) fn tick(&mut self, now: UnixMillis, open: &[LinkId]) -> Vec<ParentRequestEmission> {
        let limit = self.retry_limit.0;
        let failover_after = self.failover_after.0;
        let mut emissions = Vec::new();
        let mut given_up = Vec::new();
        for (id, entry) in self.awaiting.iter_mut() {
            match entry.retry.step(now, limit, failover_after, open) {
                Step::Idle => {}
                Step::Resend(emission) => emissions.push(emission),
                Step::GiveUp => given_up.push(*id),
            }
        }
        let mut given_up_frames = Vec::new();
        for (digest, entry) in self.unverified.iter_mut() {
            match entry.retry.step(now, limit, failover_after, open) {
                Step::Idle => {}
                Step::Resend(emission) => emissions.push(emission),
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
        emissions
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
                origin: entry.retry.current,
            }))
    }

    #[must_use]
    pub(crate) fn unverified_len(&self) -> usize {
        self.unverified.len()
    }

    #[must_use]
    pub(crate) fn awaiting_len(&self) -> usize {
        self.awaiting.len()
    }

    #[must_use]
    pub(crate) fn deferred_len(&self) -> usize {
        self.deferred.len()
    }

    #[must_use]
    pub(crate) fn unverified_digests(&self) -> Vec<EnvelopeDigest> {
        self.unverified.iter().map(|(digest, _)| *digest).collect()
    }

    /// Trame, lien à interroger pour ce qui lui manque, et lien qui l'a apportée.
    #[must_use]
    pub(crate) fn unverified_entry(
        &self,
        digest: &EnvelopeDigest,
    ) -> Option<(Frame, LinkId, LinkId)> {
        self.unverified
            .get(digest)
            .map(|entry| (entry.frame.clone(), entry.retry.current, entry.sender))
    }

    pub(crate) fn update_unverified_request(
        &mut self,
        digest: &EnvelopeDigest,
        request: Option<ParentRequest>,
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

    fn push_front(&mut self, key: K, value: V) {
        self.entries.push_front((key, value));
    }

    fn take_first(&mut self, mut wanted: impl FnMut(&V) -> bool) -> Option<(K, V)> {
        let at = self.entries.iter().position(|(_, value)| wanted(value))?;
        self.entries.remove(at)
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
    pub(crate) progress: Progress,
}

/// Ce qu'une trame différée a déjà fait traiter.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Progress {
    /// Éléments traités, en tête de trame.
    pub(crate) done: usize,
    /// Dernière clé candidate essayée pour l'accusé de garde qui suit ces éléments.
    pub(crate) ack_after: Option<PublicKey>,
}

#[derive(Debug)]
struct Unresolved {
    frame: Frame,
    /// Lien qui a apporté la trame ; `retry.current` peut basculer vers un autre.
    sender: LinkId,
    retry: Retry,
}

/// Calendrier des relances d'une entrée en attente : la demande, quand il y en a une, repart
/// vers le voisin courant, bascule vers un autre lien ouvert après plusieurs échecs, jusqu'à
/// l'abandon.
#[derive(Debug)]
struct Retry {
    current: LinkId,
    request: Option<ParentRequest>,
    retries: u32,
    failures: u32,
    delay: Millis,
    stream: u64,
    due: UnixMillis,
}

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

enum Step {
    Idle,
    Resend(ParentRequestEmission),
    GiveUp,
}

impl Retry {
    fn new(
        current: LinkId,
        request: Option<ParentRequest>,
        delay: Millis,
        stream: u64,
        now: UnixMillis,
    ) -> Self {
        let mut retry = Self {
            current,
            request,
            retries: 0,
            failures: 0,
            delay,
            stream,
            due: now,
        };
        retry.schedule(now);
        retry
    }

    /// Échéance suivante : le délai courant plus un aléa dans `[0, délai / 2]`, tiré du flux de
    /// l'entrée, pour que deux nœuds qui attendent les mêmes parents ne relancent pas ensemble.
    fn schedule(&mut self, now: UnixMillis) {
        self.stream = splitmix64(self.stream);
        let span = (self.delay.0 / 2).saturating_add(1);
        let jitter = self.stream.checked_rem(span).unwrap_or(0);
        self.due = UnixMillis(now.0.saturating_add(self.delay.0).saturating_add(jitter));
    }

    fn step(&mut self, now: UnixMillis, limit: u32, failover_after: u32, open: &[LinkId]) -> Step {
        if self.due > now {
            return Step::Idle;
        }
        if open.is_empty() {
            self.schedule(now);
            return Step::Idle;
        }
        if self.retries >= limit {
            return Step::GiveUp;
        }
        self.retries = self.retries.saturating_add(1);
        self.delay = Millis(self.delay.0.saturating_mul(2));
        self.schedule(now);
        let Some(request) = self.request.clone() else {
            return Step::Idle;
        };
        let mut target = self.current;
        let mut switched = false;
        if !open.contains(&self.current) {
            if let Some(alt) = other_open_link(open, self.current) {
                self.current = alt;
                target = alt;
                self.failures = 0;
                switched = true;
            }
        }
        self.failures = self.failures.saturating_add(1);
        if !switched && self.failures >= failover_after {
            if let Some(alt) = other_open_link(open, self.current) {
                self.current = alt;
                target = alt;
                self.failures = 0;
            }
        }
        if !open.contains(&target) {
            return Step::Idle;
        }
        Step::Resend(ParentRequestEmission {
            to: target,
            request,
        })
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

    fn request(tag: u8) -> ParentRequest {
        ParentRequest {
            bytes: vec![tag],
            priority: Priority::Routine,
        }
    }

    fn emission(to: LinkId, tag: u8) -> ParentRequestEmission {
        ParentRequestEmission {
            to,
            request: request(tag),
        }
    }

    const OPEN: [LinkId; 2] = [LINK_A, LINK_B];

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

    /// L'échéance tombe entre `from + delay` et `from + delay + delay / 2` (aléa inclus).
    fn assert_in_window(due: Option<UnixMillis>, from: u64, delay: u64) {
        let due = due.expect("échéance").0;
        assert!(
            (from + delay..=from + delay + delay / 2).contains(&due),
            "échéance {due} hors de la fenêtre après {from} + {delay}"
        );
    }

    fn due(pending: &Pending) -> UnixMillis {
        pending.next_deadline().expect("échéance")
    }

    #[test]
    fn park_op_emits_initial_request_ignores_duplicates_and_tracks_eviction() {
        let mut pending = Pending::new(
            cap(2),
            cap(2),
            RetryLimit(2),
            Millis(100),
            0,
            FailoverAfter(3),
        );
        let op1 = verified_op(1);
        let op2 = verified_op(2);
        let op3 = verified_op(3);

        assert_eq!(
            pending.park_op(op1.clone(), LINK_A, request(1), UnixMillis(1_000)),
            Some(emission(LINK_A, 1))
        );
        assert_eq!(
            pending.park_op(op1, LINK_B, request(9), UnixMillis(1_010)),
            None
        );
        assert_eq!(pending.evicted(), 0);

        assert_eq!(
            pending.park_op(op2, LINK_A, request(2), UnixMillis(1_020)),
            Some(emission(LINK_A, 2))
        );
        assert_eq!(pending.evicted(), 0);

        assert_eq!(
            pending.park_op(op3, LINK_B, request(3), UnixMillis(1_030)),
            Some(emission(LINK_B, 3))
        );
        assert_eq!(pending.evicted(), 1);
        assert_in_window(pending.next_deadline(), 1_020, 100);
    }

    #[test]
    fn two_streams_from_different_seeds_do_not_share_their_due_instants() {
        let dues: Vec<UnixMillis> = (1..=2)
            .map(|seed| {
                let mut pending = Pending::new(
                    cap(4),
                    cap(4),
                    RetryLimit(2),
                    Millis(1_000),
                    seed,
                    FailoverAfter(3),
                );
                pending.park_op(verified_op(1), LINK_A, request(1), UnixMillis(0));
                due(&pending)
            })
            .collect();
        assert_ne!(dues[0], dues[1]);
    }

    #[test]
    fn entries_of_one_node_draw_their_own_jitter() {
        let mut pending = Pending::new(
            cap(4),
            cap(4),
            RetryLimit(2),
            Millis(1_000),
            0,
            FailoverAfter(3),
        );
        pending.park_op(verified_op(1), LINK_A, request(1), UnixMillis(0));
        pending.park_op(verified_op(2), LINK_A, request(2), UnixMillis(0));
        let dues: Vec<UnixMillis> = pending
            .awaiting
            .iter()
            .map(|(_, entry)| entry.retry.due)
            .collect();
        assert_eq!(dues.len(), 2);
        assert_ne!(dues[0], dues[1]);
    }

    #[test]
    fn park_frame_handles_absent_request_duplicates_and_eviction() {
        let mut pending = Pending::new(
            cap(2),
            cap(2),
            RetryLimit(1),
            Millis(50),
            0,
            FailoverAfter(3),
        );

        assert_eq!(
            pending.park_frame(digest(1), frame(10), LINK_A, None, UnixMillis(100)),
            None
        );
        assert_eq!(
            pending.park_frame(
                digest(1),
                frame(10),
                LINK_B,
                Some(request(99)),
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
                Some(request(2)),
                UnixMillis(120)
            ),
            Some(emission(LINK_B, 2))
        );
        assert_eq!(
            pending.park_frame(
                digest(3),
                frame(30),
                LINK_A,
                Some(request(3)),
                UnixMillis(130)
            ),
            Some(emission(LINK_A, 3))
        );
        assert_eq!(pending.evicted(), 1);
        assert_eq!(pending.unverified_digests(), vec![digest(2), digest(3)]);
    }

    #[test]
    fn a_frame_keeps_its_sender_when_its_request_fails_over() {
        let mut pending = Pending::new(
            cap(4),
            cap(4),
            RetryLimit(8),
            Millis(100),
            0,
            FailoverAfter(1),
        );
        pending.park_frame(
            digest(1),
            frame(10),
            LINK_A,
            Some(request(1)),
            UnixMillis(1_000),
        );

        pending.tick(due(&pending), &OPEN);

        assert_eq!(
            pending.unverified_entry(&digest(1)),
            Some((frame(10), LINK_B, LINK_A))
        );
    }

    #[test]
    fn next_deadline_picks_earliest_across_both_buffers() {
        let mut pending = Pending::new(
            cap(4),
            cap(4),
            RetryLimit(2),
            Millis(100),
            0,
            FailoverAfter(3),
        );
        assert_eq!(pending.next_deadline(), None);

        pending.park_op(verified_op(1), LINK_A, request(1), UnixMillis(500));
        let op_due = due(&pending);
        assert_in_window(Some(op_due), 500, 100);

        pending.park_frame(
            digest(1),
            frame(10),
            LINK_B,
            Some(request(2)),
            UnixMillis(450),
        );
        let frame_due = pending.unverified_due(&digest(1)).expect("échéance");
        assert_eq!(pending.next_deadline(), Some(op_due.min(frame_due)));
    }

    #[test]
    fn tick_retries_with_exponential_backoff_and_abandons_after_limit() {
        let mut pending = Pending::new(
            cap(4),
            cap(4),
            RetryLimit(2),
            Millis(100),
            0,
            FailoverAfter(3),
        );
        pending.park_op(verified_op(1), LINK_A, request(1), UnixMillis(1_000));
        let resend = vec![emission(LINK_A, 1)];

        let first = due(&pending);
        assert_in_window(Some(first), 1_000, 100);
        assert!(pending.tick(UnixMillis(first.0 - 1), &OPEN).is_empty());
        assert_eq!(pending.tick(first, &OPEN), resend);
        assert_in_window(pending.next_deadline(), first.0, 200);

        let second = due(&pending);
        assert!(pending.tick(UnixMillis(second.0 - 1), &OPEN).is_empty());
        assert_eq!(pending.tick(second, &OPEN), resend);
        assert_in_window(pending.next_deadline(), second.0, 400);
        assert_eq!(pending.abandoned(), 0);

        let last = due(&pending);
        assert!(pending.tick(last, &OPEN).is_empty());
        assert_eq!(pending.abandoned(), 1);
        assert_eq!(pending.next_deadline(), None);
    }

    #[test]
    fn unverified_without_request_still_expires_and_counts_as_abandoned() {
        let mut pending = Pending::new(
            cap(4),
            cap(4),
            RetryLimit(1),
            Millis(100),
            0,
            FailoverAfter(3),
        );
        pending.park_frame(digest(1), frame(10), LINK_A, None, UnixMillis(1_000));

        let first = due(&pending);
        assert!(pending.tick(first, &OPEN).is_empty());
        assert_eq!(pending.abandoned(), 0);
        assert_in_window(pending.next_deadline(), first.0, 200);

        assert!(pending.tick(due(&pending), &OPEN).is_empty());
        assert_eq!(pending.abandoned(), 1);
        assert_eq!(pending.unverified_len(), 0);
        assert_eq!(pending.next_deadline(), None);
    }

    #[test]
    fn take_ready_op_removes_the_first_matching_op_and_preserves_origin() {
        let mut pending = Pending::new(
            cap(4),
            cap(4),
            RetryLimit(2),
            Millis(100),
            0,
            FailoverAfter(3),
        );
        let op1 = verified_op(1);
        let op2 = verified_op(2);
        let target = op2.id();
        pending.park_op(op1.clone(), LINK_A, request(1), UnixMillis(1_000));
        pending.park_op(op2, LINK_B, request(2), UnixMillis(1_050));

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
        let mut pending = Pending::new(
            cap(4),
            cap(4),
            RetryLimit(2),
            Millis(100),
            0,
            FailoverAfter(3),
        );
        pending.park_frame(
            digest(1),
            frame(10),
            LINK_A,
            Some(request(1)),
            UnixMillis(1_000),
        );
        assert_eq!(
            pending.unverified_entry(&digest(1)),
            Some((frame(10), LINK_A, LINK_A))
        );

        pending.update_unverified_request(&digest(1), Some(request(2)));
        assert_eq!(
            pending.tick(due(&pending), &OPEN),
            vec![emission(LINK_A, 2)]
        );

        pending.remove_unverified(&digest(1));
        assert_eq!(pending.unverified_entry(&digest(1)), None);
        assert_eq!(pending.unverified_len(), 0);
        assert_eq!(pending.next_deadline(), None);
    }

    #[test]
    fn tick_without_open_link_emits_nothing_and_keeps_the_entry() {
        let mut pending = Pending::new(
            cap(4),
            cap(4),
            RetryLimit(2),
            Millis(100),
            0,
            FailoverAfter(3),
        );
        pending.park_op(verified_op(1), LINK_A, request(1), UnixMillis(1_000));
        let first = due(&pending);
        assert!(pending.tick(first, &[]).is_empty());
        assert_eq!(pending.abandoned(), 0);
        assert!(pending.next_deadline().is_some());

        let second = due(&pending);
        assert_eq!(pending.tick(second, &[LINK_B]), vec![emission(LINK_B, 1)]);
        assert_eq!(pending.abandoned(), 0);
    }
}
