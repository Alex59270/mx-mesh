//! Forme compressée d'une enveloppe unitaire : octets sur le fil, décodage et reconstruction
//! de l'opération, vus par l'API publique de `mx-core`.

use mx_core::{
    AuthorFingerprint, CodecError, CompressedUnit, DataClass, EntityName, Hlc, NameRef, OpId,
    Operation, ParentPrefix, Priority, PublicKey, ShortNameId, Signature, Value,
};

const FINGERPRINT: AuthorFingerprint = AuthorFingerprint([0xe2, 0x00, 0xfc, 0x09]);
const AUTHOR: PublicKey = PublicKey([0x11; 32]);

const SHORT: ShortNameId = ShortNameId([0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8]);

fn signature() -> Signature {
    Signature([0x55; 64])
}

fn full(op: &Operation) -> NameRef {
    NameRef::Full(op.id().clone())
}

fn name(text: &str) -> EntityName {
    text.parse().expect("nom")
}

fn state(parents: Vec<OpId>) -> Operation {
    Operation::new(
        "/t1/c42/state/track/7f3a".parse().expect("nom"),
        parents,
        Hlc::from_raw(7),
        AUTHOR,
        Priority::Immediate,
        vec![0x22; 4],
    )
    .expect("au plus 3 parents")
}

#[test]
fn the_prefix_of_an_op_id_is_its_first_sixteen_bytes() {
    let mut bytes = [0; 32];
    for (at, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::try_from(at).expect("petit") + 1;
    }
    assert_eq!(
        OpId(bytes).prefix(),
        ParentPrefix([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16])
    );
}

#[test]
fn compressing_keeps_the_name_and_shortens_the_author_and_the_parents() {
    let parents = vec![OpId([0x33; 32]), OpId([0x44; 32])];
    let op = state(parents);
    let unit = CompressedUnit::new(&op, full(&op), FINGERPRINT, signature());
    assert_eq!(
        unit.name(),
        &NameRef::Full(name("/t1/c42/state/track/7f3a"))
    );
    assert_eq!(unit.class(), DataClass::State);
    assert_eq!(
        unit.parents(),
        [ParentPrefix([0x33; 16]), ParentPrefix([0x44; 16])]
    );
    assert_eq!(unit.author(), FINGERPRINT);
    assert_eq!(unit.priority(), Priority::Immediate);
    assert_eq!(unit.signature(), &signature());
}

#[test]
fn rebuilding_gives_back_the_operation_with_the_resolved_author_and_parents() {
    let parents = vec![OpId([0x33; 32]), OpId([0x44; 32])];
    let op = state(parents.clone());
    let unit = CompressedUnit::new(&op, full(&op), FINGERPRINT, signature());
    assert_eq!(
        unit.rebuild(op.id().clone(), AUTHOR, parents),
        Ok(op.clone())
    );
    let other = PublicKey([0x12; 32]);
    let rebuilt = unit
        .rebuild(op.id().clone(), other, vec![OpId([0x35; 32])])
        .expect("valide");
    assert_eq!(rebuilt.author(), other);
    assert_eq!(rebuilt.parents(), [OpId([0x35; 32])]);
    assert_eq!(rebuilt.payload(), op.payload());
    assert_eq!(rebuilt.hlc(), op.hlc());
    assert_eq!(rebuilt.priority(), op.priority());
}

#[test]
fn a_compressed_unit_gives_its_committed_bytes_and_is_read_back_from_them() {
    let op = state(vec![OpId([0x33; 32])]);
    let unit = CompressedUnit::new(&op, full(&op), FINGERPRINT, signature());
    let committed = concat!(
        "8a01037818", "2f74312f6334322f73746174652f747261636b2f37663361",
        "81", "50", "33333333333333333333333333333333",
        "07", "44e200fc09", "01", "01", "4422222222",
        "5840", "55555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555",
    );
    let bytes: Vec<u8> = (0..committed.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&committed[at..at + 2], 16).expect("hexadécimal"))
        .collect();
    assert_eq!(unit.encode(), bytes);
    assert_eq!(CompressedUnit::decode(&bytes), Ok(unit));
}

