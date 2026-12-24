//! Répartition des octets d'une trame émise entre les catégories de `mx-metrics`, lue sur la
//! trame elle-même : le moteur ne voit pas comment l'ordonnanceur (un port) compose ses
//! trames composites.

use mx_core::{DataClass, Envelope, NameRef, WireEnvelope};
use mx_crypto::{BatchResolveError, OpenError, ResolveError, WireOpenError, WireOpened};
use mx_metrics::{Category, Split};
use mx_ports::Frame;
use mx_registry::RESERVED_CELL;
use mx_sched::{
    TYPE_COMPOSITE, TYPE_CUSTODY_ACK, TYPE_ENVELOPE, TYPE_NAME_HINT, TYPE_PARENTS_REQUEST,
    TYPE_REGISTRY_FINGERPRINT, TYPE_SYNC,
};

use crate::names::NameTable;

/// Appels à `verify_strict` que l'ouverture d'une enveloppe a faits. Une forme en lot ou en
/// preuve en fait un (sur la racine) ; une forme non résolue, un plafond de résolution dépassé,
/// une clé refusée ou une forme refusée avant la signature n'en font aucun.
///
/// Une forme compressée dont plusieurs candidats (auteur, nom, parents) sont à essayer peut en
/// faire davantage : `mx-crypto` n'expose pas ce nombre, le moteur compte un appel.
pub(crate) fn verify_calls(opened: &WireOpened) -> u64 {
    let signature_checked = match opened {
        WireOpened::Verified(_) => true,
        WireOpened::Unresolved(_) => false,
        WireOpened::Refused(WireOpenError::Canonical(error)) => {
            matches!(error, OpenError::InvalidSignature)
        }
        WireOpened::Refused(WireOpenError::Compressed(error)) => {
            matches!(error, ResolveError::InvalidSignature)
        }
        WireOpened::Refused(WireOpenError::CompressedBatch(error)) => {
            matches!(error, BatchResolveError::InvalidSignature)
        }
        WireOpened::Refused(_) => false,
    };
    u64::from(signature_checked)
}

/// Octets de `frame` par catégorie : le corps de chaque élément à sa catégorie, le reste
/// (étiquettes et longueurs) en encadrement. Une trame illisible n'est pas perdue : son reste
/// va à [`Category::Unclassified`], de sorte que la somme vaut toujours la taille de la trame.
pub(crate) fn split_frame(frame: &Frame, names: &NameTable) -> Split {
    let mut split = Split::new(frame.bytes.len());
    match frame.bytes.split_first() {
        Some((&TYPE_COMPOSITE, mut rest)) => {
            while let Some((&tag, after_tag)) = rest.split_first() {
                let Some((len_bytes, after_len)) = after_tag.split_at_checked(2) else {
                    break;
                };
                let len = len_bytes.iter().fold(0usize, |len, byte| {
                    len.saturating_mul(256).saturating_add(usize::from(*byte))
                });
                let Some((item, remaining)) = after_len.split_at_checked(len) else {
                    break;
                };
                split.assign(category_of(tag, item, names), item.len());
                rest = remaining;
            }
            let accounted = frame.bytes.len().saturating_sub(rest.len());
            if accounted < frame.bytes.len() {
                split.assign(Category::Unclassified, rest.len());
            }
        }
        Some((&tag, body)) => split.assign(category_of(tag, body, names), body.len()),
        None => {}
    }
    split
}

fn category_of(tag: u8, body: &[u8], names: &NameTable) -> Category {
    match tag {
        TYPE_ENVELOPE => envelope_category(body, names),
        TYPE_PARENTS_REQUEST => Category::ParentsRequest,
        TYPE_CUSTODY_ACK => Category::CustodyAck,
        TYPE_NAME_HINT => Category::NameHint,
        TYPE_REGISTRY_FINGERPRINT => Category::RegistryFingerprint,
        TYPE_SYNC => Category::Sync,
        _ => Category::Unclassified,
    }
}

/// Catégorie d'une enveloppe : `_mx` d'après le nom, sinon sa classe. Un identifiant court que
/// la table locale ne résout pas ne dit pas si le nom est sous `_mx` : la classe seule décide.
fn envelope_category(body: &[u8], names: &NameTable) -> Category {
    let by_class = |class| match class {
        DataClass::Obs => Category::Obs,
        DataClass::State => Category::State,
        _ => Category::Unclassified,
    };
    let by_name = |name: &mx_core::EntityName| {
        if name.cell() == RESERVED_CELL {
            Category::Mx
        } else {
            by_class(name.class())
        }
    };
    let compressed = |name: &NameRef, class| match name {
        NameRef::Full(name) => by_name(name),
        NameRef::Short(short) => names
            .name_candidates(*short)
            .first()
            .map_or_else(|| by_class(class), by_name),
    };
    match WireEnvelope::decode(body) {
        Ok(WireEnvelope::Canonical(
            Envelope::Unit { op, .. } | Envelope::BatchProof { op, .. },
        )) => by_name(op.id()),
        Ok(WireEnvelope::Canonical(Envelope::Batch { ops, .. })) => ops
            .first()
            .map_or(Category::Unclassified, |op| by_name(op.id())),
        Ok(WireEnvelope::CompressedUnit(unit)) => compressed(unit.name(), unit.class()),
        Ok(WireEnvelope::CompressedProof(proof)) => {
            compressed(proof.entry().name(), proof.entry().class())
        }
        _ => Category::Unclassified,
    }
}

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
        let prefix = "c42/obs".parse().expect("préfixe");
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
            (
                Category::Obs,
                op_item("/t1/c42/obs/track/7f3a", payload_len),
            ),
            (
                Category::State,
                op_item("/t1/c42/state/track/7f3a", payload_len),
            ),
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
                traffic.record_sent(mx_metrics::LinkKey(0), frame.bytes.len(), &split);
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
