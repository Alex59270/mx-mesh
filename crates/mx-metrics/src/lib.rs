//! Compteurs d'un nœud et instantané lu par l'hôte (D-057, D-152), sans horloge ni export.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sent_frame_is_counted_on_its_link_and_on_the_node() {
        let mut metrics = Metrics::default();
        metrics.open_link(7);
        let mut split = Split::new(10);
        split.assign(Category::Obs, 6);
        metrics.record_sent(7, 10, &split);
        let snapshot = metrics.snapshot(Levels::default());
        assert_eq!(snapshot.energy().bytes_tx, 10);
        assert_eq!(snapshot.energy().frames_tx, 1);
        assert_eq!(snapshot.node().bytes(Category::Obs), 6);
        assert_eq!(snapshot.node().bytes(Category::Framing), 4);
        assert_eq!(snapshot.node().items(Category::Obs), 1);
        let link = snapshot.link(7).expect("lien ouvert");
        assert_eq!((link.frames(), link.bytes(Category::Obs)), (1, 6));
    }

    #[test]
    fn closing_a_link_forgets_it_but_keeps_the_node_totals() {
        let mut metrics = Metrics::default();
        metrics.open_link(1);
        metrics.record_sent(1, 5, &Split::new(5));
        metrics.close_link(1);
        let snapshot = metrics.snapshot(Levels::default());
        assert!(snapshot.link(1).is_none());
        assert_eq!(snapshot.energy().bytes_tx, 5);
    }

    #[test]
    fn a_frame_on_an_unopened_link_counts_for_the_node_only() {
        let mut metrics = Metrics::default();
        metrics.record_sent(99, 5, &Split::new(5));
        let snapshot = metrics.snapshot(Levels::default());
        assert!(snapshot.link(99).is_none());
        assert_eq!(snapshot.links().len(), 0);
        assert_eq!(snapshot.energy().frames_tx, 1);
    }

    #[test]
    fn counters_saturate_instead_of_wrapping() {
        let mut metrics = Metrics::default();
        metrics.record_sent(1, usize::MAX, &Split::new(usize::MAX));
        metrics.record_sent(1, usize::MAX, &Split::new(usize::MAX));
        metrics.record_verifies(u64::MAX);
        metrics.record_verifies(1);
        metrics.record_signs(u64::MAX);
        metrics.record_signs(1);
        let snapshot = metrics.snapshot(Levels::default());
        assert_eq!(snapshot.energy().verify_strict, u64::MAX);
        assert_eq!(snapshot.energy().ed25519_signs, u64::MAX);
        assert!(snapshot.energy().bytes_tx >= u64::from(u32::MAX));
    }

    #[test]
    fn rejections_are_counted_by_closed_reason() {
        let mut metrics = Metrics::default();
        metrics.record_rejection(RejectReason::Signature);
        metrics.record_rejection(RejectReason::Signature);
        metrics.record_rejection(RejectReason::Frame);
        let snapshot = metrics.snapshot(Levels::default());
        assert_eq!(snapshot.rejected(RejectReason::Signature), 2);
        assert_eq!(snapshot.rejected(RejectReason::Frame), 1);
        assert_eq!(snapshot.rejected(RejectReason::Clock), 0);
    }

    #[test]
    fn retransmissions_are_split_between_custody_and_parents() {
        let mut metrics = Metrics::default();
        metrics.record_custody_retransmits(3);
        metrics.record_parent_retries(2);
        let snapshot = metrics.snapshot(Levels::default());
        assert_eq!(snapshot.custody_retransmits(), 3);
        assert_eq!(snapshot.parent_retries(), 2);
    }

    use proptest::prelude::*;

    proptest! {
        #[test]
        fn the_categories_of_a_split_always_sum_to_the_frame_length(
            len in 0usize..5_000,
            parts in proptest::collection::vec((0usize..10, 0usize..2_000), 0..12),
        ) {
            let mut split = Split::new(len);
            for (category, bytes) in parts {
                split.assign(Category::ALL[category], bytes);
            }
            let mut metrics = Metrics::default();
            metrics.open_link(1);
            metrics.record_sent(1, len, &split);
            let snapshot = metrics.snapshot(Levels::default());
            let sum: u64 = Category::ALL.iter().map(|c| snapshot.node().bytes(*c)).sum();
            prop_assert_eq!(sum, snapshot.energy().bytes_tx);
            let link = snapshot.link(1).expect("ouvert");
            let link_sum: u64 = Category::ALL.iter().map(|c| link.bytes(*c)).sum();
            prop_assert_eq!(link_sum, snapshot.energy().bytes_tx);
        }
    }
}
