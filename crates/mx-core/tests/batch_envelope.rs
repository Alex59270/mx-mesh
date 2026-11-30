//! Enveloppe de forme 1 (lot entier) vue par l'API publique de `mx-core`.

use mx_core::{
    CodecError, Envelope, Hlc, Operation, Priority, PublicKey, Signature, MAX_BATCH_OPS,
};

const HLC_2026: u64 = 1_767_225_600_000 << 16;

const AUTHOR: &str = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";
const ROOT_SIGNATURE: &str = "7fc302bcd846c679c496f3c47be11486633413a4930ec3b4f495ad746444c0da78bbba5672f2d3c90c2c27d60abac576869479425acd4bfac3237da7fc0a6709";

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hexadécimal"))
        .collect()
}

fn operation(index: u32) -> Operation {
    Operation::new(
        format!("/t1/c42/obs/track/{index:04x}")
            .parse()
            .expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw(HLC_2026),
        PublicKey(hex(AUTHOR).try_into().expect("32 octets")),
        Priority::Routine,
        index.to_be_bytes().to_vec(),
    )
    .expect("obs sans parent")
}

fn max_ops() -> u32 {
    u32::try_from(MAX_BATCH_OPS).expect("tient sur 32 bits")
}

fn signature() -> Signature {
    Signature(hex(ROOT_SIGNATURE).try_into().expect("64 octets"))
}

fn batch(size: u32) -> Envelope {
    Envelope::Batch {
        ops: (0..size).map(operation).collect(),
        root_signature: signature(),
    }
}

/// Octets de référence : `[1, 1, [op0, op1, op2], signature]`, écrits d'après la RFC 8949 par
/// un script indépendant du code.
fn three_op_bytes() -> Vec<u8> {
    let op = |index: u8| {
        [
            &[0x88, 0x01, 0x76][..],
            b"/t1/c42/obs/track/000",
            &[b'0' + index],
            &[0x80, 0x1b, 0x01, 0x9b, 0x76, 0xda, 0xa8, 0x00, 0x00, 0x00],
            &[0x58, 0x20],
            &hex(AUTHOR),
            &[0x00, 0x00, 0x44, 0x00, 0x00, 0x00, index],
        ]
        .concat()
    };
    [
        &[0x84, 0x01, 0x01, 0x83][..],
        &op(0),
        &op(1),
        &op(2),
        &[0x58, 0x40],
        &hex(ROOT_SIGNATURE),
    ]
    .concat()
}

#[test]
fn a_three_operation_batch_encodes_to_its_hand_written_bytes() {
    assert_eq!(batch(3).encode(), three_op_bytes());
}

#[test]
fn hand_written_bytes_decode_to_the_three_operation_batch() {
    assert_eq!(Envelope::decode(&three_op_bytes()), Ok(batch(3)));
}

#[test]
fn a_batch_of_the_maximum_size_decodes() {
    let bytes = batch(max_ops()).encode();
    assert_eq!(Envelope::decode(&bytes), Ok(batch(max_ops())));
}

#[test]
fn an_empty_batch_is_refused() {
    assert_eq!(
        Envelope::decode(&batch(0).encode()),
        Err(CodecError::BatchSize(0))
    );
}

#[test]
fn a_batch_over_the_maximum_size_is_refused() {
    assert_eq!(
        Envelope::decode(&batch(max_ops() + 1).encode()),
        Err(CodecError::BatchSize(MAX_BATCH_OPS + 1))
    );
}

#[test]
fn a_batch_with_a_malformed_operation_is_refused() {
    const FIRST_OPERATION: usize = 4;
    const OPERATION_LEN: usize = 76;
    let mut bytes = three_op_bytes();
    // Version de la deuxième opération : 1 devient 2.
    bytes[FIRST_OPERATION + OPERATION_LEN + 1] = 0x02;
    assert_eq!(
        Envelope::decode(&bytes),
        Err(CodecError::UnsupportedVersion(2))
    );
}

#[test]
fn a_batch_with_a_short_signature_is_refused() {
    let mut bytes = three_op_bytes();
    bytes.truncate(bytes.len() - 66);
    bytes.extend([0x58, 0x3f]);
    bytes.extend([0x44; 63]);
    assert_eq!(Envelope::decode(&bytes), Err(CodecError::Malformed));
}
