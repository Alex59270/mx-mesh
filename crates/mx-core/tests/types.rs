//! Types du domaine, vus par l'API publique de `mx-core`.
//!
//! `EntityName` n'a pas encore de constructeur (issue #6) : ce qui demande une `Operation`
//! ou un `OpMeta` est vérifié à la compilation, par des fonctions jamais exécutées.

use mx_core::{Attestation, Envelope, OpId, OpMeta, Operation, PublicKey, Signature, VerifiedOp};

#[test]
fn authors_are_public_keys() {
    fn _of_operation(op: &Operation) -> PublicKey {
        op.author
    }
    fn _of_meta(meta: &OpMeta) -> PublicKey {
        meta.author
    }
    assert_eq!(PublicKey([7; 32]).0, [7; 32]);
}

#[test]
fn attestation_is_a_unit_signature_or_an_inclusion_proof() {
    let signature = Signature([3; 64]);
    let unit = Attestation::Unit(signature);
    let proof = Attestation::BatchProof {
        position: 2,
        batch_size: 5,
        siblings: vec![[4; 32]; 3],
        root_signature: signature,
    };
    assert_ne!(unit, proof);
}

#[test]
fn verified_op_carries_id_operation_and_attestation() {
    fn _build_and_read(id: OpId, op: Operation, attestation: Attestation) {
        let verified: VerifiedOp = VerifiedOp::assume_verified(id, op, attestation);
        let _: OpId = verified.id();
        let _: &Operation = verified.op();
        let _: &Attestation = verified.attestation();
    }
}

#[test]
fn envelope_has_the_three_forms() {
    // L'exhaustivité du `match` prouve qu'il n'y a que trois formes (D-040).
    fn _operations(envelope: &Envelope) -> Vec<&Operation> {
        match envelope {
            Envelope::Unit { op, signature: _ } => vec![op],
            Envelope::Batch {
                ops,
                root_signature: _,
            } => ops.iter().collect(),
            Envelope::BatchProof {
                op,
                position: _,
                batch_size: _,
                siblings: _,
                root_signature: _,
            } => vec![op],
        }
    }
}
