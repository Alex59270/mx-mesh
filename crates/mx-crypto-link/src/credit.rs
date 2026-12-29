//! Octets rendus par le lien interne, convertis en octets de trames mx.

use alloc::collections::VecDeque;

/// Entrées en attente au plus. Un lien à grand budget ou à grand crédit peut l'atteindre.
const MAX_PENDING: usize = 256;

/// Ce qui reste à écouler d'un bout de la file du lien interne : un surcoût, puis des octets mx.
#[derive(Debug, Default)]
struct Due {
    overhead: usize,
    payload: usize,
}

/// Une entrée par trame mx en attente, plus une au plus, et jamais plus de [`MAX_PENDING`] : des
/// surcoûts qui se suivent n'en font qu'une. Au-delà de [`MAX_PENDING`], ce qui est remis rejoint
/// la dernière entrée, son surcoût passant avant les octets mx de celle-ci : leur crédit revient
/// plus tard, jamais plus tôt. Sans appel de [`Credit::release`], la file se remplit donc jusqu'à
/// cette borne.
#[derive(Debug, Default)]
pub(crate) struct Credit {
    /// Dans l'ordre de remise au lien interne.
    due: VecDeque<Due>,
    refused: usize,
}

impl Credit {
    /// Une trame de `len` octets mx a été remise au lien interne, quelle que soit sa réponse.
    pub(crate) fn handed(&mut self, len: usize, overhead: usize) {
        let full = self.due.len() >= MAX_PENDING;
        match self.due.back_mut() {
            Some(last) if full || last.payload == 0 => {
                last.overhead = last.overhead.saturating_add(overhead);
                last.payload = last.payload.saturating_add(len);
            }
            _ => self.due.push_back(Due {
                overhead,
                payload: len,
            }),
        }
    }

    /// Le crédit du moteur repart au maximum : les octets mx remis ou refusés jusqu'ici ne lui
    /// seront plus rendus.
    pub(crate) fn forget(&mut self) {
        let overhead = self.due.drain(..).fold(0, |sum: usize, due| {
            sum.saturating_add(due.overhead).saturating_add(due.payload)
        });
        self.due.push_back(Due {
            overhead,
            payload: 0,
        });
        self.refused = 0;
    }

    /// Une trame de `len` octets mx a été refusée avant le lien interne.
    pub(crate) fn refused(&mut self, len: usize) {
        self.refused = self.refused.saturating_add(len);
    }

    /// `inner` octets écoulés soldent la file dans l'ordre de remise : le total rendu ne dépasse
    /// jamais ce que le lien interne a écoulé, augmenté des trames qu'il n'a pas vues. Ce qui
    /// excède la file est perdu.
    pub(crate) fn release(&mut self, mut inner: usize) -> usize {
        let mut written: usize = 0;
        while let Some(front) = self.due.front_mut() {
            let paid = inner.min(front.overhead);
            front.overhead = front.overhead.saturating_sub(paid);
            inner = inner.saturating_sub(paid);
            let mx = inner.min(front.payload);
            front.payload = front.payload.saturating_sub(mx);
            inner = inner.saturating_sub(mx);
            written = written.saturating_add(mx);
            if front.overhead > 0 || front.payload > 0 {
                break;
            }
            self.due.pop_front();
        }
        written.saturating_add(core::mem::take(&mut self.refused))
    }

    /// Entrées en attente, et les octets qu'elles attendent du lien interne.
    #[cfg(test)]
    pub(crate) fn pending(&self) -> (usize, usize) {
        let bytes = self.due.iter().map(|due| due.overhead + due.payload).sum();
        (self.due.len(), bytes)
    }
}

/// Octets d'une entrée de la file.
#[cfg(test)]
pub(crate) const ENTRY_SIZE: usize = size_of::<Due>();

#[cfg(test)]
mod tests {
    use alloc::collections::VecDeque;
    use alloc::vec::Vec;

    use proptest::prelude::*;

    use super::*;

