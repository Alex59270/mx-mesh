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

/// Ce que l'identifiant court d'un nom permet d'émettre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShortNameUse {
    /// L'identifiant court désigne ce nom dans le dictionnaire, ou sera libre dès qu'il sera appris.
    Usable,
    /// L'identifiant court est pris par un autre nom ou en conflit : seul le nom complet part.
    Unusable,
}

/// Corps encodé d'une opération pour un lien de budget `budget_bytes`, sans le type de trame.
///
/// Le nom complet part dès que sa trame simple (type et corps) tient dans le budget ; sinon
/// l'identifiant court, s'il est utilisable. Refuse, avec la taille du nom complet, si aucune forme
/// ne tient.
pub(crate) fn encode_link_body(
    envelope: &Envelope,
    short: ShortNameUse,
    budget_bytes: usize,
) -> Result<Vec<u8>, FrameError> {
    let body = op_body(envelope, false);
    let Err(error) = check_tagged_len(body.len(), budget_bytes) else {
        return Ok(body);
    };
    if short == ShortNameUse::Usable {
        let body = op_body(envelope, true);
        if check_tagged_len(body.len(), budget_bytes).is_ok() {
            return Ok(body);
        }
    }
    Err(error)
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
    encode_link_body(envelope, ShortNameUse::Usable, budget_bytes).ok()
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

    fn obs_with_payload(len: usize) -> Envelope {
        let signer = Ed25519Signer::from_seed([3; 32]);
        let op = Operation::new(
            "/t1/c42/obs/track/7f3a".parse().expect("nom"),
            Vec::new(),
            Hlc::from_raw(1 << 16),
            signer.public_key(),
            Priority::Routine,
            vec![1; len],
        )
        .expect("obs sans parent");
        seal(&op, &signer).expect("auteur du signataire")
    }

    fn name_of(body: &[u8]) -> mx_core::NameRef {
        let Ok(FrameBody::CompressedUnit(unit)) =
            decode_frame(&tagged(body, usize::MAX).expect("trame"))
        else {
            panic!("forme 3 attendue");
        };
        unit.name().clone()
    }

    fn is_short(body: &[u8]) -> bool {
        matches!(name_of(body), mx_core::NameRef::Short(_))
    }

    fn frame_lens(envelope: &Envelope) -> (usize, usize) {
        (
            op_body(envelope, false).len() + 1,
            op_body(envelope, true).len() + 1,
        )
    }

    #[test]
    fn a_full_name_that_fits_is_sent_in_full_whatever_the_link_and_the_dictionary() {
        let envelope = obs_with_payload(100);
        let (full_len, _) = frame_lens(&envelope);
        for short in [ShortNameUse::Usable, ShortNameUse::Unusable] {
            for budget in [full_len, 399, 400, 1_200] {
                let body = encode_link_body(&envelope, short, budget).expect("tient");
                assert!(!is_short(&body), "{short:?} sur {budget}");
            }
        }
    }

    #[test]
    fn the_short_id_is_the_fallback_when_the_full_name_exceeds_the_budget() {
        let envelope = obs_with_payload(100);
        let (full_len, short_len) = frame_lens(&envelope);
        assert!(short_len < full_len);
        let body = encode_link_body(&envelope, ShortNameUse::Usable, full_len - 1).expect("tient");
        assert!(is_short(&body));
        assert_eq!(body.len() + 1, short_len);
        assert_eq!(
            encode_link_body(&envelope, ShortNameUse::Unusable, full_len - 1),
            Err(FrameError::TooLarge {
                len: full_len,
                budget: full_len - 1
            })
        );
    }

    #[test]
    fn nothing_leaves_when_no_form_fits_and_the_error_names_the_full_name() {
        let envelope = obs_with_payload(100);
        let (full_len, short_len) = frame_lens(&envelope);
        assert_eq!(
            encode_link_body(&envelope, ShortNameUse::Usable, short_len - 1),
            Err(FrameError::TooLarge {
                len: full_len,
                budget: short_len - 1
            })
        );
        assert!(encode_link_body(&envelope, ShortNameUse::Usable, short_len).is_ok());
    }

    #[test]
    fn a_reply_body_prefers_the_full_name_then_the_short_id_then_nothing() {
        let envelope = obs_with_payload(100);
        let (full_len, short_len) = frame_lens(&envelope);
        assert!(!is_short(
            &encode_reply_body(&envelope, full_len).expect("tient")
        ));
        assert!(is_short(
            &encode_reply_body(&envelope, full_len - 1).expect("tient")
        ));
        assert_eq!(encode_reply_body(&envelope, short_len - 1), None);
    }
}
