//! Vérification pure d'une preuve d'équivoque, sans DAG ni `Store`.

use mx_core::{
    Attestation, DataClass, EquivocationError, EquivocationProof, Hlc, OpId, Operation, Priority,
    PublicKey, Signature,
};
use mx_crypto::{
    op_id, open, open_proof, seal, seal_batch_proof, verify_equivocation, Ed25519Signer,
    EquivocationVerifyError, VerifyEquivocation,
};
use mx_ports::Signer;
use proptest::prelude::*;

const STATE: &str = "/t1/c42/state/track/7f3a";
const OTHER_STATE: &str = "/t1/c42/state/track/9999";

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

fn state_on(entity: &str, author: PublicKey, hlc: u64, parents: Vec<OpId>) -> Operation {
    state_payload(entity, author, hlc, parents, 1)
}

fn state_payload(
    entity: &str,
    author: PublicKey,
    hlc: u64,
    parents: Vec<OpId>,
    payload: u8,
) -> Operation {
    Operation::new(
        entity.parse().expect("nom conforme"),
        parents,
        Hlc::from_raw(hlc),
        author,
        Priority::Routine,
        vec![payload],
    )
    .expect("state valide")
}

fn unit_attestation(op: &Operation, key: &Ed25519Signer) -> Attestation {
    open(seal(op, key).expect("auteur du signataire"))
        .expect("signature valide")
        .attestation()
        .clone()
}

fn batch_attestation(ops: &[Operation], position: u32, key: &Ed25519Signer) -> Attestation {
    open_proof(seal_batch_proof(ops, position, key).expect("lot"))
        .expect("preuve valide")
        .attestation()
        .clone()
}

fn proof_of(
    op_a: &Operation,
    att_a: Attestation,
    op_b: &Operation,
    att_b: Attestation,
) -> EquivocationProof {
    if op_id(op_a) < op_id(op_b) {
        EquivocationProof::new(op_a.clone(), att_a, op_b.clone(), att_b)
    } else {
        EquivocationProof::new(op_b.clone(), att_b, op_a.clone(), att_a)
    }
}

#[test]
fn a_valid_proof_verifies_for_both_attestation_forms_and_parent_shapes() {
    let alice = signer(1);
    let author = alice.public_key();

    let a1 = state_payload(STATE, author, 1, Vec::new(), 1);
    let a2 = state_payload(STATE, author, 2, Vec::new(), 2);
    let root_proof = proof_of(
        &a1,
        unit_attestation(&a1, &alice),
        &a2,
        unit_attestation(&a2, &alice),
    );
    assert_eq!(root_proof.verify(), Ok(()));
    assert_eq!(verify_equivocation(&root_proof), Ok(()));

    let parent = OpId([0x55; 32]);
    let b1 = state_payload(STATE, author, 3, vec![parent], 1);
    let b2 = state_payload(STATE, author, 4, vec![parent], 2);
    let shared_proof = proof_of(
        &b1,
        unit_attestation(&b1, &alice),
        &b2,
        unit_attestation(&b2, &alice),
    );
    assert_eq!(shared_proof.verify(), Ok(()));

    let roots = vec![a1.clone(), a2.clone()];
    let batch_proof = proof_of(
        &a1,
        batch_attestation(&roots, 0, &alice),
        &a2,
        batch_attestation(&roots, 1, &alice),
    );
    assert_eq!(batch_proof.verify(), Ok(()));

    let shared = vec![b1.clone(), b2.clone()];
    let mixed = proof_of(
        &b1,
        unit_attestation(&b1, &alice),
        &b2,
        batch_attestation(&shared, 1, &alice),
    );
    assert_eq!(mixed.verify(), Ok(()));
}

#[test]
fn identical_operations_are_rejected() {
    let alice = signer(1);
    let op = state_on(STATE, alice.public_key(), 1, Vec::new());
    let attestation = unit_attestation(&op, &alice);
    let proof = EquivocationProof::new(op.clone(), attestation.clone(), op, attestation);
    assert_eq!(
        proof.verify(),
        Err(EquivocationVerifyError::Proof(
            EquivocationError::IdenticalOps
        ))
    );
}

#[test]
fn different_authors_are_rejected() {
    let alice = signer(1);
    let bob = signer(2);
    let a = state_on(STATE, alice.public_key(), 1, Vec::new());
    let b = state_on(STATE, bob.public_key(), 2, Vec::new());
    let proof = proof_of(
        &a,
        unit_attestation(&a, &alice),
        &b,
        unit_attestation(&b, &bob),
    );
    assert!(matches!(
        proof.verify(),
        Err(EquivocationVerifyError::Proof(
            EquivocationError::AuthorMismatch { .. }
        ))
    ));
}

