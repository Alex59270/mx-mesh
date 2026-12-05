//! Forme canonique de l'opération vue par l'API publique de `mx-core`.

use mx_core::{
    CodecError, DataClass, EntityName, Hlc, NameError, OpId, Operation, OperationError, Priority,
    PublicKey, Value, MAX_PARENTS,
};
use proptest::collection::{btree_set, vec};
use proptest::prelude::*;

/// 2026-01-01T00:00:00Z, compteur 0.
const HLC_2026: u64 = (1_767_225_600_000) << 16;

fn reference_obs() -> Operation {
    Operation::new(
        "/t1/c42/obs/track/7f3a".parse().expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw(HLC_2026),
        PublicKey([0x11; 32]),
        Priority::Routine,
        vec![0x22; 32],
    )
    .expect("obs sans parent")
}

fn reference_state() -> Operation {
    Operation::new(
        "/t1/c42/state/track/7f3a".parse().expect("nom conforme"),
        vec![OpId([0x33; 32])],
        Hlc::from_raw(HLC_2026),
        PublicKey([0x11; 32]),
        Priority::Immediate,
        vec![0x22; 32],
    )
    .expect("state à parents")
}

/// Octets écrits à la main d'après la RFC 8949, indépendamment de l'encodeur.
fn reference_obs_bytes() -> Vec<u8> {
    [
        &[0x88, 0x01, 0x76][..],
        b"/t1/c42/obs/track/7f3a",
        &[0x80],
        &[0x1b, 0x01, 0x9b, 0x76, 0xda, 0xa8, 0x00, 0x00, 0x00],
        &[0x58, 0x20],
        &[0x11; 32],
        &[0x00, 0x00],
        &[0x58, 0x20],
        &[0x22; 32],
    ]
    .concat()
}

fn reference_state_bytes() -> Vec<u8> {
    [
        &[0x88, 0x01, 0x78, 0x18][..],
        b"/t1/c42/state/track/7f3a",
        &[0x81, 0x58, 0x20],
        &[0x33; 32],
        &[0x1b, 0x01, 0x9b, 0x76, 0xda, 0xa8, 0x00, 0x00, 0x00],
        &[0x58, 0x20],
        &[0x11; 32],
        &[0x01, 0x01],
        &[0x58, 0x20],
        &[0x22; 32],
    ]
    .concat()
}

#[test]
fn reference_operations_encode_to_their_committed_bytes() {
    assert_eq!(reference_obs().encode(), reference_obs_bytes());
    assert_eq!(reference_state().encode(), reference_state_bytes());
}

#[test]
fn reference_bytes_decode_to_the_reference_operations() {
    assert_eq!(
        Operation::decode(&reference_obs_bytes()),
        Ok(reference_obs())
    );
    assert_eq!(
        Operation::decode(&reference_state_bytes()),
        Ok(reference_state())
    );
}

/// Toute opération construite, `order` comprise.
fn valid_operation() -> impl Strategy<Value = Operation> {
    operation_of(prop_oneof![
        Just(DataClass::Obs),
        Just(DataClass::State),
        Just(DataClass::Order),
    ])
}

fn name_of(class: DataClass, [theatre, cell, kind, id]: [String; 4]) -> EntityName {
    let label = match class {
        DataClass::Obs => "obs",
        DataClass::State => "state",
        DataClass::Order => "order",
    };
    format!("/{theatre}/{cell}/{label}/{kind}/{id}")
        .parse()
        .expect("nom conforme")
}

fn priorities() -> impl Strategy<Value = Priority> {
    prop_oneof![
        Just(Priority::Routine),
        Just(Priority::Immediate),
        Just(Priority::Flash),
    ]
}

