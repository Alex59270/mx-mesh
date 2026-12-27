//! Contenu d'une observation CoT : encodage figé, aller-retour et refus. Les octets attendus
//! sont calculés hors du crate (têtes CBOR écrites à la main).

use mx_adapter_cot::{
    Altitude, ConnectionId, CotObservation, CotType, DecodeError, Field, FieldError, Latitude,
    Longitude, Precision, Uid, MAX_CONTENT_LEN,
};
use mx_core::{CodecError, UnixMillis, Value};
use proptest::prelude::*;

const E7_LAT: i32 = 900_000_000;
const E7_LON: i32 = 1_800_000_000;

fn sample() -> CotObservation {
    CotObservation {
        uid: Uid::new("u1").expect("UID"),
        connection: ConnectionId::new("tak").expect("connexion"),
        cot_type: CotType::new("a-f-G").expect("type"),
        time: UnixMillis(1_767_225_600_000),
        stale: UnixMillis(1_767_225_660_000),
        lat: Latitude::from_e7(488_566_000).expect("latitude"),
        lon: Longitude::from_e7(-23_522_000).expect("longitude"),
        hae: Some(Altitude::from_cm(3500)),
        ce: None,
        le: Some(Precision::from_cm(250)),
    }
}

/// Les octets de [`sample`], un élément par ligne.
fn sample_bytes() -> Vec<u8> {
    let items: [&[u8]; 12] = [
        &[0x8b],
        &[0x01],
        &[0x62, b'u', b'1'],
        &[0x63, b't', b'a', b'k'],
        &[0x65, b'a', b'-', b'f', b'-', b'G'],
        &[0x1b, 0x00, 0x00, 0x01, 0x9b, 0x76, 0xda, 0xa8, 0x00],
        &[0x1b, 0x00, 0x00, 0x01, 0x9b, 0x76, 0xdb, 0x92, 0x60],
        &[0x1a, 0x1d, 0x1e, 0xec, 0xf0],
        &[0x3a, 0x01, 0x66, 0xea, 0xcf],
        &[0x19, 0x0d, 0xac],
        &[0xf6],
        &[0x18, 0xfa],
    ];
    items.concat()
}

/// Les éléments de [`sample`], pour en altérer un.
fn items() -> Vec<Value> {
    let Ok(Value::Array(items)) = Value::decode(&sample_bytes()) else {
        panic!("tableau attendu");
    };
    items
}

fn decode_with(index: usize, value: Value) -> Result<CotObservation, DecodeError> {
    let mut items = items();
    items[index] = value;
    decode_items(items)
}

fn decode_items(items: Vec<Value>) -> Result<CotObservation, DecodeError> {
    CotObservation::decode(&Value::Array(items).encode().expect("profondeur 1"))
}

fn worst_case() -> CotObservation {
    CotObservation {
        uid: Uid::new(&"u".repeat(64)).expect("UID"),
        connection: ConnectionId::new(&"c".repeat(32)).expect("connexion"),
        cot_type: CotType::new(&"t".repeat(32)).expect("type"),
        time: UnixMillis(u64::MAX),
        stale: UnixMillis(u64::MAX),
        lat: Latitude::from_e7(-E7_LAT).expect("latitude"),
        lon: Longitude::from_e7(-E7_LON).expect("longitude"),
        hae: Some(Altitude::from_cm(i32::MIN)),
        ce: Some(Precision::from_cm(u32::MAX)),
        le: Some(Precision::from_cm(u32::MAX)),
    }
}

#[test]
fn the_encoding_is_frozen() {
    assert_eq!(sample().encode(), Ok(sample_bytes()));
    assert_eq!(CotObservation::decode(&sample_bytes()), Ok(sample()));
}

#[test]
fn the_fuzz_seed_is_a_valid_content() {
    let seed = include_bytes!("../../../fuzz/seeds/cot_content/observation");
    assert_eq!(seed.as_slice(), sample_bytes());
}