#[test]
fn different_entities_are_rejected() {
    let alice = signer(1);
    let author = alice.public_key();
    let a = state_on(STATE, author, 1, Vec::new());
    let b = state_on(OTHER_STATE, author, 2, Vec::new());
    let proof = proof_of(
        &a,
        unit_attestation(&a, &alice),
        &b,
        unit_attestation(&b, &alice),
    );
    assert!(matches!(
        proof.verify(),
        Err(EquivocationVerifyError::Proof(
            EquivocationError::EntityMismatch { .. }
        ))
    ));
}

#[test]
fn a_class_other_than_state_is_rejected() {
    let alice = signer(1);
    let author = alice.public_key();
    for (entity, class) in [
        ("/t1/c42/obs/track/7f3a", DataClass::Obs),
        ("/t1/c42/order/track/7f3a", DataClass::Order),
    ] {
        let a = state_on(entity, author, 1, Vec::new());
        let b = state_payload(entity, author, 2, Vec::new(), 2);
        let proof = proof_of(
            &a,
            unit_attestation(&a, &alice),
            &b,
            unit_attestation(&b, &alice),
        );
        assert_eq!(
            proof.verify(),
            Err(EquivocationVerifyError::Proof(
                EquivocationError::UnsupportedClass(class)
            )),
            "{entity}"
        );
    }
}

#[test]
fn the_reserved_cell_is_rejected() {
    let alice = signer(1);
    let author = alice.public_key();
    let entity = "/t1/_mx/state/reg/abcd";
    let a = state_on(entity, author, 1, Vec::new());
    let b = state_payload(entity, author, 2, Vec::new(), 2);
    let proof = proof_of(
        &a,
        unit_attestation(&a, &alice),
        &b,
        unit_attestation(&b, &alice),
    );
    assert_eq!(
        proof.verify(),
        Err(EquivocationVerifyError::Proof(
            EquivocationError::ReservedCell
        ))
    );
}

#[test]
fn a_missing_shared_parent_is_rejected() {
    let alice = signer(1);
    let author = alice.public_key();
    let root = state_on(STATE, author, 1, Vec::new());
    let child = state_payload(STATE, author, 2, vec![OpId([0x77; 32])], 2);
    let one_sided = proof_of(
        &root,
        unit_attestation(&root, &alice),
        &child,
        unit_attestation(&child, &alice),
    );
    assert_eq!(
        one_sided.verify(),
        Err(EquivocationVerifyError::Proof(
            EquivocationError::NoSharedParent
        ))
    );
    let left = state_payload(STATE, author, 3, vec![OpId([0x66; 32])], 3);
    let right = state_payload(STATE, author, 4, vec![OpId([0x77; 32])], 4);
    let disjoint = proof_of(
        &left,
        unit_attestation(&left, &alice),
        &right,
        unit_attestation(&right, &alice),
    );
    assert_eq!(
        disjoint.verify(),
        Err(EquivocationVerifyError::Proof(
            EquivocationError::NoSharedParent
        ))
    );
}

#[test]
fn a_non_canonical_order_is_rejected() {
    let alice = signer(1);
    let author = alice.public_key();
    let a = state_payload(STATE, author, 1, Vec::new(), 1);
    let b = state_payload(STATE, author, 2, Vec::new(), 2);
    let ordered = proof_of(
        &a,
        unit_attestation(&a, &alice),
        &b,
        unit_attestation(&b, &alice),
    );
    assert_eq!(ordered.verify(), Ok(()));
    let swapped = EquivocationProof::new(
        ordered.op_b().clone(),
        ordered.attestation_b().clone(),
        ordered.op_a().clone(),
        ordered.attestation_a().clone(),
    );
    assert!(matches!(
        swapped.verify(),
        Err(EquivocationVerifyError::Proof(
            EquivocationError::NotCanonicalOrder { .. }
        ))
    ));
}

fn tampered_unit(attestation: &Attestation) -> Attestation {
    let Attestation::Unit(signature) = attestation else {
        panic!("attestation unitaire attendue");
    };
    let mut tampered = *signature;
    tampered.0[0] ^= 0x01;
    Attestation::Unit(tampered)
}

fn tampered_batch(attestation: &Attestation) -> Attestation {
    let Attestation::BatchProof {
        position,
        batch_size,
        siblings,
        mut root_signature,
    } = attestation.clone()
    else {
        panic!("preuve de lot attendue");
    };
    root_signature.0[0] ^= 0x01;
    Attestation::BatchProof {
        position,
        batch_size,
        siblings,
        root_signature,
    }
}

