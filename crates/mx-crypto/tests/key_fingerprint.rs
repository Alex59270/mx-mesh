//! Empreinte de clé : 8 premiers octets de SHA-256("mx/v1/key-name" ‖ clé), rendue en 16
//! hexadécimaux minuscules. Valeurs recoupées avec `hashlib` de Python.

use mx_core::PublicKey;
use mx_crypto::{key_fingerprint, KeyFingerprint};

#[path = "common/hex.rs"]
mod hex;

fn node() -> PublicKey {
    PublicKey(
        hex::hex("8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c")
            .try_into()
            .expect("32 octets"),
    )
}

#[test]
fn the_fingerprint_of_a_key_is_the_first_eight_bytes_of_its_domain_hash() {
    assert_eq!(key_fingerprint(&node()).to_string(), "6171a7afa3e2221c");
    assert_eq!(
        key_fingerprint(&PublicKey([0; 32])).to_string(),
        "ca2346eab834668c"
    );
}

#[test]
fn a_fingerprint_is_read_back_from_sixteen_lowercase_hexadecimals_only() {
    let expected = key_fingerprint(&node());
    assert_eq!(KeyFingerprint::from_hex("6171a7afa3e2221c"), Some(expected));
    for text in [
        "",
        "6171a7afa3e2221",
        "6171a7afa3e2221c0",
        "6171A7AFA3E2221C",
        "6171a7afa3e2221g",
        "6171a7afa3e2221+",
        "6171a7afa3e222é",
    ] {
        assert_eq!(KeyFingerprint::from_hex(text), None, "texte {text:?}");
    }
}