/// Toute opération construite des classes tirées de `class`.
fn operation_of(class: impl Strategy<Value = DataClass>) -> impl Strategy<Value = Operation> {
    let segment = "[a-z0-9_-]{1,7}";
    (
        class,
        [segment, segment, segment, segment],
        btree_set(any::<[u8; 32]>(), 0..4),
        any::<u64>(),
        any::<[u8; 32]>(),
        priorities(),
        vec(any::<u8>(), 0..300),
    )
        .prop_map(
            |(class, segments, parents, hlc, author, priority, payload)| {
                let parents = match class {
                    DataClass::Obs => Vec::new(),
                    DataClass::State | DataClass::Order => parents.into_iter().map(OpId).collect(),
                };
                Operation::new(
                    name_of(class, segments),
                    parents,
                    Hlc::from_raw(hlc),
                    PublicKey(author),
                    priority,
                    payload,
                )
                .expect("opération valide")
            },
        )
}

proptest! {
    #[test]
    fn every_constructed_operation_round_trips(op in valid_operation()) {
        prop_assert_eq!(Operation::decode(&op.encode()), Ok(op));
    }

    #[test]
    fn constructed_parents_are_the_distinct_given_ids_in_strictly_increasing_order(
        ids in vec(0_u8..3, 0..10),
    ) {
        let op = state_with(ids.iter().copied().map(small_id).collect());
        let distinct: std::collections::BTreeSet<_> = ids.into_iter().collect();
        let expected: Vec<_> = distinct.into_iter().map(small_id).collect();
        prop_assert_eq!(op.parents(), &expected[..]);
    }

    #[test]
    fn the_order_of_the_given_parents_changes_nothing(
        ids in vec(0_u8..3, 0..10).prop_flat_map(|ids| (Just(ids.clone()), Just(ids).prop_shuffle())),
    ) {
        let (ids, shuffled) = ids;
        let first = state_with(ids.into_iter().map(small_id).collect());
        let second = state_with(shuffled.into_iter().map(small_id).collect());
        prop_assert_eq!(first.encode(), second.encode());
        prop_assert_eq!(first, second);
    }
}

fn small_id(byte: u8) -> OpId {
    OpId([byte; 32])
}

fn state_with(parents: Vec<OpId>) -> Operation {
    Operation::new(
        "/t1/c42/state/track/7f3a".parse().expect("nom conforme"),
        parents,
        Hlc::from_raw(HLC_2026),
        PublicKey([0x11; 32]),
        Priority::Routine,
        Vec::new(),
    )
    .expect("state à parents")
}

#[test]
fn three_parents_are_constructed_and_four_are_refused() {
    assert_eq!(MAX_PARENTS, 3);
    let ids = |n: u8| (1..=n).map(small_id).collect::<Vec<_>>();
    let state = |parents| {
        Operation::new(
            "/t1/c42/state/track/7f3a".parse().expect("nom conforme"),
            parents,
            Hlc::from_raw(HLC_2026),
            PublicKey([0x11; 32]),
            Priority::Routine,
            Vec::new(),
        )
    };
    assert_eq!(state(ids(3)).map(|op| op.parents().len()), Ok(3));
    assert_eq!(state(ids(4)), Err(OperationError::TooManyParents(4)));
    // Le compte est celui des parents distincts.
    let mut with_duplicate = ids(3);
    with_duplicate.push(small_id(1));
    assert_eq!(state(with_duplicate).map(|op| op.parents().len()), Ok(3));
}

#[test]
fn an_observation_with_parents_is_not_constructed() {
    let obs = |parents: Vec<OpId>| {
        Operation::new(
            "/t1/c42/obs/track/7f3a".parse().expect("nom conforme"),
            parents,
            Hlc::from_raw(HLC_2026),
            PublicKey([0x11; 32]),
            Priority::Routine,
            Vec::new(),
        )
    };
    let refused = Err(OperationError::ObservationWithParents);
    assert_eq!(obs(vec![OpId([1; 32])]), refused);
    assert_eq!(obs(vec![OpId([2; 32]), OpId([1; 32])]), refused);
    assert_eq!(obs(vec![OpId([1; 32]); 2]), refused);
    assert!(obs(Vec::new()).is_ok());
}

