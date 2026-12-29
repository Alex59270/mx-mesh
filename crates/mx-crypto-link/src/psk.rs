//! Valeurs de format et clés du mode AEAD-PSK.

use hkdf::Hkdf;
use mx_core::NodeId;
use sha2::Sha256;
use zeroize::{Zeroize, Zeroizing};

/// Valeurs de l'algorithme dans la dérivation ; `0x00` reste inutilisé.
pub(crate) const ALGORITHM_AES_256_GCM: u8 = 0x01;
pub(crate) const ALGORITHM_XCHACHA20_POLY1305: u8 = 0x02;

const DERIVATION_CONTEXT: &[u8] = b"mx/v1/link-psk";

pub(crate) const FIRST_COUNTER: u32 = 0;
pub(crate) const LAST_COUNTER: u32 = u32::MAX;

/// Clé partagée de 32 octets, effacée à la destruction. La copie de l'appelant ne l'est pas.
pub struct Psk(Zeroizing<[u8; 32]>);

impl Psk {
    #[must_use]
    pub fn new(mut bytes: [u8; 32]) -> Self {
        let psk = Self(Zeroizing::new(bytes));
        bytes.zeroize();
        psk
    }
}

impl core::fmt::Debug for Psk {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Psk(..)")
    }
}

/// Numéro, de 0 à 15, que l'opérateur donne à une clé partagée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeyId(u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("numéro de clé hors de 0 à 15")]
pub struct KeyIdOutOfRange;

impl TryFrom<u8> for KeyId {
    type Error = KeyIdOutOfRange;

    fn try_from(number: u8) -> Result<Self, Self::Error> {
        if number > 0x0f {
            return Err(KeyIdOutOfRange);
        }
        Ok(Self(number))
    }
}

impl KeyId {
    #[must_use]
    pub fn get(self) -> u8 {
        self.0
    }
}

/// Octet d'identifiant de clé : poids fort, la clé utilisée ; poids faible, la plus récente que
/// l'émetteur possède.
pub(crate) fn encode_key_octet(used: KeyId, latest: KeyId) -> u8 {
    used.0.wrapping_mul(16).wrapping_add(latest.0)
}

/// La clé utilisée, puis la plus récente.
pub(crate) fn decode_key_octet(octet: u8) -> (KeyId, KeyId) {
    (KeyId(octet.wrapping_shr(4)), KeyId(octet & 0x0f))
}

/// `None` si HKDF refuse la longueur demandée, ce qu'il ne fait pas pour 32 octets.
pub(crate) fn subkey_for(algorithm: u8, psk: &Psk, sender: NodeId) -> Option<Zeroizing<[u8; 32]>> {
    let mut key = Zeroizing::new([0; 32]);
    let info: [&[u8]; 3] = [DERIVATION_CONTEXT, &[algorithm], &sender.0];
    Hkdf::<Sha256>::new(None, psk.0.as_slice())
        .expand_multi_info(&info, key.as_mut_slice())
        .ok()?;
    Some(key)
}

#[cfg(test)]
mod tests {
    use alloc::format;

    use super::*;

    /// La sous-clé du mode AES-256-GCM.
    fn subkey(psk: &Psk, sender: NodeId) -> Option<Zeroizing<[u8; 32]>> {
        subkey_for(ALGORITHM_AES_256_GCM, psk, sender)
    }

    fn id(number: u8) -> KeyId {
        KeyId::try_from(number).unwrap()
    }

    #[test]
    fn a_key_number_holds_on_four_bits() {
        assert_eq!(id(0).get(), 0);
        assert_eq!(id(2).get(), 2);
        assert_eq!(id(15).get(), 15);
        assert_eq!(KeyId::try_from(16), Err(KeyIdOutOfRange));
        assert_eq!(KeyId::try_from(u8::MAX), Err(KeyIdOutOfRange));
    }

    #[test]
    fn the_used_key_is_the_high_half_and_the_latest_the_low_half() {
        assert_eq!(encode_key_octet(id(2), id(9)), 0x29);
        assert_eq!(decode_key_octet(0x29), (id(2), id(9)));
        assert_eq!(decode_key_octet(0xf0), (id(15), id(0)));
    }

    #[test]
    fn the_subkey_matches_the_reference_vector() {
        let mut psk = [0; 32];
        for (slot, value) in psk.iter_mut().zip(0..) {
            *slot = value;
        }
        let expected = [
            0x92, 0xbf, 0x10, 0xa8, 0xa9, 0x57, 0xc7, 0xe0, 0x02, 0x03, 0x7f, 0xf7, 0x74, 0xc9,
            0xfe, 0x75, 0x88, 0xe3, 0xdf, 0xdd, 0x8b, 0xf1, 0xd3, 0x86, 0x49, 0x20, 0x0a, 0x15,
            0xf8, 0x1d, 0xf8, 0xdd,
        ];
        assert_eq!(
            *subkey(&Psk::new(psk), NodeId([0xa1; 32])).unwrap(),
            expected
        );
    }

    #[test]
    fn two_senders_never_share_a_subkey() {
        let psk = Psk::new([7; 32]);
        assert_ne!(
            *subkey(&psk, NodeId([1; 32])).unwrap(),
            *subkey(&psk, NodeId([2; 32])).unwrap()
        );
    }

    #[test]
    fn debug_shows_no_key_byte() {
        assert_eq!(format!("{:?}", Psk::new([7; 32])), "Psk(..)");
    }

    #[test]
    fn the_hash_erases_its_state_when_dropped() {
        fn erases<T: zeroize::ZeroizeOnDrop>() {}
        erases::<Sha256>();
    }

    #[test]
    fn the_cipher_erases_its_key_when_dropped() {
        fn erases<T: zeroize::ZeroizeOnDrop>() {}
        erases::<aes_gcm::Aes256Gcm>();
    }
}
