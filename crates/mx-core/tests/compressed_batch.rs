//! Lots compressés (formes 4 et 5) : octets sur le fil et décodage, vus par l'API publique de
//! `mx-core`.

use mx_core::{
    AuthorFingerprint, CodecError, CompressedBatch, CompressedBatchProof, CompressedOp,
    CompressedUnit, Envelope, Hlc, NameRef, Operation, Priority, PublicKey, ShortNameId, Signature,
    Value, MAX_BATCH_OPS,
};

const FINGERPRINT: AuthorFingerprint = AuthorFingerprint([0xe2, 0x00, 0xfc, 0x09]);
const AUTHOR: PublicKey = PublicKey([0x11; 32]);
const SHORT: ShortNameId = ShortNameId([0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8]);

fn root_signature() -> Signature {
    Signature([0x55; 64])
}

fn op(name: &str, hlc: u64) -> Operation {
    Operation::new(
        name.parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw(hlc),
        AUTHOR,
        Priority::Immediate,
        vec![0x22; 4],
    )
    .expect("sans parent")
}

fn full_entry() -> CompressedOp {
    let op = op("/t1/c42/obs/track/7f3a", 7);
    CompressedOp::new(&op, NameRef::Full(op.id().clone()), FINGERPRINT)
}

fn short_entry() -> CompressedOp {
    CompressedOp::new(
        &op("/t1/c42/obs/track/7f3b", 8),
        NameRef::Short(SHORT),
        FINGERPRINT,
    )
}

const FULL_ENTRY: &str =
    "87 76 2f74312f6334322f6f62732f747261636b2f37663361 80 07 44e200fc09 00 01 4422222222";
const SHORT_ENTRY: &str = "87 48a1a2a3a4a5a6a7a8 80 08 44e200fc09 00 01 4422222222";
const SIGNATURE: &str = "5840 55555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555";

fn bytes(text: &str) -> Vec<u8> {
    let digits: String = text.split_whitespace().collect();
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("hexadécimal"))
        .collect()
}

#[test]
fn a_compressed_batch_gives_its_committed_bytes_and_is_read_back_from_them() {
    let batch = CompressedBatch::new(vec![full_entry(), short_entry()], root_signature())
        .expect("2 entrées");
    let committed = bytes(&format!(
        "84 01 04 82 {FULL_ENTRY} {SHORT_ENTRY} {SIGNATURE}"
    ));
    assert_eq!(batch.encode(), committed);
    assert_eq!(CompressedBatch::decode(&committed), Ok(batch.clone()));
    assert_eq!(batch.entries(), [full_entry(), short_entry()]);
    assert_eq!(batch.root_signature(), &root_signature());
}

#[test]
fn a_compressed_batch_proof_gives_its_committed_bytes_and_is_read_back_from_them() {
    let proof = CompressedBatchProof::new(short_entry(), 1, 2, vec![[0x66; 32]], root_signature())
        .expect("position 1 de 2 : un frère");
    let committed = bytes(&format!(
        "87 01 05 {SHORT_ENTRY} 01 02 81 5820 {} {SIGNATURE}",
        "66".repeat(32)
    ));
    assert_eq!(proof.encode(), committed);
    assert_eq!(CompressedBatchProof::decode(&committed), Ok(proof.clone()));
    assert_eq!(proof.entry(), &short_entry());
    assert_eq!(
        (proof.position(), proof.batch_size(), proof.siblings()),
        (1, 2, &[[0x66; 32]][..])
    );
    assert_eq!(proof.root_signature(), &root_signature());
    let last = CompressedBatchProof::new(full_entry(), 2, 3, vec![[0x77; 32]], root_signature())
        .expect("position 2 de 3 : un frère");
    assert_eq!((last.position(), last.batch_size()), (2, 3));
}

#[test]
fn a_batch_has_from_one_to_the_maximum_of_entries() {
    assert_eq!(
        CompressedBatch::new(Vec::new(), root_signature()),
        Err(CodecError::BatchSize(0))
    );
    let too_many = vec![full_entry(); MAX_BATCH_OPS + 1];
    assert_eq!(
        CompressedBatch::new(too_many, root_signature()),
        Err(CodecError::BatchSize(MAX_BATCH_OPS + 1))
    );
    assert!(CompressedBatch::new(vec![full_entry(); MAX_BATCH_OPS], root_signature()).is_ok());
}

#[test]
fn a_proof_has_the_path_of_its_position_in_its_batch() {
    for (position, batch_size, siblings) in
        [(2_u32, 2_u32, 1_usize), (0, 0, 0), (0, 2, 0), (1, 4, 1)]
    {
        assert_eq!(
            CompressedBatchProof::new(
                full_entry(),
                position,
                batch_size,
                vec![[0; 32]; siblings],
                root_signature()
            ),
            Err(CodecError::ProofShape {
                position: position.into(),
                batch_size: batch_size.into(),
                siblings
            }),
            "({position}, {batch_size}, {siblings})"
        );
    }
}

fn entry_value(text: &str) -> Value {
    Value::decode(&bytes(text)).expect("entrée")
}

