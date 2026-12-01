//! Vecteurs 100 à 111 de l'errata de la RFC 8032 : verdict de la règle de vérification de mx.
//!
//! Source des octets : https://www.rfc-editor.org/errata/rfc8032, erratum « Held for
//! Document Update » qui ajoute les « Test 100 » à « Test 111 », tirés de Chalkias, Garillot,
//! Nikolaenko, « Taming the many EdDSAs » (https://eprint.iacr.org/2020/1244). Les octets sont
//! ceux de la page, extraits par programme, jamais retapés.
//!
//! Verdicts attendus : l'errata ne publie aucun verdict (« some of these vectors are not
//! expected to validate »). Ils viennent du tableau de résultats de
//! https://github.com/novifinancial/ed25519-speccheck (README, colonne « Dalek strict », où le
//! vecteur 0 est le test 100, et ainsi de suite jusqu'au vecteur 11, test 111) : seul le
//! vecteur 3, donc le test 103, est accepté. Cette colonne mesure `verify_strict` d'une
//! ancienne version d'ed25519-dalek ; ces tests le vérifient pour la version du dépôt.
//!
//! Règle de mx (D-079, D-083) : clé utilisable (`UsableKey`), puis `verify_strict`.

use ed25519_dalek::{Signature, VerifyingKey};
use mx_core::PublicKey;
use mx_crypto::UsableKey;

#[path = "common/hex.rs"]
mod hex;

use hex::hex;

struct Vector {
    message: &'static str,
    public_key: &'static str,
    signature: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Accepted,
    Refused,
}

fn array<const N: usize>(text: &str) -> [u8; N] {
    hex(text).try_into().expect("longueur")
}

fn verdict(vector: &Vector) -> Verdict {
    let key_bytes: [u8; 32] = array(vector.public_key);
    if UsableKey::try_from(PublicKey(key_bytes)).is_err() {
        return Verdict::Refused;
    }
    let Ok(key) = VerifyingKey::from_bytes(&key_bytes) else {
        return Verdict::Refused;
    };
    let signature = Signature::from_bytes(&array(vector.signature));
    match key.verify_strict(&hex(vector.message), &signature) {
        Ok(()) => Verdict::Accepted,
        Err(_) => Verdict::Refused,
    }
}

fn assert_verdict(vector: &Vector, expected: Verdict) {
    assert_eq!(verdict(vector), expected);
}

#[test]
fn vector_100_small_a_and_small_r_is_refused() {
    assert_verdict(
        &Vector {
            message: "8c93255d71dcab10e8f379c26200f3c7bd5f09d9bc3068d3ef4edeb4853022b6",
            public_key: "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
            signature: "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a0000000000000000000000000000000000000000000000000000000000000000",
        },
        Verdict::Refused,
    );
}

#[test]
fn vector_101_small_a_only_is_refused() {
    assert_verdict(
        &Vector {
            message: "9bd9f44f4dcc75bd531b56b2cd280b0bb38fc1cd6d1230e14861d861de092e79",
            public_key: "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
            signature: "f7badec5b8abeaf699583992219b7b223f1df3fbbea919844e3f7c554a43dd43a5bb704786be79fc476f91d3f3f89b03984d8068dcf1bb7dfc6637b45450ac04",
        },
        Verdict::Refused,
    );
}

#[test]
fn vector_102_small_r_only_is_refused() {
    assert_verdict(
        &Vector {
            message: "aebf3f2601a0c8c5d39cc7d8911642f740b78168218da8471772b35f9d35b9ab",
            public_key: "f7badec5b8abeaf699583992219b7b223f1df3fbbea919844e3f7c554a43dd43",
            signature: "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa8c4bd45aecaca5b24fb97bc10ac27ac8751a7dfe1baff8b953ec9f5833ca260e",
        },
        Verdict::Refused,
    );
}

#[test]
fn vector_103_mixed_a_and_r_is_accepted() {
    assert_verdict(
        &Vector {
            message: "9bd9f44f4dcc75bd531b56b2cd280b0bb38fc1cd6d1230e14861d861de092e79",
            public_key: "cdb267ce40c5cd45306fa5d2f29731459387dbf9eb933b7bd5aed9a765b88d4d",
            signature: "9046a64750444938de19f227bb80485e92b83fdb4b6506c160484c016cc1852f87909e14428a7a1d62e9f22f3d3ad7802db02eb2e688b6c52fcd6648a98bd009",
        },
        Verdict::Accepted,
    );
}