#[test]
fn accessors_read_the_constructed_fields() {
    let op = reference_state();
    assert_eq!(op.id().as_str(), "/t1/c42/state/track/7f3a");
    assert_eq!(op.parents(), [OpId([0x33; 32])]);
    assert_eq!(op.hlc(), Hlc::from_raw(HLC_2026));
    assert_eq!(op.author(), PublicKey([0x11; 32]));
    assert_eq!(op.priority(), Priority::Immediate);
    assert_eq!(op.payload(), [0x22; 32]);
}

#[test]
fn the_class_is_read_in_the_name_for_each_class() {
    for (class, label) in [
        (DataClass::Obs, "obs"),
        (DataClass::State, "state"),
        (DataClass::Order, "order"),
    ] {
        let op = Operation::new(
            format!("/t1/c42/{label}/track/7f3a")
                .parse()
                .expect("nom conforme"),
            Vec::new(),
            Hlc::from_raw(HLC_2026),
            PublicKey([0x11; 32]),
            Priority::Routine,
            Vec::new(),
        )
        .expect("sans parent");
        assert_eq!(op.class(), class);
    }
}

/// Les 8 champs de l'opération `state` de référence, pour en fausser un.
fn fields() -> Vec<Value> {
    match Value::decode(&reference_state_bytes()) {
        Ok(Value::Array(fields)) => fields,
        other => panic!("tableau attendu : {other:?}"),
    }
}

/// Opération `state` de référence dont le champ `index` est remplacé.
fn with_field(index: usize, value: Value) -> Vec<u8> {
    let mut fields = fields();
    fields[index] = value;
    Value::Array(fields).encode().expect("peu profond")
}

fn parents(ids: &[u8]) -> Value {
    Value::Array(ids.iter().map(|&b| Value::Bytes(vec![b; 32])).collect())
}

fn text(s: &str) -> Value {
    Value::Text(s.to_owned())
}

#[test]
fn each_broken_rule_is_refused_with_its_error() {
    let cases = [
        (0, Value::Unsigned(0), CodecError::UnsupportedVersion(0)),
        (0, Value::Unsigned(2), CodecError::UnsupportedVersion(2)),
        (0, Value::Unsigned(256), CodecError::UnsupportedVersion(256)),
        (
            1,
            text("t1/c42/state/track/7f3a"),
            CodecError::Name(NameError::MissingLeadingSlash),
        ),
        (
            1,
            text("/t1/c42/state/track"),
            CodecError::Name(NameError::SegmentCount(4)),
        ),
        (2, parents(&[2, 1]), CodecError::UnsortedParents),
        (2, parents(&[1, 1]), CodecError::UnsortedParents),
        (2, parents(&[1, 3, 2]), CodecError::UnsortedParents),
        (
            5,
            Value::Unsigned(0),
            CodecError::ClassMismatch {
                field: DataClass::Obs,
                name: DataClass::State,
            },
        ),
        (5, Value::Unsigned(3), CodecError::UnknownClassCode(3)),
        (5, Value::Unsigned(257), CodecError::UnknownClassCode(257)),
        (6, Value::Unsigned(3), CodecError::UnknownPriorityCode(3)),
        (
            6,
            Value::Unsigned(258),
            CodecError::UnknownPriorityCode(258),
        ),
    ];
    for (index, value, error) in cases {
        let bytes = with_field(index, value);
        assert_eq!(Operation::decode(&bytes), Err(error), "champ {index}");
    }
}

