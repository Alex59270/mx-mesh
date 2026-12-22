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

/// Budget de trame à partir duquel un lien porte le nom complet par défaut : en deçà, l'identifiant
/// court d'un nom déjà connu est préféré.
pub(crate) const FULL_NAME_BUDGET: usize = 400;

/// Ce que le nœud peut dire du nom d'une entité à l'émission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShortName {
    /// L'identifiant court ne désigne pas ce nom dans le dictionnaire : seul le nom complet part.
    Unusable,
    /// L'identifiant court désignera ce nom, mais le voisin ne l'a pas forcément appris : il ne
    /// part que si le nom complet ne tient pas.
    Fallback,
    /// Le nom est déjà connu du dictionnaire : un lien étroit le porte en identifiant court.
    Known,
}

/// Corps encodé d'une opération pour un lien de budget `budget_bytes`, sans le type de trame.
///
/// Le nom complet est la forme par défaut ; l'identifiant court passe en premier sur un lien
/// étroit (budget sous [`FULL_NAME_BUDGET`]) pour un nom [`ShortName::Known`], et sert de repli
/// quand le nom complet ne tient pas. Refuse, avec la taille de la première forme essayée, si
/// aucune forme n'a une trame simple (type et corps) dans le budget.
pub(crate) fn encode_link_body(
    envelope: &Envelope,
    short: ShortName,
    budget_bytes: usize,
) -> Result<Vec<u8>, FrameError> {
    let (first, second) = match (short, budget_bytes < FULL_NAME_BUDGET) {
        (ShortName::Unusable, _) => (false, None),
        (ShortName::Known, true) => (true, Some(false)),
        (ShortName::Known | ShortName::Fallback, _) => (false, Some(true)),
    };
    let body = op_body(envelope, first);
    let Err(error) = check_tagged_len(body.len(), budget_bytes) else {
        return Ok(body);
    };
    if let Some(second) = second {
        let body = op_body(envelope, second);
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
    encode_link_body(envelope, ShortName::Fallback, budget_bytes).ok()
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
    fn a_known_name_goes_short_on_a_link_below_the_full_name_budget_and_full_from_it() {
        let envelope = obs_with_payload(100);
        let narrow =
            encode_link_body(&envelope, ShortName::Known, FULL_NAME_BUDGET - 1).expect("tient");
        let wide = encode_link_body(&envelope, ShortName::Known, FULL_NAME_BUDGET).expect("tient");
        assert!(is_short(&narrow));
        assert!(!is_short(&wide));
    }

    #[test]
    fn a_name_that_is_not_known_goes_full_when_it_fits() {
        let envelope = obs_with_payload(100);
        let (full_len, _) = frame_lens(&envelope);
        for short in [ShortName::Fallback, ShortName::Unusable] {
            for budget in [full_len, FULL_NAME_BUDGET - 1, 1_200] {
                let body = encode_link_body(&envelope, short, budget).expect("tient");
                assert!(!is_short(&body), "{short:?} sur {budget}");
            }
        }
    }

    #[test]
    fn the_short_id_is_the_fallback_when_the_full_name_exceeds_the_budget() {
        let envelope = obs_with_payload(100);
        let (full_len, short_len) = frame_lens(&envelope);
        assert!(short_len < full_len && full_len < FULL_NAME_BUDGET);
        for short in [ShortName::Fallback, ShortName::Known] {
            let body = encode_link_body(&envelope, short, full_len - 1).expect("tient");
            assert!(is_short(&body), "{short:?}");
            assert_eq!(body.len() + 1, short_len);
        }
        assert_eq!(
            encode_link_body(&envelope, ShortName::Unusable, full_len - 1),
            Err(FrameError::TooLarge {
                len: full_len,
                budget: full_len - 1
            })
        );
    }

    #[test]
    fn nothing_leaves_when_no_form_fits_and_the_error_names_the_first_form_tried() {
        let envelope = obs_with_payload(100);
        let (full_len, short_len) = frame_lens(&envelope);
        assert_eq!(
            encode_link_body(&envelope, ShortName::Fallback, short_len - 1),
            Err(FrameError::TooLarge {
                len: full_len,
                budget: short_len - 1
            })
        );
        assert_eq!(
            encode_link_body(&envelope, ShortName::Known, short_len - 1),
            Err(FrameError::TooLarge {
                len: short_len,
                budget: short_len - 1
            })
        );
        assert!(encode_link_body(&envelope, ShortName::Known, short_len).is_ok());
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
