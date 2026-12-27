//! Chaque décodeur accepte son message valide le plus profond et refuse un niveau de plus.

use mx_core::{
    CodecError, CompressedBatch, CompressedBatchProof, CompressedUnit, CustodyAck, CustodyAckError,
    Envelope, EquivocationError, EquivocationProof, Operation, Value, WireEnvelope,
};

fn bytes(value: Value) -> Vec<u8> {
    value.encode().expect("profondeur au plus 32")
}

fn array<const N: usize>(items: [Value; N]) -> Value {
    Value::Array(items.into())
}

fn uint(n: u64) -> Value {
    Value::Unsigned(n)
}

fn blob(len: usize) -> Value {
    Value::Bytes(vec![7; len])
}

/// `item` tel quel, ou dans un conteneur de plus.
fn nested(item: Value, deeper: bool) -> Value {
    if deeper {
        array([item])
    } else {
        item
    }
}

fn name() -> Value {
    Value::Text("/t1/c1/state/track/a".into())
}

/// Profondeur 2 : l'opération, puis ses parents.
fn operation(deeper: bool) -> Value {
    array([
        uint(1),
        name(),
        array([nested(blob(32), deeper)]),
        uint(0),
        blob(32),
        uint(1),
        uint(0),
        blob(0),
    ])
}

/// Profondeur 2 : l'entrée, puis ses préfixes.
fn entry(deeper: bool) -> Value {
    array([
        name(),
        array([nested(blob(16), deeper)]),
        uint(0),
        blob(4),
        uint(1),
        uint(0),
        blob(0),
    ])
}

/// Profondeur 4 : enveloppe, liste, opération, parents.
fn batch(deeper: bool) -> Value {
    array([uint(1), uint(1), array([operation(deeper)]), blob(64)])
}

/// Profondeur 3 : enveloppe, opération, parents.
fn unit(deeper: bool) -> Value {
    array([uint(1), uint(0), operation(deeper), blob(64)])
}

fn compressed_batch(deeper: bool) -> Value {
    array([uint(1), uint(4), array([entry(deeper)]), blob(64)])
}

#[test]
fn an_operation_is_two_levels_deep() {
    assert!(Operation::decode(&bytes(operation(false))).is_ok());
    assert_eq!(
        Operation::decode(&bytes(operation(true))),
        Err(CodecError::TooDeep)
    );
}

/// Le lot entier est la forme canonique la plus profonde.
#[test]
fn a_canonical_envelope_is_at_most_four_levels_deep() {
    assert!(Envelope::decode(&bytes(batch(false))).is_ok());
    assert_eq!(
        Envelope::decode(&bytes(batch(true))),
        Err(CodecError::TooDeep)
    );
}

#[test]
fn a_wire_envelope_is_at_most_four_levels_deep() {
    for (valid, deeper) in [
        (batch(false), batch(true)),
        (compressed_batch(false), compressed_batch(true)),
    ] {
        assert!(WireEnvelope::decode(&bytes(valid)).is_ok());
        assert_eq!(
            WireEnvelope::decode(&bytes(deeper)),
            Err(CodecError::TooDeep)
        );
    }
}

#[test]
fn compressed_forms_accept_their_deepest_message() {
    let unit = |deeper| {
        let Value::Array(fields) = entry(deeper) else {
            unreachable!()
        };
        Value::Array([vec![uint(1), uint(3)], fields, vec![blob(64)]].concat())
    };
    let proof = |deeper| {
        array([
            uint(1),
            uint(5),
            entry(deeper),
            uint(0),
            uint(2),
            array([blob(32)]),
            blob(64),
        ])
    };
    assert!(CompressedUnit::decode(&bytes(unit(false))).is_ok());
    assert!(CompressedBatchProof::decode(&bytes(proof(false))).is_ok());
    assert!(CompressedBatch::decode(&bytes(compressed_batch(false))).is_ok());
    assert!(CompressedUnit::decode(&bytes(unit(true))).is_err());
    assert!(CompressedBatchProof::decode(&bytes(proof(true))).is_err());
    assert_eq!(
        CompressedBatch::decode(&bytes(compressed_batch(true))),
        Err(CodecError::TooDeep)
    );
}

#[test]
fn a_custody_ack_is_two_levels_deep() {
    let ack = |deeper| {
        bytes(array([
            blob(4),
            uint(0),
            array([nested(blob(16), deeper)]),
            blob(64),
        ]))
    };
    assert!(CustodyAck::decode(&ack(false)).is_ok());
    assert_eq!(
        CustodyAck::decode(&ack(true)),
        Err(CustodyAckError::Malformed)
    );
}

/// Une preuve valide a 4 niveaux ; la borne en laisse un de plus, pour une entrée de forme 1.
#[test]
fn an_equivocation_proof_accepts_four_levels_and_stops_after_five() {
    let proof = |entry| EquivocationProof::decode(&bytes(array([unit(false), entry])));
    assert!(proof(unit(false)).is_ok());
    assert_eq!(
        proof(unit(true)),
        Err(EquivocationError::Codec(CodecError::Malformed))
    );
    assert_eq!(
        proof(batch(false)),
        Err(EquivocationError::Codec(CodecError::UnsupportedForm(1)))
    );
    assert_eq!(
        proof(batch(true)),
        Err(EquivocationError::Codec(CodecError::TooDeep))
    );
}