    #[test]
    fn the_overhead_is_written_off_before_any_mx_byte() {
        let mut credit = Credit::default();
        credit.handed(100, 25);
        assert_eq!(credit.release(0), 0);
        assert_eq!(credit.release(24), 0);
        assert_eq!(credit.release(1), 0);
        assert_eq!(credit.release(1), 1);
        assert_eq!(credit.release(98), 98);
        assert_eq!(credit.release(1), 1);
        assert_eq!(credit.release(1), 0);
    }

    #[test]
    fn an_overhead_handed_over_after_the_mx_bytes_does_not_absorb_their_credit() {
        let mut credit = Credit::default();
        credit.handed(100, 25);
        credit.handed(0, 193);
        assert_eq!(credit.release(125), 100);
    }

    #[test]
    fn overheads_in_a_row_make_a_single_entry_that_the_next_frame_joins() {
        let mut credit = Credit::default();
        credit.handed(100, 25);
        credit.handed(0, 193);
        credit.handed(0, 33);
        assert_eq!(credit.pending(), (2, 351));
        credit.handed(10, 25);
        assert_eq!(credit.pending(), (2, 386));
        credit.handed(10, 25);
        assert_eq!(credit.pending(), (3, 421));
    }

    #[test]
    fn a_drained_frame_leaves_the_queue_and_a_partly_drained_one_stays() {
        let mut credit = Credit::default();
        credit.handed(2, 25);
        credit.handed(3, 25);
        assert_eq!(credit.release(26), 1);
        assert_eq!(credit.pending(), (2, 29));
        assert_eq!(credit.release(1), 1);
        assert_eq!(credit.pending(), (1, 28));
    }

    /// Remplit la file de `frames` trames d'un octet mx et 10 de surcoût.
    fn filled(frames: usize) -> Credit {
        let mut credit = Credit::default();
        for _ in 0..frames {
            credit.handed(1, 10);
        }
        credit
    }

    #[test]
    fn the_queue_stops_growing_at_its_bound_and_renders_later_never_more() {
        let mut credit = filled(MAX_PENDING - 1);
        credit.handed(1, 10);
        assert_eq!(credit.pending().0, MAX_PENDING);
        assert_eq!(credit.release(11 * (MAX_PENDING - 1)), MAX_PENDING - 1);
        assert_eq!(credit.release(11), 1, "sous la borne, l'ordre exact");

        let mut credit = filled(MAX_PENDING);
        credit.handed(1, 10);
        assert_eq!(credit.pending(), (MAX_PENDING, 11 * (MAX_PENDING + 1)));
        assert_eq!(credit.release(11 * (MAX_PENDING - 1)), MAX_PENDING - 1);
        assert_eq!(credit.release(11), 0, "surcoût passé avant les octets mx");
        assert_eq!(credit.release(11), 2);
    }

    #[test]
    fn a_single_release_across_two_frames_renders_both() {
        let mut credit = Credit::default();
        credit.handed(2, 25);
        credit.handed(3, 25);
        assert_eq!(credit.release(55), 5);
    }

    #[test]
    fn bytes_the_link_never_saw_are_returned_at_the_next_release() {
        let mut credit = Credit::default();
        credit.refused(7);
        credit.refused(2);
        assert_eq!(credit.release(0), 9);
        assert_eq!(credit.release(0), 0);
    }

    #[test]
    fn an_excess_from_the_inner_link_is_dropped() {
        let mut credit = Credit::default();
        credit.handed(10, 25);
        assert_eq!(credit.release(1_000), 10);
        credit.handed(10, 25);
        assert_eq!(credit.release(34), 9);
    }

    #[test]
    fn what_was_handed_over_before_a_forget_is_written_off_as_it_drains() {
        let mut credit = Credit::default();
        credit.handed(100, 25);
        credit.forget();
        credit.handed(10, 25);
        assert_eq!(credit.release(125), 0, "octets d'avant rendus");
        assert_eq!(credit.release(25), 0);
        assert_eq!(credit.release(1_000), 10);
    }