fn valid_fields() -> Vec<Value> {
    let name = "/t1/c42/state/track/7f3a";
    vec![
        Value::Unsigned(1),
        Value::Unsigned(3),
        Value::Text(name.to_owned()),
        Value::Array(vec![Value::Bytes(vec![0x33; 16])]),
        Value::Unsigned(7),
        Value::Bytes(vec![0; 4]),
        Value::Unsigned(1),
        Value::Unsigned(1),
        Value::Bytes(vec![0x22; 4]),
        Value::Bytes(vec![0; 64]),
    ]
}

fn decode_fields(fields: Vec<Value>) -> Result<CompressedUnit, CodecError> {
    CompressedUnit::decode(&Value::Array(fields).encode().expect("profondeur"))
}

fn with(at: usize, value: Value) -> Vec<Value> {
    let mut fields = valid_fields();
    fields[at] = value;
    fields
}

fn prefixes(prefixes: Vec<Vec<u8>>) -> Value {
    Value::Array(prefixes.into_iter().map(Value::Bytes).collect())
}

#[test]
fn the_valid_fields_decode() {
    assert!(decode_fields(valid_fields()).is_ok());
}

#[test]
fn up_to_three_strictly_increasing_parents_are_accepted() {
    for count in 0..=3_u8 {
        let list = (1..=count).map(|n| vec![n; 16]).collect();
        let unit = decode_fields(with(3, prefixes(list))).expect("décodage");
        assert_eq!(unit.parents().len(), usize::from(count));
    }
}

#[test]
fn a_malformed_compressed_unit_is_refused_with_a_typed_error() {
    let cases: Vec<(&str, Vec<Value>, CodecError)> = vec![
        (
            "version",
            with(0, Value::Unsigned(2)),
            CodecError::UnsupportedVersion(2),
        ),
        (
            "version illisible",
            with(0, Value::Text(String::new())),
            CodecError::Malformed,
        ),
        (
            "forme",
            with(1, Value::Unsigned(0)),
            CodecError::UnsupportedForm(0),
        ),
        (
            "forme illisible",
            with(1, Value::Null),
            CodecError::Malformed,
        ),
        (
            "préfixe court",
            with(3, prefixes(vec![vec![0x33; 15]])),
            CodecError::Malformed,
        ),
        (
            "préfixe long",
            with(3, prefixes(vec![vec![0x33; 17]])),
            CodecError::Malformed,
        ),
        (
            "préfixe d'un autre type",
            with(3, Value::Array(vec![Value::Unsigned(0)])),
            CodecError::Malformed,
        ),
        (
            "empreinte courte",
            with(5, Value::Bytes(vec![0; 3])),
            CodecError::Malformed,
        ),
        (
            "empreinte longue",
            with(5, Value::Bytes(vec![0; 5])),
            CodecError::Malformed,
        ),
        (
            "signature courte",
            with(9, Value::Bytes(vec![0; 63])),
            CodecError::Malformed,
        ),
        (
            "signature longue",
            with(9, Value::Bytes(vec![0; 65])),
            CodecError::Malformed,
        ),
        (
            "classe fausse",
            with(6, Value::Unsigned(0)),
            CodecError::ClassMismatch {
                field: DataClass::Obs,
                name: DataClass::State,
            },
        ),
        (
            "classe inconnue",
            with(6, Value::Unsigned(9)),
            CodecError::UnknownClassCode(9),
        ),
        (
            "priorité inconnue",
            with(7, Value::Unsigned(9)),
            CodecError::UnknownPriorityCode(9),
        ),
        (
            "quatre parents",
            with(3, prefixes((1..=4).map(|n| vec![n; 16]).collect())),
            CodecError::TooManyParents(4),
        ),
        (
            "parents non triés",
            with(3, prefixes(vec![vec![2; 16], vec![1; 16]])),
            CodecError::UnsortedParents,
        ),
        (
            "parents égaux",
            with(3, prefixes(vec![vec![1; 16], vec![1; 16]])),
            CodecError::UnsortedParents,
        ),
        (
            "texte à la place du contenu",
            with(8, Value::Text(String::new())),
            CodecError::Malformed,
        ),
        (
            "nombre à la place du nom",
            with(2, Value::Unsigned(0)),
            CodecError::Malformed,
        ),
    ];
    for (label, fields, expected) in cases {
        assert_eq!(decode_fields(fields).map(|_| ()), Err(expected), "{label}");
    }

    let mut extra = valid_fields();
    extra.push(Value::Null);
    assert_eq!(decode_fields(extra).map(|_| ()), Err(CodecError::Malformed));
    let mut short = valid_fields();
    short.pop();
    assert_eq!(decode_fields(short).map(|_| ()), Err(CodecError::Malformed));

    let mut obs = with(2, Value::Text("/t1/c42/obs/track/7f3a".to_owned()));
    obs[6] = Value::Unsigned(0);
    assert_eq!(
        decode_fields(obs).map(|_| ()),
        Err(CodecError::ObservationWithParents)
    );

    assert!(matches!(
        decode_fields(with(2, Value::Text("/T1/c42/state/track/7f3a".to_owned()))),
        Err(CodecError::Name(_))
    ));
}