/// Une autre version peut avoir une autre forme : elle se juge avant le reste.
#[test]
fn the_version_is_judged_before_the_other_fields() {
    let mut longer = fields();
    longer[0] = Value::Unsigned(2);
    longer.push(Value::Null);
    let mut other_name = fields();
    other_name[0] = Value::Unsigned(2);
    other_name[1] = text("t1");
    for fields in [longer, other_name, vec![Value::Unsigned(2)]] {
        let bytes = Value::Array(fields).encode().expect("peu profond");
        assert_eq!(
            Operation::decode(&bytes),
            Err(CodecError::UnsupportedVersion(2))
        );
    }
}

#[test]
fn an_observation_with_parents_is_refused() {
    let mut fields = fields();
    fields[1] = text("/t1/c42/obs/track/7f3a");
    fields[5] = Value::Unsigned(0);
    // Triés ou non, les parents d'une obs sont refusés comme tels.
    for ids in [&[1][..], &[2, 1], &[1, 1]] {
        fields[2] = parents(ids);
        let bytes = Value::Array(fields.clone()).encode().expect("peu profond");
        assert_eq!(
            Operation::decode(&bytes),
            Err(CodecError::ObservationWithParents),
            "{ids:?}"
        );
    }
}

#[test]
fn three_parents_are_decoded_and_four_are_refused() {
    let bytes = |ids: &[u8]| with_field(2, parents(ids));
    assert_eq!(
        Operation::decode(&bytes(&[1, 2, 3])).map(|op| op.parents().len()),
        Ok(3)
    );
    assert_eq!(
        Operation::decode(&bytes(&[1, 2, 3, 4])),
        Err(CodecError::TooManyParents(4))
    );
    assert_eq!(
        Operation::decode(&bytes(&[4, 3, 2, 1])),
        Err(CodecError::TooManyParents(4))
    );
}

#[test]
fn a_name_of_41_bytes_is_refused_when_decoding() {
    let name = |len: usize| text(&format!("/{}/c42/state/track/7f3a", "a".repeat(len - 22)));
    let at_limit = with_field(1, name(40));
    assert!(Operation::decode(&at_limit).is_ok());
    assert_eq!(
        Operation::decode(&with_field(1, name(41))),
        Err(CodecError::Name(NameError::TooLong { len: 41 }))
    );
}

/// Fausse l'opération de façon à violer exactement une règle.
fn breaking_one_rule() -> impl Strategy<Value = (Vec<u8>, CodecError)> {
    (
        valid_operation(),
        0..6_usize,
        any::<[u8; 32]>(),
        3..u64::MAX,
        prop_oneof![Just(0), 2..=u64::MAX],
    )
        .prop_map(|(op, rule, parent, code, version)| {
            let encoded = op.encode();
            let Ok(Value::Array(mut fields)) = Value::decode(&encoded) else {
                panic!("tableau attendu");
            };
            let error = match rule {
                0 => {
                    fields[0] = Value::Unsigned(version);
                    CodecError::UnsupportedVersion(version)
                }
                1 => {
                    fields[1] = text(&op.id().as_str()[1..]);
                    CodecError::Name(NameError::MissingLeadingSlash)
                }
                2 => {
                    let field = match op.class() {
                        DataClass::Obs => DataClass::State,
                        DataClass::State => DataClass::Order,
                        DataClass::Order => DataClass::Obs,
                    };
                    fields[5] = Value::Unsigned(field.code().into());
                    CodecError::ClassMismatch {
                        field,
                        name: op.class(),
                    }
                }
                3 => {
                    fields[5] = Value::Unsigned(code);
                    CodecError::UnknownClassCode(code)
                }
                4 => {
                    fields[6] = Value::Unsigned(code);
                    CodecError::UnknownPriorityCode(code)
                }
                _ => {
                    let twice = Value::Bytes(parent.to_vec());
                    fields[2] = Value::Array(vec![twice.clone(), twice]);
                    match op.class() {
                        DataClass::Obs => CodecError::ObservationWithParents,
                        DataClass::State | DataClass::Order => CodecError::UnsortedParents,
                    }
                }
            };
            let bytes = Value::Array(fields).encode().expect("peu profond");
            (bytes, error)
        })
}

