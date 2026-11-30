//! Contrôle de la clé publique : les huit points d'ordre faible et les non-points sont refusés.

use mx_core::PublicKey;
use mx_crypto::{Ed25519Signer, KeyError, UsableKey};
use mx_ports::Signer;

const WEAK_KEYS: [&str; 8] = [
    "0100000000000000000000000000000000000000000000000000000000000000",
    "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000080",
    "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
    "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
    "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
    "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85",
];

fn key(hex: &str) -> PublicKey {
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadécimal"))
        .collect();
    PublicKey(bytes.try_into().expect("32 octets"))
}

#[test]
fn the_eight_weak_points_are_refused() {
    for weak in WEAK_KEYS {
        assert_eq!(
            UsableKey::try_from(key(weak)).err(),
            Some(KeyError::Weak(key(weak))),
            "clé {weak}"
        );
    }
}

#[test]
fn a_public_key_that_is_not_a_curve_point_is_refused() {
    let mut not_a_point = [0; 32];
    not_a_point[0] = 2;
    assert_eq!(
        UsableKey::try_from(PublicKey(not_a_point)).err(),
        Some(KeyError::Invalid(PublicKey(not_a_point)))
    );
}

#[test]
fn a_signer_public_key_is_usable() {
    let public = Ed25519Signer::from_seed([0x01; 32]).public_key();
    assert!(UsableKey::try_from(public).is_ok());
}