#[test]
fn absent_values_are_stored_as_null() {
    let observation = CotObservation {
        hae: None,
        ce: None,
        le: None,
        ..sample()
    };
    let bytes = observation.encode().expect("encodage");
    assert!(bytes.ends_with(&[0xf6, 0xf6, 0xf6]));
    assert_eq!(CotObservation::decode(&bytes), Ok(observation));
}

#[test]
fn the_worst_case_is_179_bytes_and_under_the_limit() {
    let bytes = worst_case().encode().expect("encodage");
    assert_eq!(bytes.len(), 179);
    assert!(bytes.len() <= MAX_CONTENT_LEN);
    assert_eq!(CotObservation::decode(&bytes), Ok(worst_case()));
}

/// Texte de 1 à `max` octets, avec les longueurs où la tête CBOR change.
fn bounded_text(max: usize) -> impl Strategy<Value = String> {
    prop_oneof![
        Just("x".to_owned()),
        Just("x".repeat(max)),
        Just("x".repeat(max.min(23))),
        Just("x".repeat(max.min(24))),
        "\\PC{1,8}".prop_filter("borne en octets", move |text| text.len() <= max),
    ]
}

/// Entiers de `-limit` à `limit`, avec les bornes et les changements de tête CBOR.
fn signed(limit: i32) -> impl Strategy<Value = i32> {
    prop_oneof![
        -limit..=limit,
        prop::sample::select(vec![
            -limit, -257, -256, -255, -25, -24, -23, -1, 0, 23, 24, 255, 256, 65_535, 65_536,
            limit,
        ]),
    ]
}

fn altitude() -> impl Strategy<Value = Option<Altitude>> {
    let cm = prop_oneof![signed(i32::MAX), Just(999_999)];
    prop::option::of(cm.prop_map(Altitude::from_cm))
}

fn precision() -> impl Strategy<Value = Option<Precision>> {
    let cm = prop_oneof![
        any::<u32>(),
        prop::sample::select(vec![0, 23, 24, 255, 256, 999_999, u32::MAX]),
    ];
    prop::option::of(cm.prop_map(Precision::from_cm))
}

fn instant() -> impl Strategy<Value = UnixMillis> {
    prop_oneof![any::<u64>(), Just(0), Just(u64::MAX)].prop_map(UnixMillis)
}

prop_compose! {
    fn observation()(
        uid in bounded_text(64),
        connection in bounded_text(32),
        cot_type in bounded_text(32),
        time in instant(),
        stale in instant(),
        lat in signed(E7_LAT),
        lon in signed(E7_LON),
        hae in altitude(),
        ce in precision(),
        le in precision(),
    ) -> CotObservation {
        CotObservation {
            uid: Uid::new(&uid).expect("UID"),
            connection: ConnectionId::new(&connection).expect("connexion"),
            cot_type: CotType::new(&cot_type).expect("type"),
            time,
            stale,
            lat: Latitude::from_e7(lat).expect("latitude"),
            lon: Longitude::from_e7(lon).expect("longitude"),
            hae,
            ce,
            le,
        }
    }
}

proptest! {
    #[test]
    fn a_content_survives_a_round_trip(observation in observation()) {
        let bytes = observation.encode().expect("encodage");
        prop_assert!(bytes.len() <= 179);
        prop_assert_eq!(CotObservation::decode(&bytes), Ok(observation));
    }

    #[test]
    fn what_decodes_is_the_only_form_of_its_content(
        bytes in prop::collection::vec(any::<u8>(), 0..220),
        index in any::<prop::sample::Index>(),
        byte in any::<u8>(),
    ) {
        let mut altered = sample_bytes();
        let at = index.index(altered.len());
        altered[at] = byte;
        for input in [bytes, altered] {
            if let Ok(observation) = CotObservation::decode(&input) {
                prop_assert_eq!(observation.encode(), Ok(input));
            }
        }
    }
}

