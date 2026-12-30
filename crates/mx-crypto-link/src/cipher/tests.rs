use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use snow::params::CipherChoice;
use snow::resolvers::{CryptoResolver, DefaultResolver};

use super::*;

/// Cas 13 et 14 de la spécification de GCM (`McGrew` et Viega), clé et vecteur d'initialisation
/// nuls, soit le nonce 0 de Noise.
const EMPTY_TAG: [u8; 16] = [
    0x53, 0x0f, 0x8a, 0xfb, 0xc7, 0x45, 0x36, 0xb9, 0xa9, 0x63, 0xb4, 0xf1, 0xc4, 0xcb, 0x73, 0x8b,
];
const ZEROS_SEALED: [u8; 32] = [
    0xce, 0xa7, 0x40, 0x3d, 0x4d, 0x60, 0x6b, 0x6e, 0x07, 0x4e, 0xc5, 0xd3, 0xba, 0xf3, 0x9d, 0x18,
    0xd0, 0xd1, 0xc8, 0xa7, 0x99, 0x99, 0x6b, 0xf0, 0x26, 0x5b, 0x98, 0xb5, 0xd4, 0x8a, 0xb9, 0x19,
];

fn ours(key: [u8; 32]) -> Box<dyn Cipher> {
    let mut cipher: Box<dyn Cipher> = Box::new(LinkCipher::default());
    cipher.set(&key);
    cipher
}

/// Le chiffre de `snow` que le lien remplace.
fn former(key: [u8; 32]) -> Box<dyn Cipher> {
    let mut cipher = DefaultResolver
        .resolve_cipher(&CipherChoice::AESGCM)
        .unwrap();
    cipher.set(&key);
    cipher
}

fn seal(cipher: &dyn Cipher, nonce: u64, aad: &[u8], plain: &[u8]) -> Vec<u8> {
    let mut out = vec![0; plain.len() + 16];
    assert_eq!(cipher.encrypt(nonce, aad, plain, &mut out), out.len());
    out
}

fn open(
    cipher: &dyn Cipher,
    nonce: u64,
    aad: &[u8],
    sealed: &[u8],
) -> Result<Vec<u8>, snow::Error> {
    let mut out = vec![0; sealed.len().saturating_sub(16)];
    let len = cipher.decrypt(nonce, aad, sealed, &mut out)?;
    assert_eq!(len, out.len());
    Ok(out)
}

#[test]
fn the_published_aes_256_gcm_vectors_are_reproduced() {
    let cipher = ours([0; 32]);
    assert_eq!(seal(&*cipher, 0, &[], &[]), EMPTY_TAG);
    assert_eq!(seal(&*cipher, 0, &[], &[0; 16]), ZEROS_SEALED);
    assert_eq!(open(&*cipher, 0, &[], &ZEROS_SEALED), Ok(vec![0; 16]));
}

#[test]
fn what_one_cipher_seals_the_former_one_of_snow_reads_and_the_reverse() {
    let key = core::array::from_fn(|at| u8::try_from(at).unwrap() + 1);
    let (new, old) = (ours(key), former(key));
    for nonce in [0, 1, 0x0102_0304_0506_0708, u64::MAX - 1] {
        for len in [0_usize, 1, 15, 16, 17, 200, 65_519] {
            let plain: Vec<u8> = (0..len).map(|at| at.to_le_bytes()[0]).collect();
            for aad in [&[][..], &[4], &[7; 32]] {
                let sealed = seal(&*new, nonce, aad, &plain);
                assert_eq!(sealed, seal(&*old, nonce, aad, &plain), "{nonce} {len}");
                assert_eq!(open(&*old, nonce, aad, &sealed).as_ref(), Ok(&plain));
                assert_eq!(open(&*new, nonce, aad, &sealed).as_ref(), Ok(&plain));
            }
        }
    }
    assert_eq!(new.name(), old.name());
}

#[test]
fn an_altered_or_truncated_frame_and_a_short_output_are_refused_without_panic() {
    let cipher = ours([9; 32]);
    let sealed = seal(&*cipher, 5, &[4], b"position");
    for at in 0..sealed.len() {
        let mut altered = sealed.clone();
        altered[at] ^= 1;
        assert_eq!(open(&*cipher, 5, &[4], &altered), Err(snow::Error::Decrypt));
    }
    assert_eq!(open(&*cipher, 6, &[4], &sealed), Err(snow::Error::Decrypt));
    assert_eq!(open(&*cipher, 5, &[5], &sealed), Err(snow::Error::Decrypt));
    let mut out = [0; 8];
    assert_eq!(
        cipher.decrypt(5, &[4], &sealed[..15], &mut out),
        Err(snow::Error::Decrypt)
    );
    assert_eq!(
        cipher.decrypt(5, &[4], &sealed, &mut out[..7]),
        Err(snow::Error::Decrypt)
    );
    // Une sortie trop courte pour le texte chiffré ou pour le sceau : rien n'est écrit.
    for len in [7, 8, 23] {
        let mut out = vec![0; len];
        assert_eq!(cipher.encrypt(5, &[4], b"position", &mut out), 0, "{len}");
        assert_eq!(out, vec![0; len], "{len}");
    }
}
