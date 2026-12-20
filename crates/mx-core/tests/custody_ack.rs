use mx_core::{
    AuthorFingerprint, CustodyAck, CustodyAckError, Hlc, ParentPrefix, Signature, Value,
    MAX_CUSTODY_PREFIXES,
};

const HLC: u64 = 0x019b_76da_a800_0000;

fn prefix(byte: u8) -> ParentPrefix {
    ParentPrefix([byte; 16])
}

fn build(prefixes: Vec<ParentPrefix>) -> CustodyAck {
    CustodyAck::new(
        AuthorFingerprint([0x11; 4]),
        Hlc::from_raw(HLC),
        prefixes,
        Signature([0x22; 64]),
    )
    .expect("accusé valide")
}

fn raw(prefixes: Vec<Value>, guardian_len: usize, signature_len: usize) -> Vec<u8> {
    Value::Array(vec![
        Value::Bytes(vec![0x11; guardian_len]),
        Value::Unsigned(HLC),
        Value::Array(prefixes),
        Value::Bytes(vec![0x22; signature_len]),
    ])
    .encode()
    .expect("CBOR encodable")
}

fn prefix_value(byte: u8) -> Value {
    Value::Bytes(vec![byte; 16])
}

#[test]
fn custody_ack_round_trips_from_one_to_five_prefixes() {
    assert_eq!(MAX_CUSTODY_PREFIXES, 5);
    for count in 1..=MAX_CUSTODY_PREFIXES {
        let last = u8::try_from(count).expect("au plus 5");
        let prefixes: Vec<ParentPrefix> = (1..=last).map(prefix).collect();
        let ack = build(prefixes.clone());
        assert_eq!(ack.guardian(), AuthorFingerprint([0x11; 4]));
        assert_eq!(ack.hlc(), Hlc::from_raw(HLC));
        assert_eq!(ack.prefixes(), prefixes.as_slice());
        assert_eq!(ack.signature(), &Signature([0x22; 64]));
        let bytes = ack.encode();
        assert_eq!(CustodyAck::decode(&bytes), Ok(ack), "{count} préfixes");
    }
}

#[test]
fn builder_sorts_and_deduplicates_prefixes() {
    let ack = build(vec![prefix(3), prefix(1), prefix(3), prefix(2)]);
    assert_eq!(
        ack.prefixes(),
        &[prefix(1), prefix(2), prefix(3)][..],
        "préfixes triés et dédoublonnés"
    );
    assert_eq!(CustodyAck::decode(&ack.encode()), Ok(ack));
}

#[test]
fn builder_refuses_empty_and_too_many_prefixes() {
    assert_eq!(
        CustodyAck::new(
            AuthorFingerprint([0x11; 4]),
            Hlc::from_raw(HLC),
            Vec::new(),
            Signature([0x22; 64])
        ),
        Err(CustodyAckError::Empty)
    );
    let six: Vec<ParentPrefix> = (1..=6).map(prefix).collect();
    assert_eq!(
        CustodyAck::new(
            AuthorFingerprint([0x11; 4]),
            Hlc::from_raw(HLC),
            six,
            Signature([0x22; 64])
        ),
        Err(CustodyAckError::TooMany(6))
    );
}

#[test]
fn decoder_refuses_malformed_shapes_and_lengths() {
    assert_eq!(CustodyAck::decode(&[]), Err(CustodyAckError::Malformed));
    let not_array = Value::Unsigned(1).encode().expect("CBOR");
    assert_eq!(
        CustodyAck::decode(&not_array),
        Err(CustodyAckError::Malformed)
    );
    for bytes in [
        raw(vec![prefix_value(1)], 3, 64),
        raw(vec![prefix_value(1)], 4, 63),
        raw(vec![Value::Bytes(vec![1; 15])], 4, 64),
        raw(vec![prefix_value(1)], 4, 64)
            .into_iter()
            .chain(std::iter::once(0_u8))
            .collect(),
    ] {
        assert_eq!(
            CustodyAck::decode(&bytes),
            Err(CustodyAckError::Malformed),
            "{bytes:02x?}"
        );
    }
    let three_fields = Value::Array(vec![
        Value::Bytes(vec![0x11; 4]),
        Value::Unsigned(HLC),
        Value::Array(vec![prefix_value(1)]),
    ])
    .encode()
    .expect("CBOR");
    assert_eq!(
        CustodyAck::decode(&three_fields),
        Err(CustodyAckError::Malformed)
    );
    for fields in [
        vec![
            Value::Bytes(vec![0x11; 4]),
            Value::Bytes(vec![0x01]),
            Value::Array(vec![prefix_value(1)]),
            Value::Bytes(vec![0x22; 64]),
        ],
        vec![
            Value::Bytes(vec![0x11; 4]),
            Value::Unsigned(HLC),
            Value::Bytes(vec![0x01]),
            Value::Bytes(vec![0x22; 64]),
        ],
        vec![
            Value::Bytes(vec![0x11; 4]),
            Value::Unsigned(HLC),
            Value::Array(vec![prefix_value(1)]),
            Value::Unsigned(0),
        ],
        vec![
            Value::Array(vec![prefix_value(1)]),
            Value::Unsigned(HLC),
            Value::Array(vec![prefix_value(1)]),
            Value::Bytes(vec![0x22; 64]),
        ],
        vec![
            Value::Bytes(vec![0x11; 4]),
            Value::Unsigned(HLC),
            Value::Array(vec![prefix_value(1)]),
            Value::Bytes(vec![0x22; 64]),
            Value::Unsigned(0),
        ],
    ] {
        let bytes = Value::Array(fields).encode().expect("CBOR");
        assert_eq!(
            CustodyAck::decode(&bytes),
            Err(CustodyAckError::Malformed),
            "{bytes:02x?}"
        );
    }
}

#[test]
fn decoder_refuses_empty_too_many_unsorted_or_duplicate_prefixes() {
    assert_eq!(
        CustodyAck::decode(&raw(Vec::new(), 4, 64)),
        Err(CustodyAckError::Empty)
    );
    let six: Vec<Value> = (1..=6).map(prefix_value).collect();
    assert_eq!(
        CustodyAck::decode(&raw(six, 4, 64)),
        Err(CustodyAckError::TooMany(6))
    );
    assert_eq!(
        CustodyAck::decode(&raw(vec![prefix_value(2), prefix_value(1)], 4, 64)),
        Err(CustodyAckError::Unsorted)
    );
    assert_eq!(
        CustodyAck::decode(&raw(vec![prefix_value(1), prefix_value(1)], 4, 64)),
        Err(CustodyAckError::Unsorted)
    );
}