#[test]
fn text_fields_hold_1_to_their_maximum_in_bytes() {
    let length = |field, len, max| Err(FieldError::TextLength { field, len, max });
    assert_eq!(
        ConnectionId::new("").map(drop),
        length(Field::Connection, 0, 32)
    );
    assert_eq!(
        ConnectionId::new(&"c".repeat(33)).map(drop),
        length(Field::Connection, 33, 32)
    );
    assert_eq!(
        ConnectionId::new(&"c".repeat(32)).expect("borne").as_str(),
        "c".repeat(32)
    );
    assert_eq!(CotType::new("").map(drop), length(Field::CotType, 0, 32));
    assert_eq!(
        CotType::new(&"t".repeat(33)).map(drop),
        length(Field::CotType, 33, 32)
    );
    assert_eq!(
        CotType::new(&"t".repeat(32)).expect("borne").as_str(),
        "t".repeat(32)
    );
}

#[test]
fn coordinates_stay_on_earth() {
    for edge in [-E7_LAT, E7_LAT] {
        assert_eq!(Latitude::from_e7(edge).map(Latitude::e7), Ok(edge));
        let beyond = edge + edge.signum();
        assert_eq!(Latitude::from_e7(beyond), Err(FieldError::Latitude(beyond)));
    }
    for edge in [-E7_LON, E7_LON] {
        assert_eq!(Longitude::from_e7(edge).map(Longitude::e7), Ok(edge));
        let beyond = edge + edge.signum();
        assert_eq!(
            Longitude::from_e7(beyond),
            Err(FieldError::Longitude(beyond))
        );
    }
}

#[test]
fn a_value_of_999999_cm_is_read_as_a_value_and_not_as_absent() {
    let value = Value::Unsigned(999_999);
    let hae = decode_with(8, value.clone()).map(|read| read.hae.map(Altitude::cm));
    let ce = decode_with(9, value.clone()).map(|read| read.ce.map(Precision::cm));
    let le = decode_with(10, value).map(|read| read.le.map(Precision::cm));
    assert_eq!(hae, Ok(Some(999_999)));
    assert_eq!(ce, Ok(Some(999_999)));
    assert_eq!(le, Ok(Some(999_999)));
}

#[test]
fn every_truncation_is_refused() {
    let bytes = sample_bytes();
    for len in 0..bytes.len() {
        assert!(
            matches!(
                CotObservation::decode(&bytes[..len]),
                Err(DecodeError::Cbor(_))
            ),
            "{len}"
        );
    }
}

#[test]
fn a_content_over_196_bytes_is_refused_before_being_read() {
    assert_eq!(
        CotObservation::decode(&[0; 197]),
        Err(DecodeError::TooLong(197))
    );
    assert!(matches!(
        CotObservation::decode(&[0; 196]),
        Err(DecodeError::Cbor(_))
    ));
}

#[test]
fn a_non_canonical_content_is_refused() {
    let mut trailing = sample_bytes();
    trailing.push(0);
    let mut long_version = sample_bytes();
    long_version.splice(1..2, [0x18, 0x01]);
    for bytes in [trailing, long_version] {
        assert_eq!(
            CotObservation::decode(&bytes),
            Err(DecodeError::Cbor(CodecError::NonCanonical))
        );
    }
}

#[test]
fn an_unknown_version_is_named_whatever_follows_it() {
    assert_eq!(
        decode_with(0, Value::Unsigned(2)),
        Err(DecodeError::UnknownVersion(2))
    );
    assert_eq!(
        decode_items(vec![Value::Unsigned(0)]),
        Err(DecodeError::UnknownVersion(0))
    );
}

#[test]
fn something_else_than_a_versioned_array_is_refused() {
    for bytes in [&[0x01][..], &[0x80], &[0x81, 0x61, b'1']] {
        assert_eq!(
            CotObservation::decode(bytes),
            Err(DecodeError::NotAnObservation),
            "{bytes:?}"
        );
    }
}

#[test]
fn version_1_has_exactly_11_elements() {
    let mut shorter = items();
    shorter.pop();
    assert_eq!(decode_items(shorter), Err(DecodeError::FieldCount(10)));
    let mut longer = items();
    longer.push(Value::Null);
    assert_eq!(decode_items(longer), Err(DecodeError::FieldCount(12)));
}

