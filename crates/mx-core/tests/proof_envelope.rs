//! Enveloppe de forme 2 (lot avec preuve) vue par l'API publique de `mx-core`.

use mx_core::{
    proof_path_len, CodecError, Envelope, Hlc, Operation, Priority, PublicKey, Signature, Value,
    MAX_BATCH_OPS,
};
use proptest::prelude::*;

const AUTHOR: &str = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";
const ROOT_SIGNATURE: &str = "7fc302bcd846c679c496f3c47be11486633413a4930ec3b4f495ad746444c0da78bbba5672f2d3c90c2c27d60abac576869479425acd4bfac3237da7fc0a6709";

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hexadécimal"))
        .collect()
}

fn operation() -> Operation {
    Operation::new(
        "/t1/c42/obs/track/0000".parse().expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw(1_767_225_600_000 << 16),
        PublicKey(hex(AUTHOR).try_into().expect("32 octets")),
        Priority::Routine,
        0_u32.to_be_bytes().to_vec(),
    )
    .expect("obs sans parent")
}

fn signature() -> Signature {
    Signature(hex(ROOT_SIGNATURE).try_into().expect("64 octets"))
}

fn proof_with(position: u32, batch_size: u32, siblings: Vec<[u8; 32]>) -> Envelope {
    Envelope::BatchProof {
        op: operation(),
        position,
        batch_size,
        siblings,
        root_signature: signature(),
    }
}

fn proof(position: u32, batch_size: u32, siblings: usize) -> Envelope {
    let siblings = (0..siblings)
        .map(|index| [u8::try_from(index).unwrap_or(0xff); 32])
        .collect();
    proof_with(position, batch_size, siblings)
}

/// Octets d'une forme 2 écrite champ par champ, pour des valeurs que `Envelope` ne peut pas
/// porter (nombres de plus de 32 bits, frère de mauvaise longueur).
fn raw_proof(position: Value, size: Value, siblings: Vec<Value>) -> Vec<u8> {
    Value::Array(vec![
        Value::Unsigned(1),
        Value::Unsigned(2),
        Value::decode(&operation().encode()).expect("opération canonique"),
        position,
        size,
        Value::Array(siblings),
        Value::Bytes(signature().0.to_vec()),
    ])
    .encode()
    .expect("profondeur")
}

/// Longueur du chemin d'authentification de la RFC 9162 §2.1.3 pour (position, n), écrite en
/// récursion d'après le texte de la RFC.
fn path_len(position: u32, n: u32) -> usize {
    if n == 1 {
        return 0;
    }
    let mut k = 1;
    while k * 2 < n {
        k *= 2;
    }
    if position < k {
        1 + path_len(position, k)
    } else {
        1 + path_len(position - k, n - k)
    }
}

fn max_ops() -> u32 {
    u32::try_from(MAX_BATCH_OPS).expect("tient sur 32 bits")
}

fn shape_error(position: u64, batch_size: u64, siblings: usize) -> CodecError {
    CodecError::ProofShape {
        position,
        batch_size,
        siblings,
    }
}

#[test]
fn a_proof_with_two_siblings_encodes_to_its_hand_written_bytes_and_decodes_back() {
    let op = [
        &[0x88, 0x01, 0x76][..],
        b"/t1/c42/obs/track/0000",
        &[0x80, 0x1b, 0x01, 0x9b, 0x76, 0xda, 0xa8, 0x00, 0x00, 0x00],
        &[0x58, 0x20],
        &hex(AUTHOR),
        &[0x00, 0x00, 0x44, 0x00, 0x00, 0x00, 0x00],
    ]
    .concat();
    let sibling = |byte: u8| [&[0x58, 0x20][..], &[byte; 32]].concat();
    let expected = [
        &[0x87, 0x01, 0x02][..],
        &op,
        &[0x01, 0x03, 0x82],
        &sibling(0),
        &sibling(1),
        &[0x58, 0x40],
        &hex(ROOT_SIGNATURE),
    ]
    .concat();
    let envelope = proof(1, 3, 2);
    assert_eq!(envelope.encode(), expected);
    assert_eq!(Envelope::decode(&expected), Ok(envelope));
}

#[test]
fn only_the_sibling_count_of_the_rfc_path_decodes_for_every_position_up_to_64() {
    for size in 1..=64 {
        for position in 0..size {
            let len = path_len(position, size);
            let accepted = proof(position, size, len);
            assert_eq!(Envelope::decode(&accepted.encode()), Ok(accepted));
            for wrong in [len.checked_sub(1), len.checked_add(1)]
                .into_iter()
                .flatten()
            {
                assert_eq!(
                    Envelope::decode(&proof(position, size, wrong).encode()),
                    Err(shape_error(position.into(), size.into(), wrong)),
                    "position {position}, N {size}"
                );
            }
        }
    }
}

