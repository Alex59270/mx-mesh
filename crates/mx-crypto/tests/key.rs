//! Contrôle de la clé publique : les huit points d'ordre faible et les non-points sont refusés.

use mx_core::PublicKey;
use mx_crypto::{Ed25519Signer, KeyError, UsableKey};
use mx_ports::Signer;

#[path = "common/hex.rs"]
mod hex;
#[path = "common/weak_keys.rs"]
mod weak_keys;

use weak_keys::weak_keys;

#[test]
fn the_eight_weak_points_are_refused() {
    let weak = weak_keys();
    assert_eq!(weak.len(), 8);
    for key in weak {
        assert_eq!(
            UsableKey::try_from(key).err(),
            Some(KeyError::Weak(key)),
            "clé {key:?}"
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
