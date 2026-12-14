use mx_core::{EntityName, Envelope, Operation};
use mx_crypto::{
    compress, compress_proof, compress_proof_short, compress_short, name_short_id, NameDictionary,
};
use mx_ports::Frame;

use crate::frame::{
    encode_compressed_frame, encode_compressed_proof_frame, encode_envelope_frame, FrameError,
};

pub(crate) const RESERVED_CELL: &str = "_mx";

/// Vrai si le dictionnaire résout l'identifiant court de `entity` en ce nom précisément :
/// inconnu, en conflit ou pris par un autre nom, il faut envoyer le nom complet.
pub(crate) fn short_name_suffices(names: &NameDictionary, entity: &EntityName) -> bool {
    names.name_candidates(name_short_id(entity)) == [entity.clone()]
}

/// Trame d'une opération seule : forme 3 (forme 5 pour une preuve de lot), avec l'identifiant
/// court de nom ou le nom complet, sinon forme canonique (0 ou 2) quand l'opération n'a pas de
/// forme compressée. Une opération de registre part toujours en forme canonique : son auteur,
/// une clé d'administration, n'est pas enrôlé, donc pas résoluble par son empreinte.
pub(crate) fn encode_op_frame(
    envelope: &Envelope,
    short_name: bool,
    budget_bytes: usize,
) -> Result<Frame, FrameError> {
    if carries_registry_op(envelope) {
        return encode_envelope_frame(envelope, budget_bytes);
    }
    if matches!(envelope, Envelope::BatchProof { .. }) {
        let compressed = if short_name {
            compress_proof_short(envelope)
        } else {
            compress_proof(envelope)
        };
        return match compressed {
            Ok(proof) => encode_compressed_proof_frame(&proof, budget_bytes),
            Err(_) => encode_envelope_frame(envelope, budget_bytes),
        };
    }
    let compressed = if short_name {
        compress_short(envelope)
    } else {
        compress(envelope)
    };
    match compressed {
        Ok(unit) => encode_compressed_frame(&unit, budget_bytes),
        Err(_) => encode_envelope_frame(envelope, budget_bytes),
    }
}

fn carries_registry_op(envelope: &Envelope) -> bool {
    let reserved = |op: &Operation| op.id().cell() == RESERVED_CELL;
    match envelope {
        Envelope::Unit { op, .. } | Envelope::BatchProof { op, .. } => reserved(op),
        Envelope::Batch { ops, .. } => ops.iter().any(reserved),
    }
}

/// Trame qui répond à une demande de parents : le nom complet si la trame tient dans le
/// budget, sinon l'identifiant court ; `None` quand aucune forme ne tient.
pub(crate) fn encode_reply_frame(envelope: &Envelope, budget_bytes: usize) -> Option<Frame> {
    [false, true]
        .into_iter()
        .find_map(|short_name| encode_op_frame(envelope, short_name, budget_bytes).ok())
}

#[cfg(test)]
mod tests {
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