proptest! {
    #[test]
    fn more_than_three_distinct_parents_are_refused_whatever_the_way_in(
        ids in btree_set(any::<[u8; 32]>(), 4..9),
        turn in 0_usize..4,
    ) {
        let count = ids.len();
        let mut given: Vec<OpId> = ids.iter().copied().map(OpId).collect();
        given.rotate_left(turn);
        let built = Operation::new(
            "/t1/c42/state/track/7f3a".parse().expect("nom conforme"),
            given,
            Hlc::from_raw(HLC_2026),
            PublicKey([0x11; 32]),
            Priority::Routine,
            Vec::new(),
        );
        prop_assert_eq!(built, Err(OperationError::TooManyParents(count)));
        let wire = ids.into_iter().map(|id| Value::Bytes(id.to_vec())).collect();
        let bytes = with_field(2, Value::Array(wire));
        prop_assert_eq!(Operation::decode(&bytes), Err(CodecError::TooManyParents(count)));
    }

    #[test]
    fn a_name_over_40_bytes_is_refused_when_decoding(extra in 1_usize..30) {
        let len = 40 + extra;
        let name = format!("/{}/c42/state/track/7f3a", "a".repeat(len - 22));
        prop_assert_eq!(name.len(), len);
        let bytes = with_field(1, text(&name));
        prop_assert_eq!(
            Operation::decode(&bytes),
            Err(CodecError::Name(NameError::TooLong { len }))
        );
    }

    #[test]
    fn any_broken_rule_is_refused((bytes, error) in breaking_one_rule()) {
        prop_assert_eq!(Operation::decode(&bytes), Err(error));
    }

    #[test]
    fn unsorted_parents_are_refused(
        ids in btree_set(any::<[u8; 32]>(), 2..=3).prop_map(Vec::from_iter).prop_shuffle(),
    ) {
        prop_assume!(!ids.is_sorted());
        let parents = ids.into_iter().map(|id| Value::Bytes(id.to_vec())).collect();
        let bytes = with_field(2, Value::Array(parents));
        prop_assert_eq!(Operation::decode(&bytes), Err(CodecError::UnsortedParents));
    }

    #[test]
    fn a_longer_head_is_not_canonical(op in valid_operation()) {
        let bytes = op.encode();
        // La version `01`, deuxième octet, réécrite sur deux octets.
        let longer = [&bytes[..1], &[0x18, 0x01], &bytes[2..]].concat();
        prop_assert_eq!(Operation::decode(&longer), Err(CodecError::NonCanonical));
        let indefinite = [&[0x9f], &bytes[1..], &[0xff]].concat();
        prop_assert_eq!(Operation::decode(&indefinite), Err(CodecError::NonCanonical));
        let trailing = [&bytes[..], &[0x00]].concat();
        prop_assert_eq!(Operation::decode(&trailing), Err(CodecError::NonCanonical));
    }

    #[test]
    fn a_truncated_operation_is_refused(op in valid_operation(), cut in any::<prop::sample::Index>()) {
        let bytes = op.encode();
        prop_assert!(Operation::decode(&bytes[..cut.index(bytes.len())]).is_err());
    }

    #[test]
    fn arbitrary_bytes_never_panic(bytes in vec(any::<u8>(), 0..512)) {
        let _ = Operation::decode(&bytes);
    }

    /// Un octet altéré reste le plus souvent proche d'une opération : ce qui se décode
    /// encore n'a que ces octets pour forme.
    #[test]
    fn whatever_decodes_re_encodes_identically(
        op in valid_operation(),
        at in any::<prop::sample::Index>(),
        byte in any::<u8>(),
    ) {
        let mut bytes = op.encode();
        let at = at.index(bytes.len());
        bytes[at] = byte;
        if let Ok(decoded) = Operation::decode(&bytes) {
            prop_assert_eq!(decoded.encode(), bytes);
        }
    }
}