fn batch_bytes(version: u64, form: u64, entries: Vec<Value>, signature: Value) -> Vec<u8> {
    Value::Array(vec![
        Value::Unsigned(version),
        Value::Unsigned(form),
        Value::Array(entries),
        signature,
    ])
    .encode()
    .expect("profondeur")
}

#[test]
fn a_malformed_compressed_batch_is_refused_with_a_typed_error() {
    let entry = entry_value(FULL_ENTRY);
    let signature = || Value::Bytes(vec![0; 64]);
    let decode = |version, form, entries, signature| {
        CompressedBatch::decode(&batch_bytes(version, form, entries, signature))
    };
    assert!(decode(1, 4, vec![entry.clone()], signature()).is_ok());
    assert_eq!(
        decode(2, 4, vec![entry.clone()], signature()),
        Err(CodecError::UnsupportedVersion(2))
    );
    assert_eq!(
        decode(1, 3, vec![entry.clone()], signature()),
        Err(CodecError::UnsupportedForm(3))
    );
    assert_eq!(
        decode(1, 4, Vec::new(), signature()),
        Err(CodecError::BatchSize(0))
    );
    assert_eq!(
        decode(1, 4, vec![entry.clone()], Value::Bytes(vec![0; 63])),
        Err(CodecError::Malformed)
    );
    assert_eq!(
        decode(1, 4, vec![Value::Null], signature()),
        Err(CodecError::Malformed)
    );
    assert_eq!(
        decode(1, 4, vec![Value::Array(Vec::new())], signature()),
        Err(CodecError::Malformed)
    );
    let unsorted = entry_value(
        "87 7818 2f74312f6334322f73746174652f747261636b2f37663361 82 5001010101010101010101010101010101 5001010101010101010101010101010100 07 44e200fc09 01 01 40",
    );
    assert_eq!(
        decode(1, 4, vec![unsorted], signature()),
        Err(CodecError::UnsortedParents)
    );
    let duplicated = entry_value(
        "87 7818 2f74312f6334322f73746174652f747261636b2f37663361 82 5001010101010101010101010101010101 5001010101010101010101010101010101 07 44e200fc09 01 01 40",
    );
    assert_eq!(
        decode(1, 4, vec![duplicated], signature()),
        Err(CodecError::UnsortedParents)
    );
}

#[test]
fn a_malformed_compressed_batch_proof_is_refused_with_a_typed_error() {
    let entry = entry_value(FULL_ENTRY);
    let proof = |form: u64, position: u64, size: u64, siblings: usize| {
        Value::Array(vec![
            Value::Unsigned(1),
            Value::Unsigned(form),
            entry.clone(),
            Value::Unsigned(position),
            Value::Unsigned(size),
            Value::Array(vec![Value::Bytes(vec![0; 32]); siblings]),
            Value::Bytes(vec![0; 64]),
        ])
        .encode()
        .expect("profondeur")
    };
    assert!(CompressedBatchProof::decode(&proof(5, 1, 2, 1)).is_ok());
    let duplicated = Value::Array(vec![
        Value::Unsigned(1),
        Value::Unsigned(5),
        entry_value(
            "87 7818 2f74312f6334322f73746174652f747261636b2f37663361 82 5001010101010101010101010101010101 5001010101010101010101010101010101 07 44e200fc09 01 01 40",
        ),
        Value::Unsigned(1),
        Value::Unsigned(2),
        Value::Array(vec![Value::Bytes(vec![0; 32])]),
        Value::Bytes(vec![0; 64]),
    ])
    .encode()
    .expect("profondeur");
    assert_eq!(
        CompressedBatchProof::decode(&duplicated),
        Err(CodecError::UnsortedParents)
    );
    assert_eq!(
        CompressedBatchProof::decode(&proof(4, 1, 2, 1)),
        Err(CodecError::UnsupportedForm(4))
    );
    for (position, batch_size, siblings) in [
        (2, 2, 1),
        (1, 2, 2),
        (1, u64::from(u32::MAX) + 1, 1),
        (u64::from(u32::MAX) + 1, 2, 1),
    ] {
        assert_eq!(
            CompressedBatchProof::decode(&proof(5, position, batch_size, siblings)),
            Err(CodecError::ProofShape {
                position,
                batch_size,
                siblings
            })
        );
    }
}

#[test]
fn the_new_forms_are_neither_envelopes_nor_compressed_units() {
    let batch = CompressedBatch::new(vec![full_entry()], root_signature()).expect("lot");
    assert_eq!(
        Envelope::decode(&batch.encode()),
        Err(CodecError::UnsupportedForm(4))
    );
    assert_eq!(
        CompressedUnit::decode(&batch.encode()),
        Err(CodecError::UnsupportedForm(4))
    );
    let op = op("/t1/c42/obs/track/7f3a", 7);
    let unit = CompressedUnit::new(
        &op,
        NameRef::Full(op.id().clone()),
        FINGERPRINT,
        root_signature(),
    );
    assert_eq!(
        CompressedBatch::decode(&unit.encode()),
        Err(CodecError::UnsupportedForm(3))
    );
}