#[test]
fn a_proof_at_the_maximum_size_decodes_with_at_most_ten_siblings() {
    for position in [0, 1, 511, 512, max_ops() - 1] {
        let len = path_len(position, max_ops());
        assert!(len <= 10);
        let envelope = proof(position, max_ops(), len);
        assert_eq!(Envelope::decode(&envelope.encode()), Ok(envelope));
    }
}

#[test]
fn the_path_length_is_none_outside_the_limits_and_follows_the_rfc_inside() {
    assert_eq!(proof_path_len(1, 3), Some(2));
    assert_eq!(proof_path_len(2, 3), Some(1));
    assert_eq!(proof_path_len(0, 1), Some(0));
    assert_eq!(proof_path_len(3, 3), None);
    assert_eq!(proof_path_len(0, 0), None);
    assert_eq!(proof_path_len(0, max_ops() + 1), None);
    assert_eq!(proof_path_len(max_ops() - 1, max_ops()), Some(10));
}

#[test]
fn a_position_at_or_past_the_batch_size_is_refused() {
    for (position, size) in [(0, 0), (1, 1), (3, 3), (4, 3), (max_ops(), max_ops())] {
        assert_eq!(
            Envelope::decode(&proof(position, size, 0).encode()),
            Err(shape_error(position.into(), size.into(), 0))
        );
    }
}

#[test]
fn a_batch_size_over_the_maximum_is_refused() {
    let size = max_ops() + 1;
    assert_eq!(
        Envelope::decode(&proof(0, size, 10).encode()),
        Err(shape_error(0, size.into(), 10))
    );
}

#[test]
fn a_position_or_size_beyond_32_bits_is_refused_not_wrapped() {
    let wide = u64::from(u32::MAX) + 1;
    for (position, size) in [(wide, 1), (0, wide), (wide, wide + 1)] {
        let bytes = raw_proof(Value::Unsigned(position), Value::Unsigned(size), Vec::new());
        assert_eq!(
            Envelope::decode(&bytes),
            Err(shape_error(position, size, 0))
        );
    }
}

#[test]
fn a_sibling_that_is_not_32_bytes_is_malformed() {
    for sibling in [
        Value::Bytes(vec![0; 31]),
        Value::Bytes(vec![0; 33]),
        Value::Unsigned(0),
    ] {
        let bytes = raw_proof(Value::Unsigned(0), Value::Unsigned(2), vec![sibling]);
        assert_eq!(Envelope::decode(&bytes), Err(CodecError::Malformed));
    }
}

#[test]
fn a_position_or_size_that_is_not_an_integer_is_malformed() {
    let bytes = raw_proof(Value::Bytes(Vec::new()), Value::Unsigned(1), Vec::new());
    assert_eq!(Envelope::decode(&bytes), Err(CodecError::Malformed));
    let bytes = raw_proof(Value::Unsigned(0), Value::Null, Vec::new());
    assert_eq!(Envelope::decode(&bytes), Err(CodecError::Malformed));
}

#[test]
fn a_proof_with_a_missing_or_extra_field_is_malformed() {
    let Ok(Value::Array(fields)) = Value::decode(&proof(0, 1, 0).encode()) else {
        panic!("tableau attendu");
    };
    let mut missing = fields.clone();
    missing.pop();
    let mut extra = fields;
    extra.push(Value::Unsigned(0));
    for fields in [missing, extra] {
        let bytes = Value::Array(fields).encode().expect("profondeur");
        assert_eq!(Envelope::decode(&bytes), Err(CodecError::Malformed));
    }
}

proptest! {
    #[test]
    fn a_decoded_proof_encodes_to_the_same_bytes(
        size in 1..=max_ops(),
        at in any::<prop::sample::Index>(),
        sibling in any::<[u8; 32]>(),
    ) {
        let position = u32::try_from(at.index(usize::try_from(size).expect("petit"))).expect("petit");
        let envelope = proof_with(position, size, vec![sibling; path_len(position, size)]);
        let bytes = envelope.encode();
        let decoded = Envelope::decode(&bytes).expect("chemin de la bonne longueur");
        prop_assert_eq!(decoded.encode(), bytes);
        prop_assert_eq!(decoded, envelope);
    }
}
