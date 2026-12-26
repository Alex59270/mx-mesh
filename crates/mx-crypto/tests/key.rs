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

/// Le contrôle de référence : la forme canonique est celle que rend la recompression.
fn refusal_by_recompression(key: PublicKey) -> Option<KeyError> {
    let Ok(parsed) = VerifyingKey::from_bytes(&key.0) else {
        return Some(KeyError::Invalid(key));
    };
    if parsed.is_weak() {
        return Some(KeyError::Weak(key));
    }
    (parsed.to_edwards().compress().to_bytes() != key.0).then_some(KeyError::NonCanonical(key))
}

/// Les 32 octets petit-boutistes `low`, trente fois `0xff`, `0x7f` : `y = p + (low - 0xed)`.
fn around_p(low: u8, sign: bool) -> [u8; 32] {
    let mut bytes = [0xff; 32];
    bytes[0] = low;
    bytes[31] = if sign { 0xff } else { 0x7f };
    bytes
}

fn small_y(y: u8, sign: bool) -> [u8; 32] {
    let mut bytes = [0; 32];
    bytes[0] = y;
    bytes[31] = if sign { 0x80 } else { 0 };
    bytes
}

fn assert_same_refusal(bytes: [u8; 32]) -> Option<KeyError> {
    let key = PublicKey(bytes);
    let refusal = UsableKey::try_from(key).err();
    assert_eq!(refusal, refusal_by_recompression(key), "clé {key:?}");
    refusal
}

#[test]
fn every_y_from_p_minus_19_to_the_255_bit_limit_is_judged_as_by_recompression() {
    let mut accepted_below_p = 0;
    let mut non_canonical_from_p = 0;
    for sign in [false, true] {
        for low in 0xda..=0xff {
            let refusal = assert_same_refusal(around_p(low, sign));
            if low < 0xed {
                accepted_below_p += u32::from(refusal.is_none());
                assert!(!matches!(refusal, Some(KeyError::NonCanonical(_))));
            } else {
                assert!(refusal.is_some());
                non_canonical_from_p +=
                    u32::from(matches!(refusal, Some(KeyError::NonCanonical(_))));
            }
        }
    }
    assert!(accepted_below_p > 0);
    assert!(non_canonical_from_p > 0);
}

#[test]
fn every_small_y_is_judged_as_by_recompression_with_either_sign_bit() {
    for sign in [false, true] {
        for y in 0..19 {
            assert_same_refusal(small_y(y, sign));
        }
    }
}

#[test]
fn a_y_just_under_p_through_any_single_byte_is_judged_as_by_recompression() {
    let mut accepted = 0;
    for index in 1..32 {
        for low in [0xed, 0xff] {
            let mut bytes = around_p(low, false);
            bytes[index] -= 1;
            let refusal = assert_same_refusal(bytes);
            assert!(!matches!(refusal, Some(KeyError::NonCanonical(_))));
            accepted += u32::from(refusal.is_none());
        }
    }
    assert!(accepted > 0);
}

/// `x = 0` impose `y = 1` ou `y = p - 1`, les points d'ordre 1 et 2.
#[test]
fn every_encoding_with_x_zero_is_refused_as_weak() {
    let y_one = |sign| small_y(1, sign);
    let y_one_aliased = |sign| around_p(0xee, sign);
    let y_minus_one = |sign| around_p(0xec, sign);
    for sign in [false, true] {
        for bytes in [y_one(sign), y_one_aliased(sign), y_minus_one(sign)] {
            assert_eq!(
                UsableKey::try_from(PublicKey(bytes)).err(),
                Some(KeyError::Weak(PublicKey(bytes)))
            );
        }
    }
}

proptest! {
    #[test]
    fn any_bytes_are_judged_as_by_recompression(
        bytes in proptest::array::uniform32(any::<u8>())
    ) {
        let key = PublicKey(bytes);
        prop_assert_eq!(UsableKey::try_from(key).err(), refusal_by_recompression(key));
    }

    #[test]
    fn bytes_near_p_are_judged_as_by_recompression(
        low in any::<u8>(), index in 1usize..32, byte in prop_oneof![Just(0xffu8), any::<u8>()],
        sign in any::<bool>()
    ) {
        let mut bytes = around_p(low, sign);
        bytes[index] = byte;
        let key = PublicKey(bytes);
        prop_assert_eq!(UsableKey::try_from(key).err(), refusal_by_recompression(key));
    }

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
