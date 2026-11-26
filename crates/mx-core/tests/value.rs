//! Valeurs génériques canoniques vues par l'API publique de `mx-core` (D-021).

use mx_core::{CodecError, Map, Value, MAX_VALUE_DEPTH};
use proptest::prelude::*;

/// Vecteurs de la RFC 8949, annexe A.
#[test]
fn scalars_encode_in_their_shortest_form() {
    let cases: [(Value, &[u8]); 12] = [
        (Value::Unsigned(0), &[0x00]),
        (Value::Unsigned(23), &[0x17]),
        (Value::Unsigned(24), &[0x18, 0x18]),
        (Value::Unsigned(1_000_000), &[0x1a, 0x00, 0x0f, 0x42, 0x40]),
        (
            Value::Unsigned(u64::MAX),
            &[0x1b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
        ),
        // `Negative(n)` vaut -1 - n.
        (Value::Negative(0), &[0x20]),
        (Value::Negative(999), &[0x39, 0x03, 0xe7]),
        (
            Value::Negative(u64::MAX),
            &[0x3b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
        ),
        (Value::Bytes(vec![1, 2, 3, 4]), &[0x44, 1, 2, 3, 4]),
        (Value::Text("IETF".to_owned()), b"\x64IETF"),
        (Value::Bool(true), &[0xf5]),
        (Value::Null, &[0xf6]),
    ];
    for (value, bytes) in cases {
        assert_eq!(value.encode(), bytes, "{value:?}");
    }
}

fn text(s: &str) -> Value {
    Value::Text(s.to_owned())
}

#[test]
fn arrays_encode_with_a_definite_length() {
    let value = Value::Array(vec![
        Value::Unsigned(1),
        Value::Array(vec![Value::Unsigned(2), Value::Unsigned(3)]),
    ]);
    assert_eq!(value.encode(), [0x82, 0x01, 0x82, 0x02, 0x03]);
}

/// Exemple d'ordre de la RFC 8949 §4.2.1 : 10, 100, -1, "z", "aa", [100], [-1], false.
#[test]
fn map_keys_are_sorted_by_their_encoding() {
    let keys = [
        Value::Unsigned(10),
        Value::Unsigned(100),
        Value::Negative(0),
        text("z"),
        text("aa"),
        Value::Array(vec![Value::Unsigned(100)]),
        Value::Array(vec![Value::Negative(0)]),
        Value::Bool(false),
    ];
    let map: Map = keys
        .iter()
        .rev()
        .map(|k| (k.clone(), Value::Null))
        .collect();

    let mut expected = vec![0xa8];
    for key in &keys {
        expected.extend(key.encode());
        expected.push(0xf6);
    }
    assert_eq!(Value::Map(map).encode(), expected);
}

#[test]
fn inserting_an_existing_key_replaces_its_value() {
    let mut map = Map::new();
    assert!(map.is_empty());
    assert_eq!(map.insert(text("a"), Value::Unsigned(1)), None);
    assert_eq!(
        map.insert(text("a"), Value::Unsigned(2)),
        Some(Value::Unsigned(1))
    );
    assert_eq!(map.len(), 1);
    assert_eq!(map.get(&text("a")), Some(&Value::Unsigned(2)));
    assert_eq!(map.get(&text("b")), None);
}

/// Valeurs quelconques, imbriquées sur quelques niveaux.
fn value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        any::<u64>().prop_map(Value::Unsigned),
        any::<u64>().prop_map(Value::Negative),
        proptest::collection::vec(any::<u8>(), 0..40).prop_map(Value::Bytes),
        ".{0,30}".prop_map(Value::Text),
        any::<bool>().prop_map(Value::Bool),
        Just(Value::Null),
    ];
    leaf.prop_recursive(4, 64, 8, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..8).prop_map(Value::Array),
            proptest::collection::vec((inner.clone(), inner), 0..8)
                .prop_map(|entries| Value::Map(entries.into_iter().collect())),
        ]
    })
}

/// Entrées d'une map, dans leur ordre d'insertion.
type Entries = Vec<(Value, Value)>;

