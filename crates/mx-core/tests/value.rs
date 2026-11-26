//! Valeurs génériques canoniques vues par l'API publique de `mx-core` (D-021).

use mx_core::{Map, Value};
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

/// Des entrées à clés distinctes, et les mêmes dans un autre ordre.
fn two_orders() -> impl Strategy<Value = (Vec<(Value, Value)>, Vec<(Value, Value)>)> {
    proptest::collection::vec((value(), value()), 0..16).prop_flat_map(|entries| {
        // Une clé répétée garderait la dernière valeur insérée : on la retire avant de
        // mélanger.
        let mut distinct: Vec<(Value, Value)> = Vec::new();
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