#[test]
fn a_non_canonical_compressed_unit_is_refused() {
    let mut bytes = Value::Array(valid_fields()).encode().expect("profondeur");
    bytes.push(0);
    assert_eq!(
        CompressedUnit::decode(&bytes).map(|_| ()),
        Err(CodecError::NonCanonical)
    );
    assert_eq!(
        CompressedUnit::decode(&[]).map(|_| ()),
        Err(CodecError::Malformed)
    );
}

#[test]
fn a_short_name_unit_keeps_the_class_and_rebuilds_with_the_resolved_name() {
    let op = state(vec![OpId([0x33; 32])]);
    let unit = CompressedUnit::new(&op, NameRef::Short(SHORT), FINGERPRINT, signature());
    assert_eq!(unit.name(), &NameRef::Short(SHORT));
    assert_eq!(unit.class(), DataClass::State);
    assert_eq!(
        unit.rebuild(op.id().clone(), AUTHOR, vec![OpId([0x33; 32])]),
        Ok(op)
    );
}

#[test]
fn a_short_name_unit_gives_its_committed_bytes_and_is_read_back_from_them() {
    let op = state(vec![OpId([0x33; 32])]);
    let unit = CompressedUnit::new(&op, NameRef::Short(SHORT), FINGERPRINT, signature());
    let committed = concat!(
        "8a0103", "48a1a2a3a4a5a6a7a8",
        "81", "50", "33333333333333333333333333333333",
        "07", "44e200fc09", "01", "01", "4422222222",
        "5840", "55555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555555",
    );
    let bytes: Vec<u8> = (0..committed.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&committed[at..at + 2], 16).expect("hexadécimal"))
        .collect();
    assert_eq!(unit.encode(), bytes);
    assert_eq!(CompressedUnit::decode(&bytes), Ok(unit));
}

#[test]
fn a_short_name_of_another_length_is_refused() {
    for len in [0, 7, 9, 32] {
        assert_eq!(
            decode_fields(with(2, Value::Bytes(vec![0xa1; len]))).map(|_| ()),
            Err(CodecError::Malformed),
            "{len} octets"
        );
    }
}

#[test]
fn the_rules_that_do_not_need_the_name_still_hold_with_a_short_name() {
    let short = |at: usize, value: Value| {
        let mut fields = with(2, Value::Bytes(vec![0xa1; 8]));
        fields[at] = value;
        decode_fields(fields).map(|_| ())
    };
    assert_eq!(
        short(6, Value::Unsigned(9)),
        Err(CodecError::UnknownClassCode(9))
    );
    assert_eq!(
        short(6, Value::Unsigned(0)),
        Err(CodecError::ObservationWithParents)
    );
    assert_eq!(
        short(3, prefixes((1..=4).map(|n| vec![n; 16]).collect())),
        Err(CodecError::TooManyParents(4))
    );
    assert_eq!(
        short(3, prefixes(vec![vec![2; 16], vec![1; 16]])),
        Err(CodecError::UnsortedParents)
    );
    assert_eq!(
        short(3, prefixes(vec![vec![1; 16], vec![1; 16]])),
        Err(CodecError::UnsortedParents)
    );
    let obs = decode_fields({
        let mut fields = with(2, Value::Bytes(vec![0xa1; 8]));
        fields[3] = prefixes(Vec::new());
        fields[6] = Value::Unsigned(0);
        fields
    })
    .expect("obs sans parent");
    assert_eq!(obs.class(), DataClass::Obs);
}
