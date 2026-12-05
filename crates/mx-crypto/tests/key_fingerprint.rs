//! Empreinte de clé (D-098) : 8 premiers octets de SHA-256("mx/v1/key-name" ‖ clé).
//! Valeurs recoupées avec `hashlib` de Python.

use mx_core::PublicKey;
use mx_crypto::key_fingerprint;

#[path = "common/hex.rs"]
mod hex;

#[test]
fn the_fingerprint_of_a_key_is_the_first_eight_bytes_of_its_domain_hash() {
    let node = PublicKey(
        hex::hex("8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c")
            .try_into()
            .expect("32 octets"),
    );
    assert_eq!(
        key_fingerprint(&node),
        [0x61, 0x71, 0xa7, 0xaf, 0xa3, 0xe2, 0x22, 0x1c]
    );
    assert_eq!(
        key_fingerprint(&PublicKey([0; 32])),
        [0xca, 0x23, 0x46, 0xea, 0xb8, 0x34, 0x66, 0x8c]
    );
}
