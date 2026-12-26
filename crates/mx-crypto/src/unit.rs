use alloc::vec::Vec;

use ed25519_dalek::{Signature as DalekSignature, VerifyingKey};
use mx_core::{
    Attestation, Envelope, OpId, Operation, PublicKey, Signature, VerifiedOp, MAX_BATCH_OPS,
};
use mx_ports::Signer;

pub(crate) const OP_ID_CONTEXT: &str = "mx/v1/op-id";
pub(crate) const SIG_OP_CONTEXT: &[u8] = b"mx/v1/sig-op";

/// Identifiant d'une opération : SHA-256 séparé par domaine de son encodage canonique.
#[must_use]
pub fn op_id(op: &Operation) -> OpId {
    OpId(crate::hash::domain_hash(OP_ID_CONTEXT, &[&op.encode()]))
}

pub(crate) fn signed_message(id: &OpId) -> Vec<u8> {
    [SIG_OP_CONTEXT, &id.0].concat()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SealError {
    #[error("l'auteur de l'opération n'est pas le signataire")]
    AuthorMismatch {
        author: PublicKey,
        signer: PublicKey,
    },
    #[error("lot de {0} opérations, hors de 1 à {MAX_BATCH_OPS}")]
    BatchSize(usize),
    #[error("deux opérations du lot ont le même OpId : {0:?}")]
    DuplicateOpId(OpId),
    #[error("position {position} hors d'un lot de {batch_size} opérations")]
    PositionOutOfBatch { position: u32, batch_size: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    #[error("l'enveloppe n'a pas la forme que cette ouverture traite")]
    UnsupportedForm,
    #[error("lot de {0} opérations, hors de 1 à {MAX_BATCH_OPS}")]
    BatchSize(usize),
    #[error("lot à plusieurs auteurs : {first:?} et {other:?}")]
    MixedAuthors { first: PublicKey, other: PublicKey },
    #[error("deux opérations du lot ont le même OpId : {0:?}")]
    DuplicateOpId(OpId),
    #[error("preuve incohérente : position {position}, lot de {batch_size}, {siblings} frères")]
    InvalidProof {
        position: u32,
        batch_size: u32,
        siblings: usize,
    },
    #[error("clé publique de l'auteur refusée : {0}")]
    Key(#[from] KeyError),
    #[error("signature invalide")]
    InvalidSignature,
}

/// Clé publique lisible et d'ordre non faible. Toute vérification de signature passe par
/// elle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsableKey(VerifyingKey);

/// Refus d'une clé publique par [`UsableKey::try_from`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("clé publique illisible : {0:?}")]
    Invalid(PublicKey),
    #[error("clé publique d'ordre faible : {0:?}")]
    Weak(PublicKey),
    #[error("encodage non canonique de la clé publique : {0:?}")]
    NonCanonical(PublicKey),
}

impl TryFrom<PublicKey> for UsableKey {
    type Error = KeyError;

    fn try_from(key: PublicKey) -> Result<Self, KeyError> {
        let parsed = VerifyingKey::from_bytes(&key.0).map_err(|_| KeyError::Invalid(key))?;
        if parsed.is_weak() {
            return Err(KeyError::Weak(key));
        }
        // Seul autre encodage non canonique que la décompression accepte : `x = 0` avec le bit
        // de signe. Il impose `y = ±1`, des points d'ordre faible, refusés ci-dessus.
        if !is_y_reduced(&key.0) {
            return Err(KeyError::NonCanonical(key));
        }
        Ok(Self(parsed))
    }
}

/// `y < p = 2^255 - 19`, `y` étant les 255 bits de poids faible lus en petit-boutiste.
fn is_y_reduced(encoded: &[u8; 32]) -> bool {
    let [low, middle @ .., high] = encoded;
    *low < 0xed || high & 0x7f != 0x7f || middle.iter().any(|&byte| byte != 0xff)
}

impl UsableKey {
    pub(crate) fn verify_strict_bytes(
        &self,
        message: &[u8],
        signature: &Signature,
    ) -> Result<(), ()> {
        self.0
            .verify_strict(message, &DalekSignature::from_bytes(&signature.0))
            .map_err(|_| ())
    }
}

pub(crate) fn verify_strict(
    author: PublicKey,
    message: &[u8],
    signature: &Signature,
) -> Result<(), OpenError> {
    UsableKey::try_from(author)?
        .verify_strict_bytes(message, signature)
        .map_err(|_| OpenError::InvalidSignature)
}

/// Scelle une opération en enveloppe de forme 0 : signature unitaire de l'`OpId`.
///
/// # Errors
///
/// [`SealError::AuthorMismatch`] si l'auteur de l'opération n'est pas la clé publique du
/// signataire.
pub fn seal(op: &Operation, signer: &impl Signer) -> Result<Envelope, SealError> {
    let (envelope, _) = seal_verified(op.clone(), signer)?;
    Ok(envelope)
}

/// Scelle une opération en enveloppe de forme 0 et rend en même temps la [`VerifiedOp`]
/// correspondante, sans revérifier localement la signature qui vient d'être produite.
///
/// # Errors
///
/// [`SealError::AuthorMismatch`] si l'auteur de l'opération n'est pas la clé publique du
/// signataire.
pub fn seal_verified(
    op: Operation,
    signer: &impl Signer,
) -> Result<(Envelope, VerifiedOp), SealError> {
    let signer_key = signer.public_key();
    if op.author() != signer_key {
        return Err(SealError::AuthorMismatch {
            author: op.author(),
            signer: signer_key,
        });
    }
    let id = op_id(&op);
    let signature = signer.sign(&signed_message(&id));
    let envelope = Envelope::Unit {
        op: op.clone(),
        signature,
    };
    let verified = VerifiedOp::assume_verified(id, op, Attestation::Unit(signature));
    Ok((envelope, verified))
}

/// Ouvre une enveloppe de forme 0 : recalcule l'`OpId` et vérifie strictement la signature
/// sous la clé de l'auteur.
///
/// # Errors
///
/// [`OpenError::UnsupportedForm`] pour un lot ; [`OpenError::Key`] si la clé de l'auteur est refusée ;
/// [`OpenError::InvalidSignature`] si la signature ne porte pas sur `"mx/v1/sig-op" ‖ OpId`.
#[must_use = "une enveloppe non ouverte n'est pas vérifiée"]
pub fn open(envelope: Envelope) -> Result<VerifiedOp, OpenError> {
    let Envelope::Unit { op, signature } = envelope else {
        return Err(OpenError::UnsupportedForm);
    };
    let id = op_id(&op);
    verify_strict(op.author(), &signed_message(&id), &signature)?;
    Ok(VerifiedOp::assume_verified(
        id,
        op,
        Attestation::Unit(signature),
    ))
}

/// Ouvre des enveloppes de forme 0 : un résultat par enveloppe, dans l'ordre d'entrée, chacun
/// celui de [`open`]. Chaque signature est vérifiée strictement, une à une : la vérification
/// groupée d'`ed25519-dalek` accepte des signatures que `verify_strict` refuse (point `R` à
/// composante de torsion).
#[must_use = "les enveloppes non ouvertes ne sont pas vérifiées"]
pub fn open_all(envelopes: Vec<Envelope>) -> Vec<Result<VerifiedOp, OpenError>> {
    envelopes.into_iter().map(open).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Vecteurs 100 à 111 de l'errata de la RFC 8032 (https://www.rfc-editor.org/errata/rfc8032,
    // erratum « Held for Document Update », tiré de « Taming the many EdDSAs »,
    // https://eprint.iacr.org/2020/1244). Octets extraits par programme de la page ; le
    // tableau de l'article n'a pas été lu (403). L'errata ne publie aucun verdict : ceux-ci
    // viennent de la colonne « Dalek strict » du README de
    // https://github.com/novifinancial/ed25519-speccheck, où le vecteur 0 est le test 100.
    // Les causes en commentaire sont la colonne « comment » de ce README, non prouvées ici.
    struct Vector {
        number: u16,
        message: &'static str,
        public_key: &'static str,
        signature: &'static str,
        accepted: bool,
    }

    const VECTORS: [Vector; 12] = [
        // S = 0, A et R d'ordre faible
        Vector {
            number: 100,
            message: "8c93255d71dcab10e8f379c26200f3c7bd5f09d9bc3068d3ef4edeb4853022b6",
            public_key: "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
            signature: "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a0000000000000000000000000000000000000000000000000000000000000000",
            accepted: false,
        },
        // A d'ordre faible seul
        Vector {
            number: 101,
            message: "9bd9f44f4dcc75bd531b56b2cd280b0bb38fc1cd6d1230e14861d861de092e79",
            public_key: "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
            signature: "f7badec5b8abeaf699583992219b7b223f1df3fbbea919844e3f7c554a43dd43a5bb704786be79fc476f91d3f3f89b03984d8068dcf1bb7dfc6637b45450ac04",
            accepted: false,
        },
        // R d'ordre faible seul
        Vector {
            number: 102,
            message: "aebf3f2601a0c8c5d39cc7d8911642f740b78168218da8471772b35f9d35b9ab",
            public_key: "f7badec5b8abeaf699583992219b7b223f1df3fbbea919844e3f7c554a43dd43",
            signature: "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa8c4bd45aecaca5b24fb97bc10ac27ac8751a7dfe1baff8b953ec9f5833ca260e",
            accepted: false,
        },
        // A et R mixtes ; échoue seulement si l'ordre complet est contrôlé
        Vector {
            number: 103,
            message: "9bd9f44f4dcc75bd531b56b2cd280b0bb38fc1cd6d1230e14861d861de092e79",
            public_key: "cdb267ce40c5cd45306fa5d2f29731459387dbf9eb933b7bd5aed9a765b88d4d",
            signature: "9046a64750444938de19f227bb80485e92b83fdb4b6506c160484c016cc1852f87909e14428a7a1d62e9f22f3d3ad7802db02eb2e688b6c52fcd6648a98bd009",
            accepted: true,
        },
        // A et R mixtes ; passe avec cofacteur, échoue sans
        Vector {
            number: 104,
            message: "e47d62c63f830dc7a6851a0b1f33ae4bb2f507fb6cffec4011eaccd55b53f56c",
            public_key: "cdb267ce40c5cd45306fa5d2f29731459387dbf9eb933b7bd5aed9a765b88d4d",
            signature: "160a1cb0dc9c0258cd0a7d23e94d8fa878bcb1925f2c64246b2dee1796bed5125ec6bc982a269b723e0668e540911a9a6a58921d6925e434ab10aa7940551a09",
            accepted: false,
        },
        // échoue en cofacteur si le scalaire de hachage est pré-réduit
        Vector {
            number: 105,
            message: "e47d62c63f830dc7a6851a0b1f33ae4bb2f507fb6cffec4011eaccd55b53f56c",
            public_key: "cdb267ce40c5cd45306fa5d2f29731459387dbf9eb933b7bd5aed9a765b88d4d",
            signature: "21122a84e0b5fca4052f5b1235c80a537878b38f3142356b2c2384ebad4668b7e40bc836dac0f71076f9abe3a53f9c03c1ceeeddb658d0030494ace586687405",
            accepted: false,
        },
        // S > L
        Vector {
            number: 106,
            message: "85e241a07d148b41e47d62c63f830dc7a6851a0b1f33ae4bb2f507fb6cffec40",
            public_key: "442aad9f089ad9e14647b1ef9099a1ff4798d78589e66f28eca69c11f582a623",
            signature: "e96f66be976d82e60150baecff9906684aebb1ef181f67a7189ac78ea23b6c0e547f7690a0e2ddcd04d87dbc3490dc19b3b3052f7ff0538cb68afb369ba3a514",
            accepted: false,
        },
        // S >> L, sans sérialisation canonique
        Vector {
            number: 107,
            message: "85e241a07d148b41e47d62c63f830dc7a6851a0b1f33ae4bb2f507fb6cffec40",
            public_key: "442aad9f089ad9e14647b1ef9099a1ff4798d78589e66f28eca69c11f582a623",
            signature: "8ce5b96c8f26d0ab6c47958c9e68b937104cd36e13c33566acd2fe8d38aa19427e71f98a473474f2f13f06f97c20d58cc3f54b8bd0d272f42b695dd7e89a8c22",
            accepted: false,
        },
        // R non canonique, réduit pour le hachage
        Vector {
            number: 108,
            message: "9bedc267423725d473888631ebf45988bad3db83851ee85c85e241a07d148b41",
            public_key: "f7badec5b8abeaf699583992219b7b223f1df3fbbea919844e3f7c554a43dd43",
            signature: "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff03be9678ac102edcd92b0210bb34d7428d12ffc5df5f37e359941266a4e35f0f",
            accepted: false,
        },
        // R non canonique, non réduit pour le hachage
        Vector {
            number: 109,
            message: "9bedc267423725d473888631ebf45988bad3db83851ee85c85e241a07d148b41",
            public_key: "f7badec5b8abeaf699583992219b7b223f1df3fbbea919844e3f7c554a43dd43",
            signature: "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffca8c5b64cd208982aa38d4936621a4775aa233aa0505711d8fdcfdaa943d4908",
            accepted: false,
        },
        // A non canonique, réduit pour le hachage
        Vector {
            number: 110,
            message: "e96b7021eb39c1a163b6da4e3093dcd3f21387da4cc4572be588fafae23c155b",
            public_key: "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            signature: "a9d55260f765261eb9b84e106f665e00b867287a761990d7135963ee0a7d59dca5bb704786be79fc476f91d3f3f89b03984d8068dcf1bb7dfc6637b45450ac04",
            accepted: false,
        },
        // A non canonique, non réduit pour le hachage
        Vector {
            number: 111,
            message: "39a591f5321bbe07fd5a23dc2f39d025d74526615746727ceefd6e82ae65c06f",
            public_key: "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            signature: "a9d55260f765261eb9b84e106f665e00b867287a761990d7135963ee0a7d59dca5bb704786be79fc476f91d3f3f89b03984d8068dcf1bb7dfc6637b45450ac04",
            accepted: false,
        },
    ];

    fn hex<const N: usize>(text: &str) -> [u8; N] {
        let mut out = [0; N];
        assert_eq!(text.len(), 2 * N, "longueur hexadécimale");
        for (byte, pair) in out.iter_mut().zip(text.as_bytes().chunks(2)) {
            let pair = core::str::from_utf8(pair).expect("ASCII");
            *byte = u8::from_str_radix(pair, 16).expect("hexadécimal");
        }
        out
    }

    fn vector(number: u16) -> &'static Vector {
        VECTORS
            .iter()
            .find(|vector| vector.number == number)
            .expect("vecteur présent")
    }

    fn check(number: u16) {
        let vector = vector(number);
        let result = verify_strict(
            PublicKey(hex(vector.public_key)),
            &hex::<32>(vector.message),
            &Signature(hex(vector.signature)),
        );
        assert_eq!(
            result.is_ok(),
            vector.accepted,
            "vecteur {number} : {result:?}"
        );
    }

    #[test]
    fn the_table_has_vectors_100_to_111_with_the_lengths_and_shared_fields_of_the_errata() {
        let numbers: Vec<u16> = VECTORS.iter().map(|vector| vector.number).collect();
        assert_eq!(numbers, (100..=111).collect::<Vec<u16>>());
        for vector in &VECTORS {
            let _: [u8; 32] = hex(vector.message);
            let _: [u8; 32] = hex(vector.public_key);
            let _: [u8; 64] = hex(vector.signature);
        }
        let r = |number| &vector(number).signature[..64];
        assert_eq!(r(100)[..62], vector(100).public_key[..62]);
        assert_eq!(r(101), vector(102).public_key);
        assert_eq!(r(102), vector(100).public_key);
        assert_eq!(vector(101).message, vector(103).message);
        assert_eq!(vector(103).public_key, vector(104).public_key);
        assert_eq!(vector(104).public_key, vector(105).public_key);
        assert_eq!(vector(104).message, vector(105).message);
        assert_eq!(vector(106).public_key, vector(107).public_key);
        assert_eq!(vector(106).message, vector(107).message);
        assert_eq!(vector(108).public_key, vector(109).public_key);
        assert_eq!(vector(108).message, vector(109).message);
        assert_eq!(r(108), r(109));
        assert_eq!(vector(110).public_key, vector(111).public_key);
        assert_eq!(vector(110).signature, vector(111).signature);
    }

    // `p = 2^255 - 19` s'écrit `ed ff … ff 7f`. Sur l'interface publique, `y = p` et `y = p + 1`
    // sont refusés comme faibles : la borne exacte ne s'observe qu'ici.
    #[test]
    fn y_is_reduced_below_p_only_whatever_the_sign_bit() {
        for high in [0x7f, 0xff] {
            let mut bytes = [0xff; 32];
            bytes[31] = high;
            bytes[0] = 0xec;
            assert!(is_y_reduced(&bytes), "p - 1");
            bytes[0] = 0xed;
            assert!(!is_y_reduced(&bytes), "p");
        }
    }

    #[test]
    fn vector_100() {
        check(100);
    }

    #[test]
    fn vector_101() {
        check(101);
    }

    #[test]
    fn vector_102() {
        check(102);
    }

    #[test]
    fn vector_103() {
        check(103);
    }

    #[test]
    fn vector_104() {
        check(104);
    }

    #[test]
    fn vector_105() {
        check(105);
    }

    #[test]
    fn vector_106() {
        check(106);
    }

    #[test]
    fn vector_107() {
        check(107);
    }

    #[test]
    fn vector_108() {
        check(108);
    }

    #[test]
    fn vector_109() {
        check(109);
    }

    #[test]
    fn vector_110() {
        check(110);
    }

    #[test]
    fn vector_111() {
        check(111);
    }
}
