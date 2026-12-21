//! Preuve d'équivoque vue par l'API publique de `mx-core` : codec CBOR canonique.

use mx_core::{
    proof_path_len, Attestation, CodecError, Envelope, EquivocationError, EquivocationProof, Hlc,
    OpId, Operation, Priority, PublicKey, Signature, Value,
};
use proptest::collection::{btree_set, vec};
use proptest::prelude::*;

const HLC: u64 = 0x019b_76da_a800_0000;
const AUTHOR: PublicKey = PublicKey([0x11; 32]);
const PARENT: OpId = OpId([0x33; 32]);
const STATE: &str = "/t1/c42/state/track/7f3a";

fn state(payload: u8, parents: Vec<OpId>) -> Operation {
    Operation::new(
        STATE.parse().expect("nom conforme"),
        parents,
        Hlc::from_raw(HLC),
        AUTHOR,
        Priority::Routine,
        vec![payload],
    )
    .expect("state valide")
}

fn unit(byte: u8) -> Attestation {
    Attestation::Unit(Signature([byte; 64]))
}

fn batch_proof(position: u32, batch_size: u32) -> Attestation {
    let len = proof_path_len(position, batch_size).expect("position dans le lot");
    Attestation::BatchProof {
        position,
        batch_size,
        siblings: vec![[0x44; 32]; len],
        root_signature: Signature([0x55; 64]),
    }
}

fn unit_proof() -> EquivocationProof {
    EquivocationProof::new(state(1, Vec::new()), unit(1), state(2, Vec::new()), unit(2))
}

fn unit_entry() -> Value {
    let envelope = Envelope::Unit {
        op: state(1, Vec::new()),
        signature: Signature([0x11; 64]),
    };
    Value::decode(&envelope.encode()).expect("enveloppe canonique")
}

#[test]
fn a_proof_round_trips_with_unit_and_batch_proof_attestations() {
    let cases = [
        (unit(1), unit(2)),
        (unit(1), batch_proof(0, 2)),
        (batch_proof(0, 2), batch_proof(1, 2)),
    ];
    for (att_a, att_b) in cases {
        let proof = EquivocationProof::new(
            state(1, Vec::new()),
            att_a.clone(),
            state(2, vec![PARENT]),
            att_b.clone(),
        );
        let bytes = proof.encode();
        assert_eq!(EquivocationProof::decode(&bytes), Ok(proof.clone()));
        assert_eq!(proof.encode(), bytes);
        assert_eq!(proof.op_a(), &state(1, Vec::new()));
        assert_eq!(proof.op_b(), &state(2, vec![PARENT]));
        assert_eq!(proof.attestation_a(), &att_a);
        assert_eq!(proof.attestation_b(), &att_b);
    }
}

#[test]
fn decoder_refuses_non_canonical_and_trailing_bytes() {
    let bytes = unit_proof().encode();
    let mut trailing = bytes.clone();
    trailing.push(0x00);
    assert_eq!(
        EquivocationProof::decode(&trailing),
        Err(EquivocationError::Codec(CodecError::NonCanonical))
    );
    assert_eq!(bytes.first(), Some(&0x82));
    let mut non_minimal = vec![0x98, 0x02];
    non_minimal.extend_from_slice(bytes.get(1..).expect("queue du tableau"));
    assert_eq!(
        EquivocationProof::decode(&non_minimal),
        Err(EquivocationError::Codec(CodecError::NonCanonical))
    );
}

#[test]
fn decoder_refuses_malformed_shapes_and_non_attested_entries() {
    assert_eq!(
        EquivocationProof::decode(&[]),
        Err(EquivocationError::Codec(CodecError::Malformed))
    );
    let not_array = Value::Unsigned(1).encode().expect("CBOR");
    assert_eq!(
        EquivocationProof::decode(&not_array),
        Err(EquivocationError::Codec(CodecError::Malformed))
    );
    for fields in [
        vec![unit_entry()],
        vec![unit_entry(), unit_entry(), unit_entry()],
        vec![unit_entry(), Value::Unsigned(0)],
    ] {
        let bytes = Value::Array(fields).encode().expect("CBOR");
        assert_eq!(
            EquivocationProof::decode(&bytes),
            Err(EquivocationError::Codec(CodecError::Malformed)),
            "{bytes:02x?}"
        );
    }
    let batch = Envelope::Batch {
        ops: vec![state(1, Vec::new())],
        root_signature: Signature([0x22; 64]),
    };
    let batch_entry = Value::decode(&batch.encode()).expect("enveloppe canonique");
    let bytes = Value::Array(vec![unit_entry(), batch_entry])
        .encode()
        .expect("CBOR");
    assert_eq!(
        EquivocationProof::decode(&bytes),
        Err(EquivocationError::Codec(CodecError::UnsupportedForm(1)))
    );
}

fn operation_strategy() -> impl Strategy<Value = Operation> {
    (
        any::<u64>(),
        any::<[u8; 32]>(),
        btree_set(any::<[u8; 32]>(), 0..4),
        vec(any::<u8>(), 0..8),
    )
        .prop_map(|(hlc, author, parents, payload)| {
            Operation::new(
                STATE.parse().expect("nom conforme"),
                parents.into_iter().map(OpId).collect(),
                Hlc::from_raw(hlc),
                PublicKey(author),
                Priority::Routine,
                payload,
            )
            .expect("state valide")
        })
}

fn attestation_strategy() -> impl Strategy<Value = Attestation> {
    prop_oneof![
        any::<[u8; 64]>().prop_map(|bytes| Attestation::Unit(Signature(bytes))),
        (1_u32..=8)
            .prop_flat_map(|size| (0..size, Just(size)))
            .prop_map(|(position, batch_size)| {
                let len = proof_path_len(position, batch_size).expect("position dans le lot");
                Attestation::BatchProof {
                    position,
                    batch_size,
                    siblings: vec![[0x44; 32]; len],
                    root_signature: Signature([0x55; 64]),
                }
            }),
    ]
}

fn proof_strategy() -> impl Strategy<Value = EquivocationProof> {
    (
        operation_strategy(),
        attestation_strategy(),
        operation_strategy(),
        attestation_strategy(),
    )
        .prop_map(|(op_a, att_a, op_b, att_b)| EquivocationProof::new(op_a, att_a, op_b, att_b))
}

proptest! {
    #[test]
    fn every_proof_round_trips(proof in proof_strategy()) {
        let bytes = proof.encode();
        prop_assert_eq!(EquivocationProof::decode(&bytes), Ok(proof));
    }

    #[test]
    fn encoded_proofs_refuse_trailing_and_non_minimal_bytes(proof in proof_strategy()) {
        let bytes = proof.encode();
        let mut trailing = bytes.clone();
        trailing.push(0x00);
        prop_assert_eq!(
            EquivocationProof::decode(&trailing),
            Err(EquivocationError::Codec(CodecError::NonCanonical))
        );
        let mut non_minimal = vec![0x98, 0x02];
        non_minimal.extend_from_slice(bytes.get(1..).unwrap_or_default());
        prop_assert_eq!(
            EquivocationProof::decode(&non_minimal),
            Err(EquivocationError::Codec(CodecError::NonCanonical))
        );
    }
}
