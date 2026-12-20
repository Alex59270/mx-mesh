use core::fmt;

use mx_core::PublicKey;
use sha2::{Digest, Sha256};

pub(crate) const KEY_NAME_CONTEXT: &str = "mx/v1/key-name";
pub(crate) const REGISTRY_FP_CONTEXT: &str = "mx/v1/registry-fp";

/// SHA-256 de `contexte ‖ données`. Les contextes du format sont des chaînes ASCII dont
/// aucune n'est préfixe d'une autre, ce qui rend la concaténation non ambiguë.
pub(crate) fn domain_hash(context: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new().chain_update(context.as_bytes());
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// Empreinte d'une clé publique : 8 octets, rendus en 16 hexadécimaux minuscules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyFingerprint([u8; KeyFingerprint::LEN]);

impl KeyFingerprint {
    const LEN: usize = 8;

    /// Lit l'empreinte rendue par [`Display`](fmt::Display) ; `None` pour tout autre texte
    /// (autre longueur, majuscule, caractère non hexadécimal).
    #[must_use]
    pub fn from_hex(text: &str) -> Option<Self> {
        let digits = text.as_bytes();
        if digits.len() != Self::LEN.checked_mul(2)?
            || !digits
                .iter()
                .all(|d| matches!(d, b'0'..=b'9' | b'a'..=b'f'))
        {
            return None;
        }
        let mut bytes = [0; Self::LEN];
        let (pairs, _) = digits.as_chunks::<2>();
        for (byte, pair) in bytes.iter_mut().zip(pairs) {
            *byte = u8::from_str_radix(core::str::from_utf8(pair).ok()?, 16).ok()?;
        }
        Some(Self(bytes))
    }
}

impl fmt::Display for KeyFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// Empreinte de `key` : les 8 premiers octets de SHA-256 de `"mx/v1/key-name" ‖ clé`.
#[must_use]
pub fn key_fingerprint(key: &PublicKey) -> KeyFingerprint {
    let digest = domain_hash(KEY_NAME_CONTEXT, &[&key.0]);
    let mut bytes = [0; KeyFingerprint::LEN];
    for (byte, hashed) in bytes.iter_mut().zip(digest) {
        *byte = hashed;
    }
    KeyFingerprint(bytes)
}

/// SHA-256 des octets d'une enveloppe, sans contexte de domaine : la clé d'une trame en
/// attente, jamais un identifiant d'opération.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EnvelopeDigest([u8; 32]);

impl EnvelopeDigest {
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Empreinte des octets d'une enveloppe, tels qu'ils sont reçus.
#[must_use]
pub fn envelope_digest(bytes: &[u8]) -> EnvelopeDigest {
    EnvelopeDigest(Sha256::digest(bytes).into())
}

/// Empreinte du registre : SHA-256 de `"mx/v1/registry-fp" ‖ encodage canonique`.
#[must_use]
pub fn registry_fingerprint(canonical: &[u8]) -> [u8; 32] {
    domain_hash(REGISTRY_FP_CONTEXT, &[canonical])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::SIG_BATCH_ROOT_CONTEXT;
    use crate::compressed::{AUTHOR_FINGERPRINT_CONTEXT, NAME_ID_CONTEXT};
    use crate::custody::SIG_CUSTODY_CONTEXT;
    use crate::merkle::{LEAF_CONTEXT, NODE_CONTEXT};
    use crate::unit::{OP_ID_CONTEXT, SIG_OP_CONTEXT};

    #[test]
    fn no_domain_context_is_a_prefix_of_another() {
        let contexts = [
            OP_ID_CONTEXT.as_bytes(),
            LEAF_CONTEXT.as_bytes(),
            NODE_CONTEXT.as_bytes(),
            SIG_OP_CONTEXT,
            SIG_BATCH_ROOT_CONTEXT,
            KEY_NAME_CONTEXT.as_bytes(),
            AUTHOR_FINGERPRINT_CONTEXT.as_bytes(),
            NAME_ID_CONTEXT.as_bytes(),
            SIG_CUSTODY_CONTEXT,
            REGISTRY_FP_CONTEXT.as_bytes(),
        ];
        for (at, a) in contexts.iter().enumerate() {
            for (other, b) in contexts.iter().enumerate() {
                assert!(at == other || !b.starts_with(a), "{a:?} préfixe de {b:?}");
            }
        }
    }

    #[test]
    fn the_envelope_digest_is_the_sha256_of_the_bytes() {
        let abc: [u8; 32] = [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
            0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
            0xf2, 0x00, 0x15, 0xad,
        ];
        let empty: [u8; 32] = [
            0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f,
            0xb9, 0x24, 0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b,
            0x78, 0x52, 0xb8, 0x55,
        ];
        assert_eq!(envelope_digest(b"abc").as_bytes(), &abc);
        assert_eq!(envelope_digest(b"").as_bytes(), &empty);
        assert_ne!(envelope_digest(b"abc"), envelope_digest(b"abd"));
    }

    #[test]
    fn the_hash_of_context_and_parts_is_sha256_of_their_concatenation() {
        let expected: [u8; 32] = [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
            0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
            0xf2, 0x00, 0x15, 0xad,
        ];
        assert_eq!(domain_hash("a", &[b"b", b"c"]), expected);
    }

    #[test]
    fn the_registry_fingerprint_hashes_the_context_and_the_canonical_bytes() {
        let expected: [u8; 32] = [
            0x99, 0x7d, 0x08, 0xbd, 0x3d, 0xf7, 0x1c, 0x64, 0x8c, 0xbc, 0x82, 0x5e, 0x06, 0x5e,
            0x86, 0x38, 0xa4, 0x38, 0x62, 0xac, 0x75, 0x2b, 0x45, 0x0f, 0xd9, 0x25, 0x30, 0x3d,
            0x88, 0x72, 0x76, 0x89,
        ];
        assert_eq!(registry_fingerprint(b"abc"), expected);
        assert_ne!(registry_fingerprint(b"abc"), registry_fingerprint(b"abd"));
    }
}
