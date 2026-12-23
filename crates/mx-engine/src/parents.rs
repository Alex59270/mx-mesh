use alloc::collections::{BTreeSet, VecDeque};
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use mx_core::{Envelope, OpId, Priority};
use mx_ports::Outgoing;
use mx_sched::frame_wire_len;

use crate::engine::LinkId;
use crate::frame::FrameBody;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParentRequest {
    pub(crate) bytes: Vec<u8>,
    pub(crate) priority: Priority,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParentRequestEmission {
    pub(crate) to: LinkId,
    pub(crate) request: ParentRequest,
}

/// Priorité portée par la forme reçue : celle de l'opération, ou la plus haute du lot.
#[must_use]
pub(crate) fn frame_priority(body: &FrameBody) -> Priority {
    match body {
        FrameBody::Envelope(Envelope::Unit { op, .. }) => op.priority(),
        FrameBody::Envelope(Envelope::Batch { ops, .. }) => ops
            .iter()
            .map(|op| op.priority())
            .fold(Priority::Routine, Priority::max),
        FrameBody::Envelope(Envelope::BatchProof { op, .. }) => op.priority(),
        FrameBody::CompressedUnit(unit) => unit.priority(),
        FrameBody::CompressedBatch(batch) => batch
            .entries()
            .iter()
            .map(|entry| entry.priority())
            .fold(Priority::Routine, Priority::max),
        FrameBody::CompressedProof(proof) => proof.entry().priority(),
        FrameBody::ParentsRequest(_)
        | FrameBody::CustodyAck(_)
        | FrameBody::NameHint(_)
        | FrameBody::RegistryFingerprint(_)
        | FrameBody::Sync(_)
        | FrameBody::Composite(_) => Priority::Routine,
    }
}

/// File des réponses en attente pour un lien, bornée et dédoublonnée par identifiant
/// d'opération.
#[derive(Debug)]
pub(crate) struct AnswerQueue {
    capacity: NonZeroUsize,
    queue: VecDeque<Outgoing>,
    queued: BTreeSet<OpId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PushOutcome {
    Added,
    Duplicate,
    Dropped,
}

fn answer_id(item: &Outgoing) -> Option<&OpId> {
    match item {
        Outgoing::Operation { meta, .. } => Some(&meta.id),
        _ => None,
    }
}

impl AnswerQueue {
    pub(crate) fn new(capacity: NonZeroUsize) -> Self {
        Self {
            capacity,
            queue: VecDeque::new(),
            queued: BTreeSet::new(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub(crate) fn is_full(&self) -> bool {
        self.queue.len() >= self.capacity.get()
    }

    pub(crate) fn push(&mut self, item: Outgoing) -> PushOutcome {
        if let Some(id) = answer_id(&item) {
            if self.queued.contains(id) {
                return PushOutcome::Duplicate;
            }
        }
        if self.queue.len() >= self.capacity.get() {
            return PushOutcome::Dropped;
        }
        if let Some(id) = answer_id(&item) {
            self.queued.insert(*id);
        }
        self.queue.push_back(item);
        PushOutcome::Added
    }

    /// Retire de la tête les réponses qui tiennent ensemble dans `budget_bytes` une fois
    /// rangées dans une trame simple ou composite d'au plus [`mx_sched::MAX_COMPOSITE_ITEMS`]
    /// éléments, et rend les réponses retenues avec leur taille sur le fil.
    pub(crate) fn admit(&mut self, budget_bytes: usize) -> (Vec<Outgoing>, usize) {
        let mut admitted = Vec::new();
        let mut body_bytes = 0_usize;
        let mut wire_bytes = 0_usize;
        while let Some(front) = self.queue.front() {
            let body_len = front.encoded_len();
            let count = admitted.len().saturating_add(1);
            let new_body = body_bytes.saturating_add(body_len);
            let Some(size) = frame_wire_len(count, new_body) else {
                break;
            };
            if size > budget_bytes {
                break;
            }
            let Some(item) = self.queue.pop_front() else {
                break;
            };
            if let Some(id) = answer_id(&item) {
                self.queued.remove(id);
            }
            body_bytes = new_body;
            wire_bytes = size;
            admitted.push(item);
        }
        (admitted, wire_bytes)
    }
}

/// Premier lien ouvert après `current` dans l'ordre croissant, en bouclant, ou le premier
/// autre lien ouvert ; `None` si aucun autre lien n'est ouvert.
#[must_use]
pub(crate) fn other_open_link(open: &[LinkId], current: LinkId) -> Option<LinkId> {
    let after = open.iter().copied().find(|&link| link > current);
    after
        .or_else(|| open.first().copied())
        .filter(|&link| link != current)
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use mx_core::{DataClass, EntityName, Hlc, OpId, OpMeta, Priority, PublicKey};
    use mx_crypto::name_short_id;

    use super::*;
    use crate::frame::NameHint;

    fn operation(id_byte: u8, body_len: usize) -> Outgoing {
        let entity: EntityName = "/t1/c42/state/track/a".parse().expect("nom conforme");
        let bytes = vec![id_byte; body_len];
        Outgoing::Operation {
            meta: OpMeta {
                id: OpId([id_byte; 32]),
                class: DataClass::State,
                entity,
                priority: Priority::Routine,
                hlc: Hlc::default(),
                author: PublicKey([0; 32]),
                encoded_len: bytes.len(),
            },
            bytes,
        }
    }

    fn fresh_queue() -> AnswerQueue {
        AnswerQueue::new(NonZeroUsize::new(200).expect("capacité non nulle"))
    }

    #[test]
    fn a_name_hint_body_has_routine_priority() {
        let entity: EntityName = "/t1/c42/obs/track/a".parse().expect("nom conforme");
        let hint = NameHint::new(name_short_id(&entity), entity).expect("indice cohérent");
        assert_eq!(
            frame_priority(&FrameBody::NameHint(hint)),
            Priority::Routine
        );
    }

    #[test]
    fn other_open_link_picks_the_next_open_link_and_wraps_around() {
        const A: LinkId = LinkId(1);
        const B: LinkId = LinkId(2);
        const C: LinkId = LinkId(3);
        assert_eq!(other_open_link(&[], A), None);
        assert_eq!(other_open_link(&[A], A), None);
        assert_eq!(other_open_link(&[A, B], A), Some(B));
        assert_eq!(other_open_link(&[A, B], B), Some(A));
        assert_eq!(other_open_link(&[A, C], B), Some(C));
    }

    #[test]
    fn answer_queue_is_full_exactly_at_capacity() {
        let mut queue = AnswerQueue::new(NonZeroUsize::new(2).expect("capacité non nulle"));
        assert!(!queue.is_full());
        queue.push(operation(1, 1));
        assert!(!queue.is_full());
        queue.push(operation(2, 1));
        assert!(queue.is_full());
        queue.admit(1_000);
        assert!(!queue.is_full());
    }

    #[test]
    fn answer_queue_deduplicates_and_requeues_after_admission() {
        let mut queue = fresh_queue();
        assert!(queue.is_empty());
        queue.push(operation(1, 8));
        queue.push(operation(1, 8));
        assert!(!queue.is_empty());
        let (admitted, _) = queue.admit(200);
        assert_eq!(admitted.len(), 1);
        assert!(queue.is_empty());
        queue.push(operation(1, 8));
        let (admitted, _) = queue.admit(200);
        assert_eq!(admitted.len(), 1);
    }

    #[test]
    fn admit_accounts_for_the_simple_or_composite_frame_wire_size() {
        let mut queue = fresh_queue();
        queue.push(operation(1, 8));
        let (admitted, wire) = queue.admit(8);
        assert!(admitted.is_empty());
        assert_eq!(wire, 0);
        let (admitted, wire) = queue.admit(9);
        assert_eq!(admitted.len(), 1);
        assert_eq!(wire, 9);

        let mut two_items = fresh_queue();
        two_items.push(operation(2, 8));
        two_items.push(operation(3, 8));
        let (admitted, wire) = two_items.admit(22);
        assert_eq!(admitted.len(), 1);
        assert_eq!(wire, 9);
        let (admitted, _) = two_items.admit(8);
        assert!(admitted.is_empty());
        let (admitted, wire) = two_items.admit(9);
        assert_eq!(admitted.len(), 1);
        assert_eq!(wire, 9);

        let mut packed = fresh_queue();
        packed.push(operation(4, 8));
        packed.push(operation(5, 8));
        let (admitted, wire) = packed.admit(22);
        assert_eq!(admitted.len(), 1);
        assert_eq!(wire, 9);
        let (admitted, _) = packed.admit(8);
        assert!(admitted.is_empty());
        let mut full = fresh_queue();
        full.push(operation(6, 8));
        full.push(operation(7, 8));
        let (admitted, wire) = full.admit(23);
        assert_eq!(admitted.len(), 2);
        assert_eq!(wire, 23);
    }

    #[test]
    fn admit_stops_at_the_composite_item_limit() {
        let mut queue = fresh_queue();
        for id in 1..=9_u8 {
            queue.push(operation(id, 1));
        }
        let (admitted, wire) = queue.admit(1_000);
        assert_eq!(admitted.len(), 8);
        assert_eq!(wire, 1 + 8 * 3 + 8);
        let (rest, _) = queue.admit(1_000);
        assert_eq!(rest.len(), 1);
    }

    #[test]
    fn answer_queue_drops_excess_at_capacity_and_frees_slots_after_admission() {
        let mut queue = AnswerQueue::new(NonZeroUsize::new(2).expect("capacité non nulle"));
        assert_eq!(queue.push(operation(1, 1)), PushOutcome::Added);
        assert_eq!(queue.push(operation(1, 1)), PushOutcome::Duplicate);
        assert_eq!(queue.push(operation(2, 1)), PushOutcome::Added);
        assert_eq!(queue.push(operation(3, 1)), PushOutcome::Dropped);
        let (admitted, _) = queue.admit(1_000);
        assert_eq!(admitted.len(), 2);
        assert_eq!(queue.push(operation(3, 1)), PushOutcome::Added);
    }
}