/// Des entrées à clés distinctes, et les mêmes dans un autre ordre.
fn two_orders() -> impl Strategy<Value = (Entries, Entries)> {
    proptest::collection::vec((value(), value()), 0..16).prop_flat_map(|entries| {
        // Une clé répétée garderait la dernière valeur insérée : on la retire avant de
        // mélanger.
        let mut distinct = Entries::new();
        for (key, value) in entries {
            if distinct.iter().all(|(k, _)| *k != key) {
                distinct.push((key, value));
            }
        }
        (Just(distinct.clone()), Just(distinct).prop_shuffle())
    })
}

proptest! {
    #[test]
    fn insertion_order_does_not_change_the_bytes((first, second) in two_orders()) {
        let first: Map = first.into_iter().collect();
        let second: Map = second.into_iter().collect();
        prop_assert_eq!(Value::Map(first).encode(), Value::Map(second).encode());
    }

    #[test]
    fn decoding_gives_back_the_encoded_value(value in value()) {
        prop_assert_eq!(Value::decode(&value.encode()), Ok(value));
    }
}

/// La même tête CBOR avec un argument codé sur plus d'octets que nécessaire.
/// `extra` choisit de combien d'octets, parmi les largeurs plus grandes.
fn widen_head(encoded: &[u8], extra: prop::sample::Index) -> Vec<u8> {
    let (major, info) = (encoded[0] & 0xe0, encoded[0] & 0x1f);
    let width = match info {
        0..=23 => 0,
        _ => 1 << (info - 24),
    };
    let argument = match width {
        0 => u64::from(info),
        _ => encoded[1..=width]
            .iter()
            .fold(0, |n, &b| n << 8 | u64::from(b)),
    };
    let wider: Vec<usize> = [1, 2, 4, 8].into_iter().filter(|&w| w > width).collect();
    let new_width = wider[extra.index(wider.len())];
    let mut bytes = vec![major | (24 + new_width.trailing_zeros() as u8)];
    bytes.extend(&argument.to_be_bytes()[8 - new_width..]);
    bytes.extend(&encoded[1 + width..]);
    bytes
}

/// Entier, longueur ou compte d'une taille non minimale.
fn non_minimal_head() -> impl Strategy<Value = Vec<u8>> {
    (value(), any::<prop::sample::Index>())
        .prop_map(|(value, extra)| (value.encode(), extra))
        // Seuls les types majeurs 0 à 5 ont un argument ; pas sur 8 octets déjà.
        .prop_filter("tête à élargir", |(bytes, _)| {
            bytes[0] >> 5 <= 5 && bytes[0] & 0x1f != 27
        })
        .prop_map(|(bytes, extra)| widen_head(&bytes, extra))
}

/// Map dont les clés ne sont pas dans l'ordre de leurs encodages.
fn unsorted_map() -> impl Strategy<Value = Vec<u8>> {
    proptest::collection::btree_set(any::<u64>(), 2..8)
        .prop_flat_map(|keys| {
            let keys: Vec<u64> = keys.into_iter().collect();
            Just(keys).prop_shuffle()
        })
        .prop_filter("déjà triées", |keys| !keys.is_sorted())
        .prop_map(|keys| {
            let mut bytes = vec![0xa0 | keys.len() as u8];
            for key in keys {
                bytes.extend(Value::Unsigned(key).encode());
                bytes.push(0xf6);
            }
            bytes
        })
}

/// Suite d'octets, texte, tableau ou map de longueur indéfinie.
fn indefinite_length() -> impl Strategy<Value = Vec<u8>> {
    let chunks = proptest::collection::vec(0..4_usize, 0..4);
    (2..=5_u8, chunks).prop_map(|(major, chunks)| {
        let mut bytes = vec![major << 5 | 31];
        for len in chunks {
            match major {
                2 => bytes.extend(Value::Bytes(vec![0; len]).encode()),
                3 => bytes.extend(text(&"a".repeat(len)).encode()),
                4 => bytes.extend(Value::Unsigned(len as u64).encode()),
                _ => bytes.extend([len as u8, 0xf6]),
            }
        }
        bytes.push(0xff);
        bytes
    })
}

/// Place un élément encodé au fond de quelques tableaux et maps canoniques.
fn nested(item: impl Strategy<Value = Vec<u8>>) -> impl Strategy<Value = Vec<u8>> {
    // `[…]`, `{0: …}`, `{…: null}`.
    let wrappers = proptest::collection::vec(0..3_u8, 0..4);
    (item, wrappers).prop_map(|(mut bytes, wrappers)| {
        for wrapper in wrappers {
            match wrapper {
                0 => bytes.insert(0, 0x81),
                1 => drop(bytes.splice(0..0, [0xa1, 0x00])),
                _ => {
                    bytes.insert(0, 0xa1);
                    bytes.push(0xf6);
                }
            }
        }
        bytes
    })
}

