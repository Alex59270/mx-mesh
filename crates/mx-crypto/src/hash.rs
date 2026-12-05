use sha2::{Digest, Sha256};

/// SHA-256 de `contexte ‖ données`. Les contextes du format sont des chaînes ASCII dont
/// aucune n'est préfixe d'une autre, ce qui rend la concaténation non ambiguë.
pub(crate) fn domain_hash(context: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new().chain_update(context.as_bytes());
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::SIG_BATCH_ROOT_CONTEXT;
    use crate::merkle::{LEAF_CONTEXT, NODE_CONTEXT};
    use crate::unit::{KEY_NAME_CONTEXT, OP_ID_CONTEXT, SIG_OP_CONTEXT};

    #[test]
    fn no_domain_context_is_a_prefix_of_another() {
        let contexts = [
            OP_ID_CONTEXT.as_bytes(),
            LEAF_CONTEXT.as_bytes(),
            NODE_CONTEXT.as_bytes(),
            SIG_OP_CONTEXT,
            SIG_BATCH_ROOT_CONTEXT,
            KEY_NAME_CONTEXT.as_bytes(),
        ];
        for (at, a) in contexts.iter().enumerate() {
            for (other, b) in contexts.iter().enumerate() {
                assert!(at == other || !b.starts_with(a), "{a:?} préfixe de {b:?}");
            }
        }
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
}
