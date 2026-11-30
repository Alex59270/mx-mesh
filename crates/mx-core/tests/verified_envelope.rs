//! Réencodage d'une `VerifiedOp` en enveloppe selon son attestation.

use mx_core::{
    Attestation, Envelope, Hlc, OpId, Operation, Priority, PublicKey, Signature, VerifiedOp,
};

fn operation() -> Operation {
    Operation::new(
        "/t1/c42/obs/track/0000".parse().expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw(1_767_225_600_000 << 16),
        PublicKey([7; 32]),
        Priority::Routine,
        vec![1, 2, 3],
    )
    .expect("obs sans parent")
}

#[test]
fn a_unit_attested_operation_becomes_a_form_0_envelope() {
    let verified = VerifiedOp::assume_verified(
        OpId([1; 32]),
        operation(),
        Attestation::Unit(Signature([9; 64])),
    );
    assert_eq!(
        verified.to_envelope(),
        Envelope::Unit {
            op: operation(),
            signature: Signature([9; 64]),
        }
    );
}

#[test]
fn a_proof_attested_operation_becomes_a_form_2_envelope_with_the_same_proof() {
    let attestation = Attestation::BatchProof {
        position: 2,
        batch_size: 3,
        siblings: vec![[4; 32]],
        root_signature: Signature([5; 64]),
    };
    let verified = VerifiedOp::assume_verified(OpId([1; 32]), operation(), attestation);
    let envelope = verified.to_envelope();
    assert_eq!(
        envelope,
        Envelope::BatchProof {
            op: operation(),
            position: 2,
            batch_size: 3,
            siblings: vec![[4; 32]],
            root_signature: Signature([5; 64]),
        }
    );
    assert_eq!(Envelope::decode(&envelope.encode()), Ok(envelope));
}
