use alloc::collections::{BTreeSet, VecDeque};
use alloc::vec::Vec;

use mx_core::{OpId, Priority};
use mx_ports::Outgoing;

use crate::engine::LinkId;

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

/// Réponses en attente pour un pair, dédoublonnées par identifiant d'opération.
#[derive(Debug, Default)]
pub(crate) struct AnswerQueue {
    queue: VecDeque<Outgoing>,
    queued: BTreeSet<OpId>,
}

fn answer_id(item: &Outgoing) -> Option<&OpId> {
    match item {
        Outgoing::Operation { meta, .. } => Some(&meta.id),
        _ => None,
    }
}

impl AnswerQueue {
    pub(crate) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub(crate) fn push(&mut self, item: Outgoing) {
        if let Some(id) = answer_id(&item) {
            if !self.queued.insert(*id) {
                return;
            }
        }
        self.queue.push_back(item);
    }

    /// Retire de la tête les réponses qui tiennent ensemble dans `budget_bytes` une fois
    /// rangées dans une trame simple ou composite, et rend les réponses retenues avec leur
    /// taille sur le fil.
    pub(crate) fn admit(&mut self, budget_bytes: usize) -> (Vec<Outgoing>, usize) {
        let mut admitted = Vec::new();
        let mut body_bytes = 0_usize;
        let mut wire_bytes = 0_usize;
        while let Some(front) = self.queue.front() {
            let body_len = front.encoded_len();
            let count = admitted.len().saturating_add(1);
            let size = if count == 1 {
                body_len.saturating_add(1)
            } else {
                1_usize
                    .saturating_add(count.saturating_mul(3))
                    .saturating_add(body_bytes)
                    .saturating_add(body_len)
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
            body_bytes = body_bytes.saturating_add(body_len);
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

    use super::*;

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
    fn answer_queue_deduplicates_and_requeues_after_admission() {
        let mut queue = AnswerQueue::default();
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
        let mut queue = AnswerQueue::default();
        queue.push(operation(1, 8));
        let (admitted, wire) = queue.admit(8);
        assert!(admitted.is_empty());
        assert_eq!(wire, 0);
        let (admitted, wire) = queue.admit(9);
        assert_eq!(admitted.len(), 1);
        assert_eq!(wire, 9);

        let mut pair = AnswerQueue::default();
        pair.push(operation(2, 8));
        pair.push(operation(3, 8));
        let (admitted, wire) = pair.admit(22);
        assert_eq!(admitted.len(), 1);
        assert_eq!(wire, 9);
        let (admitted, _) = pair.admit(8);
        assert!(admitted.is_empty());
        let (admitted, wire) = pair.admit(9);
        assert_eq!(admitted.len(), 1);
        assert_eq!(wire, 9);

        let mut packed = AnswerQueue::default();
        packed.push(operation(4, 8));
        packed.push(operation(5, 8));
        let (admitted, wire) = packed.admit(22);
        assert_eq!(admitted.len(), 1);
        assert_eq!(wire, 9);
        let (admitted, _) = packed.admit(8);
        assert!(admitted.is_empty());
        let mut full = AnswerQueue::default();
        full.push(operation(6, 8));
        full.push(operation(7, 8));
        let (admitted, wire) = full.admit(23);
        assert_eq!(admitted.len(), 2);
        assert_eq!(wire, 23);
    }
}
