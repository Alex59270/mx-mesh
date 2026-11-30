//! Enveloppe vue par l'API publique de `mx-core`.

use mx_core::{CodecError, Envelope, Hlc, OpId, Operation, Priority, PublicKey, Signature, Value};

const HLC_2026: u64 = (1_767_225_600_000) << 16;

fn operation() -> Operation {
    Operation::new(
        "/t1/c42/state/track/7f3a".parse().expect("nom conforme"),
        vec![OpId([0x33; 32])],
        Hlc::from_raw(HLC_2026),
        PublicKey([0x11; 32]),
        Priority::Immediate,
        vec![0x22; 4],
    )
    .expect("state à parents")
}

fn unit_envelope() -> Envelope {
    Envelope::Unit {
        op: operation(),
        signature: Signature([0x44; 64]),
    }
}

/// Octets écrits à la main d'après la RFC 8949 : `[1, 0, opération, signature]`.
fn unit_bytes() -> Vec<u8> {
    [
        &[0x84, 0x01, 0x00][..],
        &[0x88, 0x01, 0x78, 0x18],
        b"/t1/c42/state/track/7f3a",
        &[0x81, 0x58, 0x20],
        &[0x33; 32],
        &[0x1b, 0x01, 0x9b, 0x76, 0xda, 0xa8, 0x00, 0x00, 0x00],
        &[0x58, 0x20],
        &[0x11; 32],
        &[0x01, 0x01],
        &[0x44, 0x22, 0x22, 0x22, 0x22],
        &[0x58, 0x40],
        &[0x44; 64],
    ]
    .concat()
}

fn unit_fields() -> Vec<Value> {
    let Value::Array(fields) = Value::decode(&unit_bytes()).expect("canonique") else {
        panic!("tableau attendu");
    };
    fields
}

#[test]
fn a_unit_envelope_encodes_to_its_committed_bytes() {
    assert_eq!(unit_envelope().encode(), unit_bytes());
}

#[test]
fn committed_bytes_decode_to_the_unit_envelope() {
    assert_eq!(Envelope::decode(&unit_bytes()), Ok(unit_envelope()));
}

#[test]
fn an_unknown_envelope_version_is_refused() {
    let mut bytes = unit_bytes();
    bytes[1] = 0x02;
    assert_eq!(
        Envelope::decode(&bytes),
        Err(CodecError::UnsupportedVersion(2))
    );
}

#[test]
fn an_unknown_form_is_refused() {
    let mut bytes = unit_bytes();
    bytes[2] = 0x07;
    assert_eq!(
        Envelope::decode(&bytes),
        Err(CodecError::UnsupportedForm(7))
    );
}

#[test]
fn the_batch_forms_are_not_decoded_yet() {
    for form in [0x01, 0x02] {
        let mut bytes = unit_bytes();
        bytes[2] = form;
        assert_eq!(
            Envelope::decode(&bytes),
            Err(CodecError::UnsupportedForm(form.into()))
        );
    }
}

#[test]
fn a_signature_of_the_wrong_length_is_malformed() {
    let mut fields = unit_fields();
    fields[3] = Value::Bytes(vec![0x44; 63]);
    let bytes = Value::Array(fields).encode().expect("profondeur");
    assert_eq!(Envelope::decode(&bytes), Err(CodecError::Malformed));
}

#[test]
fn an_envelope_that_is_not_a_four_field_array_is_malformed() {
    let mut fields = unit_fields();
    fields.pop();
    let bytes = Value::Array(fields).encode().expect("profondeur");
    assert_eq!(Envelope::decode(&bytes), Err(CodecError::Malformed));
    assert_eq!(Envelope::decode(&[0x00]), Err(CodecError::Malformed));
}

#[test]
fn trailing_bytes_are_not_canonical() {
    let mut bytes = unit_bytes();
    bytes.push(0x00);
    assert_eq!(Envelope::decode(&bytes), Err(CodecError::NonCanonical));
}

#[test]
fn a_nested_operation_that_breaks_a_rule_is_refused() {
    let mut fields = unit_fields();
    let Value::Array(op) = &mut fields[2] else {
        panic!("opération attendue");
    };
    op[0] = Value::Unsigned(2);
    let bytes = Value::Array(fields).encode().expect("profondeur");
    assert_eq!(
        Envelope::decode(&bytes),
        Err(CodecError::UnsupportedVersion(2))
    );
}

#[test]
fn the_batch_forms_encode_to_their_committed_bytes() {
    let op = operation();
    let op_bytes = op.encode();
    let batch = Envelope::Batch {
        ops: vec![op.clone()],
        root_signature: Signature([0x55; 64]),
    };
    assert_eq!(
        batch.encode(),
        [
            &[0x84, 0x01, 0x01, 0x81][..],
            &op_bytes,
            &[0x58, 0x40],
            &[0x55; 64]
        ]
        .concat()
    );
    let proof = Envelope::BatchProof {
        op,
        position: 1,
        batch_size: 3,
        siblings: vec![[0x66; 32]],
        root_signature: Signature([0x55; 64]),
    };
    assert_eq!(
        proof.encode(),
        [
            &[0x87, 0x01, 0x02][..],
            &op_bytes,
            &[0x01, 0x03, 0x81, 0x58, 0x20],
            &[0x66; 32],
            &[0x58, 0x40],
            &[0x55; 64],
        ]
        .concat()
    );
}