#[test]
fn vector_104_cofactored_equation_only_is_refused() {
    assert_verdict(
        &Vector {
            message: "e47d62c63f830dc7a6851a0b1f33ae4bb2f507fb6cffec4011eaccd55b53f56c",
            public_key: "cdb267ce40c5cd45306fa5d2f29731459387dbf9eb933b7bd5aed9a765b88d4d",
            signature: "160a1cb0dc9c0258cd0a7d23e94d8fa878bcb1925f2c64246b2dee1796bed5125ec6bc982a269b723e0668e540911a9a6a58921d6925e434ab10aa7940551a09",
        },
        Verdict::Refused,
    );
}

#[test]
fn vector_105_prereduced_scalar_is_refused() {
    assert_verdict(
        &Vector {
            message: "e47d62c63f830dc7a6851a0b1f33ae4bb2f507fb6cffec4011eaccd55b53f56c",
            public_key: "cdb267ce40c5cd45306fa5d2f29731459387dbf9eb933b7bd5aed9a765b88d4d",
            signature: "21122a84e0b5fca4052f5b1235c80a537878b38f3142356b2c2384ebad4668b7e40bc836dac0f71076f9abe3a53f9c03c1ceeeddb658d0030494ace586687405",
        },
        Verdict::Refused,
    );
}

#[test]
fn vector_106_s_above_l_is_refused() {
    assert_verdict(
        &Vector {
            message: "85e241a07d148b41e47d62c63f830dc7a6851a0b1f33ae4bb2f507fb6cffec40",
            public_key: "442aad9f089ad9e14647b1ef9099a1ff4798d78589e66f28eca69c11f582a623",
            signature: "e96f66be976d82e60150baecff9906684aebb1ef181f67a7189ac78ea23b6c0e547f7690a0e2ddcd04d87dbc3490dc19b3b3052f7ff0538cb68afb369ba3a514",
        },
        Verdict::Refused,
    );
}

#[test]
fn vector_107_s_far_above_l_is_refused() {
    assert_verdict(
        &Vector {
            message: "85e241a07d148b41e47d62c63f830dc7a6851a0b1f33ae4bb2f507fb6cffec40",
            public_key: "442aad9f089ad9e14647b1ef9099a1ff4798d78589e66f28eca69c11f582a623",
            signature: "8ce5b96c8f26d0ab6c47958c9e68b937104cd36e13c33566acd2fe8d38aa19427e71f98a473474f2f13f06f97c20d58cc3f54b8bd0d272f42b695dd7e89a8c22",
        },
        Verdict::Refused,
    );
}

#[test]
fn vector_108_noncanonical_r_reduced_is_refused() {
    assert_verdict(
        &Vector {
            message: "9bedc267423725d473888631ebf45988bad3db83851ee85c85e241a07d148b41",
            public_key: "f7badec5b8abeaf699583992219b7b223f1df3fbbea919844e3f7c554a43dd43",
            signature: "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff03be9678ac102edcd92b0210bb34d7428d12ffc5df5f37e359941266a4e35f0f",
        },
        Verdict::Refused,
    );
}

#[test]
fn vector_109_noncanonical_r_not_reduced_is_refused() {
    assert_verdict(
        &Vector {
            message: "9bedc267423725d473888631ebf45988bad3db83851ee85c85e241a07d148b41",
            public_key: "f7badec5b8abeaf699583992219b7b223f1df3fbbea919844e3f7c554a43dd43",
            signature: "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffca8c5b64cd208982aa38d4936621a4775aa233aa0505711d8fdcfdaa943d4908",
        },
        Verdict::Refused,
    );
}

#[test]
fn vector_110_noncanonical_a_reduced_is_refused() {
    assert_verdict(
        &Vector {
            message: "e96b7021eb39c1a163b6da4e3093dcd3f21387da4cc4572be588fafae23c155b",
            public_key: "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            signature: "a9d55260f765261eb9b84e106f665e00b867287a761990d7135963ee0a7d59dca5bb704786be79fc476f91d3f3f89b03984d8068dcf1bb7dfc6637b45450ac04",
        },
        Verdict::Refused,
    );
}

#[test]
fn vector_111_noncanonical_a_not_reduced_is_refused() {
    assert_verdict(
        &Vector {
            message: "39a591f5321bbe07fd5a23dc2f39d025d74526615746727ceefd6e82ae65c06f",
            public_key: "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            signature: "a9d55260f765261eb9b84e106f665e00b867287a761990d7135963ee0a7d59dca5bb704786be79fc476f91d3f3f89b03984d8068dcf1bb7dfc6637b45450ac04",
        },
        Verdict::Refused,
    );
}
