//! Octets rendus par le lien interne, convertis en octets de trames mx.

#[derive(Debug, Default)]
pub(crate) struct Credit {
    overhead: usize,
    payload: usize,
    refused: usize,
}

impl Credit {
    /// Une trame de `len` octets mx a été remise au lien interne, quelle que soit sa réponse.
    pub(crate) fn handed(&mut self, len: usize, overhead: usize) {
        self.overhead = self.overhead.saturating_add(overhead);
        self.payload = self.payload.saturating_add(len);
    }

    /// Le crédit du moteur repart au maximum : les octets mx remis ou refusés jusqu'ici ne lui
    /// seront plus rendus.
    pub(crate) fn forget(&mut self) {
        let due = core::mem::take(&mut self.payload);
        self.overhead = self.overhead.saturating_add(due);
        self.refused = 0;
    }

    /// Une trame de `len` octets mx a été refusée avant le lien interne.
    pub(crate) fn refused(&mut self, len: usize) {
        self.refused = self.refused.saturating_add(len);
    }

    /// Les surcoûts en attente sont soldés avant tout octet mx : le total rendu ne dépasse
    /// jamais ce que le lien interne a écoulé, augmenté des trames qu'il n'a pas vues.
    pub(crate) fn release(&mut self, inner: usize) -> usize {
        let paid = inner.min(self.overhead);
        self.overhead = self.overhead.saturating_sub(paid);
        let written = inner.saturating_sub(paid).min(self.payload);
        self.payload = self.payload.saturating_sub(written);
        written.saturating_add(core::mem::take(&mut self.refused))
    }
}

#[cfg(test)]
mod tests {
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
    }
}
