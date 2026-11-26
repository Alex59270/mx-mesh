//! Valeurs génériques canoniques vues par l'API publique de `mx-core` (D-021).

use mx_core::Value;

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