#[test]
fn every_field_that_is_always_present_refuses_null() {
    for (index, field) in [
        Field::Uid,
        Field::Connection,
        Field::CotType,
        Field::Time,
        Field::Stale,
        Field::Latitude,
        Field::Longitude,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            decode_with(index + 1, Value::Null),
            Err(DecodeError::FieldType(field))
        );
    }
}

/// Ce qui n'est ni `null` ni un entier que le champ peut stocker.
fn neither_null_nor_storable(past_the_end: Value) -> [Value; 3] {
    [
        Value::Text("1".to_owned()),
        Value::Bool(false),
        past_the_end,
    ]
}

#[test]
fn hae_is_null_or_an_integer_and_nothing_else_reads_as_absent() {
    assert_eq!(decode_with(8, Value::Null).map(|read| read.hae), Ok(None));
    for value in neither_null_nor_storable(Value::Unsigned(1 << 31)) {
        assert_eq!(
            decode_with(8, value),
            Err(DecodeError::FieldType(Field::Altitude))
        );
    }
}

#[test]
fn ce_is_null_or_an_integer_and_nothing_else_reads_as_absent() {
    assert_eq!(decode_with(9, Value::Null).map(|read| read.ce), Ok(None));
    for value in neither_null_nor_storable(Value::Unsigned(1 << 32)) {
        assert_eq!(
            decode_with(9, value),
            Err(DecodeError::FieldType(Field::CircularError))
        );
    }
}

#[test]
fn le_is_null_or_an_integer_and_nothing_else_reads_as_absent() {
    assert_eq!(decode_with(10, Value::Null).map(|read| read.le), Ok(None));
    for value in neither_null_nor_storable(Value::Negative(0)) {
        assert_eq!(
            decode_with(10, value),
            Err(DecodeError::FieldType(Field::LinearError))
        );
    }
}

#[test]
fn each_field_refuses_an_integer_it_cannot_store() {
    let two_31 = 1_u64 << 31;
    for (index, value, field) in [
        (4, Value::Negative(0), Field::Time),
        (5, Value::Negative(0), Field::Stale),
        (6, Value::Unsigned(two_31), Field::Latitude),
        (6, Value::Negative(two_31), Field::Latitude),
        (7, Value::Unsigned(two_31), Field::Longitude),
        (8, Value::Unsigned(two_31), Field::Altitude),
        (9, Value::Negative(0), Field::CircularError),
        (10, Value::Unsigned(1 << 32), Field::LinearError),
    ] {
        assert_eq!(
            decode_with(index, value),
            Err(DecodeError::FieldType(field))
        );
    }
}

#[test]
fn a_decoded_field_obeys_the_same_bounds() {
    assert_eq!(
        decode_with(1, Value::Text("u".repeat(65))),
        Err(DecodeError::Field(FieldError::TextLength {
            field: Field::Uid,
            len: 65,
            max: 64
        }))
    );
    assert_eq!(
        decode_with(2, Value::Text(String::new())),
        Err(DecodeError::Field(FieldError::TextLength {
            field: Field::Connection,
            len: 0,
            max: 32
        }))
    );
    assert_eq!(
        decode_with(3, Value::Text("t".repeat(33))),
        Err(DecodeError::Field(FieldError::TextLength {
            field: Field::CotType,
            len: 33,
            max: 32
        }))
    );
    assert_eq!(
        decode_with(6, Value::Unsigned(900_000_001)),
        Err(DecodeError::Field(FieldError::Latitude(900_000_001)))
    );
    // `Negative(n)` vaut -1 - n.
    assert_eq!(
        decode_with(7, Value::Negative(1_800_000_000)),
        Err(DecodeError::Field(FieldError::Longitude(-1_800_000_001)))
    );
}

#[test]
fn a_stale_before_time_is_not_the_codec_s_concern() {
    let observation = CotObservation {
        stale: UnixMillis(0),
        ..sample()
    };
    assert_eq!(
        CotObservation::decode(&observation.encode().expect("encodage")),
        Ok(observation)
    );
}
