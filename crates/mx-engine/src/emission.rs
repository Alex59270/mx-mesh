use alloc::vec::Vec;

use mx_core::Envelope;
use mx_crypto::{compress, compress_proof, compress_proof_short, compress_short};
#[cfg(test)]
use mx_ports::Frame;

#[cfg(test)]
use crate::frame::tagged;
use crate::frame::{check_tagged_len, FrameError};

fn op_body(envelope: &Envelope, short_name: bool) -> Vec<u8> {
    if matches!(envelope, Envelope::BatchProof { .. }) {
        let compressed = if short_name {
            compress_proof_short(envelope)
        } else {
            compress_proof(envelope)
        };
        return match compressed {
            Ok(proof) => proof.encode(),
            Err(_) => envelope.encode(),
        };
    }
    let compressed = if short_name {
        compress_short(envelope)
    } else {
        compress(envelope)
    };
    match compressed {
        Ok(unit) => unit.encode(),
        Err(_) => envelope.encode(),
    }
}

/// Corps encodé d'une opération, sans le type de trame ; refuse si la trame simple (type et
/// corps) dépasse `budget_bytes`.
pub(crate) fn encode_op_body(
    envelope: &Envelope,
    short_name: bool,
    budget_bytes: usize,
) -> Result<Vec<u8>, FrameError> {
    let body = op_body(envelope, short_name);
    check_tagged_len(body.len(), budget_bytes)?;
    Ok(body)
}

/// Trame d'une opération seule : forme 3 (forme 5 pour une preuve de lot), avec l'identifiant
/// court de nom ou le nom complet, sinon forme canonique (0 ou 2) quand l'opération n'a pas de
/// forme compressée.
#[cfg(test)]
pub(crate) fn encode_op_frame(
    envelope: &Envelope,
    short_name: bool,
    budget_bytes: usize,
) -> Result<Frame, FrameError> {
    let body = op_body(envelope, short_name);
    tagged(&body, budget_bytes)
}

/// Corps d'une réponse à une demande de parents : nom complet si la trame simple tient dans
/// le budget, sinon identifiant court ; `None` quand aucune forme ne tient.
pub(crate) fn encode_reply_body(envelope: &Envelope, budget_bytes: usize) -> Option<Vec<u8>> {
    [false, true].into_iter().find_map(|short_name| {
        let body = op_body(envelope, short_name);
        check_tagged_len(body.len(), budget_bytes)
            .ok()
            .map(|()| body)
    })
}

/// Corps d'une réponse qui porte le nom complet de l'entité ; `None` si la trame simple
/// dépasse le budget.
pub(crate) fn encode_named_reply_body(envelope: &Envelope, budget_bytes: usize) -> Option<Vec<u8>> {
    let body = op_body(envelope, false);
    check_tagged_len(body.len(), budget_bytes)
        .ok()
        .map(|()| body)
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use alloc::vec::Vec;

    use mx_core::{Hlc, OpId, Operation, Priority};
    use mx_crypto::{seal, Ed25519Signer};
    use mx_ports::Signer;

    use super::*;
    use crate::frame::{decode_frame, FrameBody};

    fn state_with_parents(parents: Vec<OpId>) -> Envelope {
        let signer = Ed25519Signer::from_seed([3; 32]);
        let op = Operation::new(
            "/t1/c42/state/track/7f3a".parse().expect("nom"),
            parents,
            Hlc::from_raw(1 << 16),
            signer.public_key(),
            Priority::Routine,
            vec![1],
        )
        .expect("deux parents");
        seal(&op, &signer).expect("auteur du signataire")
    }

    fn colliding_parents() -> Vec<OpId> {
        let mut second = [1; 32];
        second[31] = 2;
        vec![OpId([1; 32]), OpId(second)]
    }

    #[test]
    fn two_parents_sharing_a_prefix_have_no_form_3_and_leave_in_form_0() {
        let envelope = state_with_parents(colliding_parents());
        for short in [false, true] {
            let frame = encode_op_frame(&envelope, short, 400).expect("tient");
            assert_eq!(
                decode_frame(&frame),
                Ok(FrameBody::Envelope(envelope.clone())),
                "nom court : {short}"
            );
        }
    }

    #[test]
    fn distinct_prefixes_leave_in_form_3_with_the_requested_name() {
        let envelope = state_with_parents(vec![OpId([1; 32]), OpId([2; 32])]);
        let kinds: Vec<bool> = [false, true]
            .into_iter()
            .map(|short| {
                let frame = encode_op_frame(&envelope, short, 400).expect("tient");
                let Ok(FrameBody::CompressedUnit(unit)) = decode_frame(&frame) else {
                    panic!("forme 3 attendue");
                };
                matches!(unit.name(), mx_core::NameRef::Short(_))
            })
            .collect();
        assert_eq!(kinds, [false, true]);
    }
}