proptest! {
    #[test]
    fn a_non_minimal_size_is_refused(bytes in nested(non_minimal_head())) {
        prop_assert_eq!(Value::decode(&bytes), Err(CodecError::NonCanonical));
    }

    #[test]
    fn unsorted_keys_are_refused(bytes in nested(unsorted_map())) {
        prop_assert_eq!(Value::decode(&bytes), Err(CodecError::NonCanonical));
    }

    #[test]
    fn an_indefinite_length_is_refused(bytes in nested(indefinite_length())) {
        prop_assert_eq!(Value::decode(&bytes), Err(CodecError::NonCanonical));
    }
}

#[track_caller]
fn assert_refused(bytes: &[u8], error: CodecError) {
    assert_eq!(Value::decode(bytes), Err(error), "{bytes:02x?}");
}

#[test]
fn floats_are_refused() {
    // 1.5 sur 16, 32 et 64 bits, seul puis dans un tableau.
    let floats: [&[u8]; 3] = [
        &[0xf9, 0x3e, 0x00],
        &[0xfa, 0x3f, 0xc0, 0x00, 0x00],
        &[0xfb, 0x3f, 0xf8, 0, 0, 0, 0, 0, 0],
    ];
    for float in floats {
        assert_refused(float, CodecError::NonCanonical);
        assert_refused(&[&[0x81], float].concat(), CodecError::NonCanonical);
    }
}

#[test]
fn tags_are_refused() {
    // Étiquette 0 (date en texte), puis étiquette 2 (grand entier) dans une map.
    assert_refused(b"\xc0\x61a", CodecError::NonCanonical);
    assert_refused(&[0xa1, 0x00, 0xc2, 0x41, 0x01], CodecError::NonCanonical);
}

#[test]
fn duplicate_keys_are_refused() {
    // `{1: null, 1: null}`, puis `{1: false, 1: true}`.
    assert_refused(&[0xa2, 0x01, 0xf6, 0x01, 0xf6], CodecError::NonCanonical);
    assert_refused(&[0xa2, 0x01, 0xf4, 0x01, 0xf5], CodecError::NonCanonical);
}

#[test]
fn bytes_that_are_not_one_value_are_refused() {
    // Rien, tête coupée, octets annoncés absents, texte non UTF-8, `undefined`, valeur
    // simple, `break` isolé.
    let cases: [&[u8]; 7] = [
        &[],
        &[0x19, 0x01],
        &[0x42, 0x00],
        &[0x61, 0xff],
        &[0xf7],
        &[0xf0],
        &[0xff],
    ];
    for bytes in cases {
        assert_refused(bytes, CodecError::Malformed);
    }
    // Un octet de trop après une valeur canonique.
    assert_refused(&[0x00, 0x00], CodecError::NonCanonical);
}

#[test]
fn announced_lengths_are_not_trusted() {
    // Tableau, map et suite d'octets de 2⁶⁴ − 1 éléments, sans contenu.
    for head in [0x9b, 0xbb, 0x5b] {
        let mut bytes = vec![head];
        bytes.extend([0xff; 8]);
        assert_refused(&bytes, CodecError::Malformed);
    }
}

proptest! {
    #[test]
    fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..200)) {
        if let Ok(value) = Value::decode(&bytes) {
            prop_assert_eq!(value.encode(), bytes);
        }
    }
}

#[test]
fn nesting_is_bounded() {
    // `depth` tableaux ou maps emboîtés autour de `null`.
    let arrays = |depth| [vec![0x81; depth], vec![0xf6]].concat();
    let maps = |depth| [[0xa1, 0x00].repeat(depth), vec![0xf6]].concat();

    assert!(Value::decode(&arrays(MAX_VALUE_DEPTH)).is_ok());
    assert!(Value::decode(&maps(MAX_VALUE_DEPTH)).is_ok());
    assert_refused(&arrays(MAX_VALUE_DEPTH + 1), CodecError::Malformed);
    assert_refused(&maps(MAX_VALUE_DEPTH + 1), CodecError::Malformed);
    // Sans borne, la pile déborderait.
    assert_refused(&arrays(1_000_000), CodecError::Malformed);
}