#[test]
fn a_value_of_another_shape_is_malformed() {
    let mut short = fields();
    short.pop();
    let mut long = fields();
    long.push(Value::Null);
    let cases = [
        Value::Null.encode(),
        Value::Array(short).encode(),
        Value::Array(long).encode(),
    ];
    for bytes in cases {
        let bytes = bytes.expect("peu profond");
        assert_eq!(Operation::decode(&bytes), Err(CodecError::Malformed));
    }
    for index in 0..8 {
        let bytes = with_field(index, Value::Null);
        assert_eq!(Operation::decode(&bytes), Err(CodecError::Malformed));
    }
    let short_hash = Value::Bytes(vec![0; 31]);
    for (index, value) in [(2, Value::Array(vec![short_hash.clone()])), (4, short_hash)] {
        let bytes = with_field(index, value);
        assert_eq!(Operation::decode(&bytes), Err(CodecError::Malformed));
    }
}

/// Nom conforme dont un seul segment est faussé, avec l'erreur attendue.
fn almost_conforming_name() -> impl Strategy<Value = (String, NameError)> {
    let segment = "[a-z0-9_-]{1,7}";
    let names = [segment, segment, "obs|state|order", segment, segment];
    let forbidden = any::<char>().prop_filter(
        "caractère refusé",
        |c| !matches!(c, 'a'..='z' | '0'..='9' | '_' | '-' | '/'),
    );
    let bad_character = (names, 0..5_usize, forbidden, any::<prop::sample::Index>()).prop_map(
        |(mut segments, index, character, at)| {
            let at = at.index(segments[index].len() + 1);
            segments[index].insert(at, character);
            let error = NameError::InvalidCharacter { index, character };
            (segments, error)
        },
    );
    let bad_length = (
        names,
        0..5_usize,
        prop_oneof![Just(String::new()), "[a-z0-9_-]{65,80}"],
    )
        .prop_map(|(mut segments, index, wrong)| {
            let len = wrong.len();
            segments[index] = wrong;
            (segments, NameError::SegmentLength { index, len })
        });
    let unknown_class = segment.prop_filter("classe connue", |s| {
        !["obs", "state", "order"].contains(&s.as_str())
    });
    let bad_class = (names, unknown_class).prop_map(|(mut segments, class)| {
        segments[2] = class;
        (segments, NameError::UnknownClass)
    });
    prop_oneof![bad_character, bad_length, bad_class]
        .prop_map(|(segments, error)| (format!("/{}", segments.join("/")), error))
}

proptest! {
    #[test]
    fn a_non_conforming_name_is_refused(name in ".{0,80}") {
        let refused = name.parse::<EntityName>();
        prop_assume!(refused.is_err());
        let bytes = with_field(1, Value::Text(name));
        let expected = refused.map(|_| ()).map_err(CodecError::Name);
        prop_assert_eq!(Operation::decode(&bytes).map(|_| ()), expected);
    }

    #[test]
    fn a_name_with_one_wrong_segment_is_refused((name, error) in almost_conforming_name()) {
        let bytes = with_field(1, Value::Text(name));
        prop_assert_eq!(Operation::decode(&bytes), Err(CodecError::Name(error)));
    }

    #[test]
    fn any_parent_of_an_observation_is_refused(
        op in operation_of(Just(DataClass::Obs)),
        ids in vec(any::<[u8; 32]>(), 1..4),
    ) {
        let encoded = op.encode();
        let Ok(Value::Array(mut fields)) = Value::decode(&encoded) else {
            panic!("tableau attendu");
        };
        let ids = ids.into_iter().map(|id| Value::Bytes(id.to_vec())).collect();
        fields[2] = Value::Array(ids);
        let bytes = Value::Array(fields).encode().expect("peu profond");
        prop_assert_eq!(Operation::decode(&bytes), Err(CodecError::ObservationWithParents));
    }
}
