#[cfg(test)]
mod tests {
    use alloc::vec;
    use alloc::vec::Vec;
    use core::num::NonZeroUsize;

    use mx_core::{Hlc, Millis, Operation, ParentPrefix, Priority, PublicKey};
    use mx_crypto::{compress, name_short_id, seal, sign_custody_ack, Ed25519Signer};
    use mx_metrics::Category;
    use mx_ports::{Outgoing, Scheduler, Signer};
    use mx_sched::{LinkScheduler, RoutineReserve};
    use proptest::prelude::*;

    use super::split_frame;
    use crate::frame::{
        encode_name_hint_body, encode_parents_request_body, NameHint, ParentsRequest,
    };
    use crate::names::NameTable;

    fn op_item(entity: &str, payload_len: usize) -> Outgoing {
        let signer = Ed25519Signer::from_seed([3; 32]);
        let op = Operation::new(
            entity.parse().expect("nom"),
            Vec::new(),
            Hlc::from_raw(1 << 16),
            signer.public_key(),
            Priority::Routine,
            vec![7; payload_len],
        )
        .expect("sans parent");
        let envelope = seal(&op, &signer).expect("auteur du signataire");
        let bytes = compress(&envelope).expect("compressible").encode();
        let meta = mx_core::OpMeta {
            id: mx_crypto::op_id(&op),
            entity: op.id().clone(),
            class: op.class(),
            priority: Priority::Routine,
            hlc: op.hlc(),
            author: op.author(),
            encoded_len: bytes.len(),
        };
        Outgoing::Operation { meta, bytes }
    }

    fn mx_entity() -> alloc::string::String {
        let prefix = "/t1/c42/obs".parse().expect("préfixe");
        let (entity, _) =
            mx_registry::acl_grant("t1", &PublicKey([5; 32]), &prefix).expect("octroi");
        entity.as_str().into()
    }

    fn items(mask: u8, payload_len: usize) -> Vec<(Category, Outgoing)> {
        let signer = Ed25519Signer::from_seed([3; 32]);
        let name: mx_core::EntityName = "/t1/c42/obs/track/7f3a".parse().expect("nom");
        let request =
            ParentsRequest::new(vec![ParentPrefix([2; 16])], Vec::new()).expect("une référence");
        let hint = NameHint::new(name_short_id(&name), name).expect("cohérent");
        let all = vec![
            (Category::Obs, op_item("/t1/c42/obs/track/7f3a", payload_len)),
            (Category::State, op_item("/t1/c42/state/track/7f3a", payload_len)),
            (Category::Mx, op_item(&mx_entity(), payload_len)),
            (
                Category::CustodyAck,
                Outgoing::CustodyAck {
                    priority: Priority::Immediate,
                    bytes: sign_custody_ack(Hlc::from_raw(9), vec![ParentPrefix([1; 16])], &signer)
                        .expect("accusé")
                        .encode(),
                },
            ),
            (
                Category::ParentsRequest,
                Outgoing::ParentRequest {
                    priority: Priority::Routine,
                    bytes: encode_parents_request_body(&request, 1_000).expect("tient"),
                },
            ),
            (
                Category::NameHint,
                Outgoing::NameHint {
                    priority: Priority::Routine,
                    bytes: encode_name_hint_body(&hint, 1_000).expect("tient"),
                },
            ),
            (
                Category::Sync,
                Outgoing::Sync {
                    priority: Priority::Routine,
                    bytes: vec![1, 2, 3, 4, 5],
                },
            ),
        ];
        all.into_iter()
            .enumerate()
            .filter(|(index, _)| mask & (1 << index) != 0)
            .map(|(_, item)| item)
            .collect()
    }

    fn body_len(item: &Outgoing) -> usize {
        item.encoded_len()
    }

    proptest! {
        #[test]
        fn each_item_of_a_frame_counts_for_its_category_and_the_sum_is_the_frame(
            mask in 1u8..128,
            payload_len in 0usize..40,
        ) {
            let names = NameTable::new(NonZeroUsize::MIN, Millis(1));
            let items = items(mask, payload_len);
            let mut scheduler = LinkScheduler::new(RoutineReserve::DEFAULT);
            for (_, item) in &items {
                scheduler.enqueue(item.clone());
            }
            let mut frames = 0;
            while let Some(frame) = scheduler.next_frame(4_000) {
                frames += 1;
                let split = split_frame(&frame, &names);
                let mut traffic = mx_metrics::Metrics::default();
                traffic.record_sent(0, frame.bytes.len(), &split);
                let snapshot = traffic.snapshot(mx_metrics::Levels::default());
                let sum: u64 = Category::ALL.iter().map(|c| snapshot.node().bytes(*c)).sum();
                prop_assert_eq!(sum, frame.bytes.len() as u64);
                for (category, item) in &items {
                    prop_assert_eq!(snapshot.node().bytes(*category), body_len(item) as u64);
                    prop_assert_eq!(snapshot.node().items(*category), 1);
                }
                prop_assert_eq!(snapshot.node().bytes(Category::Unclassified), 0);
            }
            prop_assert_eq!(frames, 1);
        }
    }
}