fn malformed_batch(attestation: &Attestation) -> Attestation {
    let Attestation::BatchProof {
        siblings,
        root_signature,
        ..
    } = attestation.clone()
    else {
        panic!("preuve de lot attendue");
    };
    Attestation::BatchProof {
        position: 0,
        batch_size: 3,
        siblings,
        root_signature,
    }
}

#[test]
fn an_invalid_signature_or_inclusion_proof_is_rejected() {
    let alice = signer(1);
    let author = alice.public_key();
    let a = state_payload(STATE, author, 1, Vec::new(), 1);
    let b = state_payload(STATE, author, 2, Vec::new(), 2);

    let unit_proof = proof_of(
        &a,
        unit_attestation(&a, &alice),
        &b,
        unit_attestation(&b, &alice),
    );
    for proof in [
        EquivocationProof::new(
            unit_proof.op_a().clone(),
            tampered_unit(unit_proof.attestation_a()),
            unit_proof.op_b().clone(),
            unit_proof.attestation_b().clone(),
        ),
        EquivocationProof::new(
            unit_proof.op_a().clone(),
            unit_proof.attestation_a().clone(),
            unit_proof.op_b().clone(),
            tampered_unit(unit_proof.attestation_b()),
        ),
    ] {
        assert_eq!(
            proof.verify(),
            Err(EquivocationVerifyError::InvalidSignature)
        );
    }

    let roots = vec![a.clone(), b.clone()];
    let batch_proof = proof_of(
        &a,
        batch_attestation(&roots, 0, &alice),
        &b,
        batch_attestation(&roots, 1, &alice),
    );
    for proof in [
        EquivocationProof::new(
            batch_proof.op_a().clone(),
            tampered_batch(batch_proof.attestation_a()),
            batch_proof.op_b().clone(),
            batch_proof.attestation_b().clone(),
        ),
        EquivocationProof::new(
            batch_proof.op_a().clone(),
            batch_proof.attestation_a().clone(),
            batch_proof.op_b().clone(),
            tampered_batch(batch_proof.attestation_b()),
        ),
    ] {
        assert_eq!(
            proof.verify(),
            Err(EquivocationVerifyError::InvalidSignature)
        );
    }
    for proof in [
        EquivocationProof::new(
            batch_proof.op_a().clone(),
            malformed_batch(batch_proof.attestation_a()),
            batch_proof.op_b().clone(),
            batch_proof.attestation_b().clone(),
        ),
        EquivocationProof::new(
            batch_proof.op_a().clone(),
            batch_proof.attestation_a().clone(),
            batch_proof.op_b().clone(),
            malformed_batch(batch_proof.attestation_b()),
        ),
    ] {
        assert_eq!(
            proof.verify(),
            Err(EquivocationVerifyError::InvalidProof {
                position: 0,
                batch_size: 3,
                siblings: 1,
            })
        );
    }

    let invalid_key = PublicKey([0xff; 32]);
    let k1 = state_payload(STATE, invalid_key, 1, Vec::new(), 1);
    let k2 = state_payload(STATE, invalid_key, 2, Vec::new(), 2);
    let bad_key = proof_of(
        &k1,
        Attestation::Unit(Signature([0; 64])),
        &k2,
        Attestation::Unit(Signature([0; 64])),
    );
    assert!(matches!(
        bad_key.verify(),
        Err(EquivocationVerifyError::Key(_))
    ));
}

proptest! {
    #[test]
    fn only_the_canonical_order_verifies(
        payload_a in any::<u8>(),
        payload_b in any::<u8>(),
    ) {
        let alice = signer(1);
        let author = alice.public_key();
        let a = state_payload(STATE, author, 1, Vec::new(), payload_a);
        let b = state_payload(STATE, author, 2, Vec::new(), payload_b);
        let proof = proof_of(
            &a,
            unit_attestation(&a, &alice),
            &b,
            unit_attestation(&b, &alice),
        );
        prop_assert_eq!(proof.verify(), Ok(()));
        prop_assert_eq!(EquivocationProof::decode(&proof.encode()), Ok(proof.clone()));
        let swapped = EquivocationProof::new(
            proof.op_b().clone(),
            proof.attestation_b().clone(),
            proof.op_a().clone(),
            proof.attestation_a().clone(),
        );
        let rejected = matches!(
            swapped.verify(),
            Err(EquivocationVerifyError::Proof(
                EquivocationError::NotCanonicalOrder { .. }
            ))
        );
        prop_assert!(rejected);
    }
}
