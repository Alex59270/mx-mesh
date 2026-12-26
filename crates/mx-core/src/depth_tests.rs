//! Chaque décodeur rend sous sa borne le verdict qu'il rendait sous [`MAX_DEPTH`].

use alloc::vec;
use alloc::vec::Vec;

use proptest::prelude::*;

use crate::{
    AuthorFingerprint, CodecError, CompressedBatch, CompressedBatchProof, CompressedOp,
    CompressedUnit, CustodyAck, CustodyAckError, EquivocationError, EquivocationProof, Hlc,
    NameRef, OpId, Operation, Priority, PublicKey, ShortNameId, WireEnvelope,
    MAX_DEPTH,
};
use crate::{Attestation, Envelope, Signature};

#[path = "../tests/support/depth.rs"]
mod support;

use support::{same_verdict, variants};

fn operation() -> Operation {
    Operation::new(
        "/t1/c1/state/track/a".parse().expect("nom"),
        vec![OpId([1; 32]), OpId([2; 32]), OpId([3; 32])],
        Hlc::from_raw(1 << 40),
        PublicKey([4; 32]),
        Priority::Flash,
        vec![5; 30],
    )
    .expect("opération valide")
}

fn compressed(name: NameRef) -> CompressedOp {
    CompressedOp::new(&operation(), name, AuthorFingerprint([6; 4]))
}

fn envelopes() -> Vec<Vec<u8>> {
    let signature = Signature([7; 64]);
    let op = operation();
    let canonical = [
        Envelope::Unit {
            op: op.clone(),
            signature,
        },
        Envelope::Batch {
            ops: vec![op.clone(), op.clone()],
            root_signature: signature,
        },
        Envelope::BatchProof {
            op: op.clone(),
            position: 1,
            batch_size: 3,
            siblings: vec![[8; 32]; 2],
            root_signature: signature,
        },
    ];
    let entry = compressed(NameRef::Short(ShortNameId([9; 8])));
    let unit = CompressedUnit::new(
        &op,
        NameRef::Full(op.id().clone()),
        AuthorFingerprint([6; 4]),
        signature,
    );
    let batch = CompressedBatch::new(vec![entry.clone(), entry.clone()], signature).expect("lot");
    let proof =
        CompressedBatchProof::new(entry, 1, 3, vec![[8; 32]; 2], signature).expect("preuve");
    canonical
        .iter()
        .map(Envelope::encode)
        .chain([unit.encode(), batch.encode(), proof.encode()])
        .collect()
}

fn ack() -> Vec<u8> {
    crate::Value::Array(vec![
        crate::Value::Bytes(vec![1; 4]),
        crate::Value::Unsigned(1),
        crate::Value::Array(vec![crate::Value::Bytes(vec![2; 16])]),
        crate::Value::Bytes(vec![3; 64]),
    ])
    .bytes()
}

fn equivocation() -> Vec<u8> {
    EquivocationProof::new(
        operation(),
        Attestation::Unit(Signature([7; 64])),
        operation(),
        Attestation::BatchProof {
            position: 0,
            batch_size: 2,
            siblings: vec![[8; 32]],
            root_signature: Signature([7; 64]),
        },
    )
    .encode()
}

const TOO_DEEP: &[CodecError] = &[CodecError::TooDeep];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    #[test]
    fn envelope_decoders_keep_their_verdicts(bytes in variants(envelopes())) {
        same_verdict(
            &WireEnvelope::decode_within(&bytes, MAX_DEPTH),
            &WireEnvelope::decode(&bytes),
            TOO_DEEP,
        )?;
        same_verdict(
            &Envelope::decode_within(&bytes, MAX_DEPTH),
            &Envelope::decode(&bytes),
            TOO_DEEP,
        )?;
        same_verdict(
            &CompressedUnit::decode_within(&bytes, MAX_DEPTH),
            &CompressedUnit::decode(&bytes),
            TOO_DEEP,
        )?;
        same_verdict(
            &CompressedBatch::decode_within(&bytes, MAX_DEPTH),
            &CompressedBatch::decode(&bytes),
            TOO_DEEP,
        )?;
        same_verdict(
            &CompressedBatchProof::decode_within(&bytes, MAX_DEPTH),
            &CompressedBatchProof::decode(&bytes),
            TOO_DEEP,
        )?;
    }

    #[test]
    fn the_operation_decoder_keeps_its_verdicts(bytes in variants(vec![operation().encode()])) {
        same_verdict(
            &Operation::decode_within(&bytes, MAX_DEPTH),
            &Operation::decode(&bytes),
            TOO_DEEP,
        )?;
    }

    #[test]
    fn the_custody_ack_decoder_keeps_its_verdicts(bytes in variants(vec![ack()])) {
        same_verdict::<_, CustodyAckError>(
            &CustodyAck::decode_within(&bytes, MAX_DEPTH),
            &CustodyAck::decode(&bytes),
            &[],
        )?;
    }

    #[test]
    fn the_equivocation_decoder_keeps_its_verdicts(bytes in variants(vec![equivocation()])) {
        same_verdict(
            &EquivocationProof::decode_within(&bytes, MAX_DEPTH),
            &EquivocationProof::decode(&bytes),
            &[EquivocationError::Codec(CodecError::TooDeep)],
        )?;
    }
}
