//! Contrôle de la clé publique : les huit points d'ordre faible et les non-points sont refusés.

use ed25519_dalek::VerifyingKey;
use mx_core::PublicKey;
use mx_crypto::{Ed25519Signer, KeyError, UsableKey};
use mx_ports::Signer;
use proptest::prelude::*;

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

/// `y = 3` écrit canoniquement, puis sous la forme `y + p` (`f0 ff … ff 7f`).
fn y3_keys() -> (PublicKey, PublicKey) {
    let mut canonical = [0; 32];
    canonical[0] = 3;
    let mut aliased = [0xff; 32];
    aliased[0] = 0xf0;
    aliased[31] = 0x7f;
    (PublicKey(canonical), PublicKey(aliased))
}

#[test]
fn a_non_canonical_key_encoding_is_refused_and_the_canonical_one_accepted() {
    let (canonical, aliased) = y3_keys();
    assert!(UsableKey::try_from(canonical).is_ok());
    assert_eq!(
        UsableKey::try_from(aliased).err(),
        Some(KeyError::NonCanonical(aliased))
    );
}

proptest! {
    #[test]
    fn an_accepted_key_is_its_own_canonical_encoding(
        bytes in proptest::array::uniform32(any::<u8>())
    ) {
        if UsableKey::try_from(PublicKey(bytes)).is_ok() {
            let reencoded = VerifyingKey::from_bytes(&bytes)
                .expect("point")
                .to_edwards()
                .compress()
                .to_bytes();
            prop_assert_eq!(reencoded, bytes);
        }
    }

    #[test]
    fn at_most_one_encoding_of_a_point_is_accepted(small in 0u8..19, sign in any::<bool>()) {
        let mut canonical = [0; 32];
        canonical[0] = small;
        let mut aliased = [0xff; 32];
        aliased[0] = 0xed + small;
        aliased[31] = 0x7f;
        if sign {
            canonical[31] |= 0x80;
            aliased[31] |= 0x80;
        }
        let both = UsableKey::try_from(PublicKey(canonical)).is_ok()
            && UsableKey::try_from(PublicKey(aliased)).is_ok();
        prop_assert!(!both);
    }
}

#[test]
fn a_signer_public_key_is_usable() {
    let public = Ed25519Signer::from_seed([0x01; 32]).public_key();
    assert!(UsableKey::try_from(public).is_ok());
}