    #[test]
    fn a_refusal_before_a_forget_is_not_rendered() {
        let mut credit = Credit::default();
        credit.refused(7);
        credit.forget();
        assert_eq!(credit.release(0), 0);
        credit.refused(2);
        assert_eq!(credit.release(0), 2);
    }

    #[test]
    fn a_second_forget_adds_what_was_handed_over_in_between() {
        let mut credit = Credit::default();
        credit.handed(100, 25);
        credit.forget();
        credit.handed(50, 25);
        credit.forget();
        credit.handed(3, 25);
        assert_eq!(credit.release(225), 0);
        assert_eq!(credit.release(1_000), 3);
    }

    #[test]
    fn a_forget_saturates() {
        let mut credit = Credit::default();
        credit.handed(usize::MAX, 2);
        credit.forget();
        credit.handed(2, 0);
        assert_eq!(credit.release(usize::MAX), 0);
        assert_eq!(credit.release(2), 2);
    }

    #[test]
    fn totals_saturate() {
        let mut credit = Credit::default();
        credit.handed(usize::MAX, usize::MAX);
        credit.handed(2, 2);
        credit.refused(usize::MAX);
        credit.refused(2);
        assert_eq!(credit.release(0), usize::MAX);
        assert_eq!(credit.release(usize::MAX), 0);
        assert_eq!(credit.release(usize::MAX), usize::MAX);
    }

    proptest! {
        #[test]
        fn once_drained_the_total_rendered_is_the_total_handed_over(
            steps in prop::collection::vec((0usize..2_000, any::<bool>(), 0usize..3_000), 0..64),
        ) {
            let mut credit = Credit::default();
            let (mut mx, mut wire, mut released, mut rendered, mut refused) = (0, 0, 0, 0, 0);
            let mut outputs = Vec::new();
            for (len, inner_takes_it, inner) in steps {
                if inner_takes_it {
                    credit.handed(len, 25);
                    wire += len + 25;
                } else {
                    credit.refused(len);
                    refused += len;
                }
                mx += len;
                let inner = inner.min(wire - released);
                released += inner;
                outputs.push(credit.release(inner));
                rendered = outputs.iter().sum::<usize>();
                prop_assert!(rendered <= released + refused);
                prop_assert!(rendered <= mx);
            }
            rendered += credit.release(wire - released);
            prop_assert_eq!(rendered, mx);
        }

        #[test]
        fn the_queue_renders_what_a_byte_per_byte_model_renders(
            steps in prop::collection::vec(
                (0u8..4, 0usize..40, 0usize..30, 0usize..120),
                0..200,
            ),
        ) {
            let mut credit = Credit::default();
            // Par octet : 0, rien à rendre ; sinon un octet mx de cette trame.
            let mut wire = VecDeque::new();
            let (mut refused, mut frame) = (0, 0);
            for (step, len, overhead, inner) in steps {
                match step {
                    0 => {
                        credit.handed(len, overhead);
                        frame += 1;
                        wire.extend(core::iter::repeat_n(0, overhead));
                        wire.extend(core::iter::repeat_n(frame, len));
                    }
                    1 => {
                        credit.refused(len);
                        refused += len;
                    }
                    2 => {
                        credit.forget();
                        wire.iter_mut().for_each(|byte| *byte = 0);
                        refused = 0;
                    }
                    _ => {
                        let drained = wire.len().min(inner);
                        let written = wire.drain(..drained).filter(|byte| *byte > 0).count();
                        prop_assert_eq!(credit.release(inner), written + refused);
                        refused = 0;
                    }
                }
                let (entries, bytes) = credit.pending();
                prop_assert_eq!(bytes, wire.len());
                let mut pending: Vec<_> = wire.iter().filter(|byte| **byte > 0).collect();
                pending.dedup();
                prop_assert!(entries <= pending.len() + 1, "{entries} {}", pending.len());
            }
        }
    }
}
