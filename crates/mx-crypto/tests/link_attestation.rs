#[path = "common/hex.rs"]
mod hex;

use hex::hex;
use mx_core::{PublicKey, Signature};
use mx_crypto::{
    attest_link_key, verify_link_attestation, Ed25519Signer, KeyError, LinkAttestationError,
    LinkPublicKey, LINK_ATTESTATION_LEN,
};
use mx_ports::Signer;

/// Clé X25519 publique de la clé privée `[0x31; 32]`, et attestation de la graine `[0x11; 32]` :
/// calculées par `crates/mx-crypto-link/vecteurs/noise_xx.py`.
const ATTESTATION: &str = "d04ab232742bb4ab3a1368bd4615e4e6d0224ab71a016baf8520a332c9778737\
    7bd9480a25b62f7aeaf729d1d0e2ed1e39eb13e783345ef7faa1d13d78f5b1b2\
    d22649f157732dd065db72d26cf1545352468804bcee148758807f321aad600f";

fn link_key() -> LinkPublicKey {
    LinkPublicKey(hex32(
        "04f5f29162c31a8defa18e6e742224ee806fc1718a278be859ba5620402b8f3a",
    ))
}

fn hex32(text: &str) -> [u8; 32] {
    <[u8; 32]>::try_from(hex(text).as_slice()).unwrap()
}

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

fn attestation() -> [u8; LINK_ATTESTATION_LEN] {
    <[u8; LINK_ATTESTATION_LEN]>::try_from(hex(ATTESTATION).as_slice()).unwrap()
}

#[test]
fn the_attestation_matches_the_reference_vector() {
    assert_eq!(attest_link_key(link_key(), &signer(0x11)), attestation());
}

#[test]
fn an_attestation_of_the_expected_signer_over_this_key_is_accepted() {
    let expected = signer(0x11).public_key();
    assert_eq!(
        verify_link_attestation(expected, link_key(), &attestation()),
        Ok(())
    );
}

#[test]
fn another_signer_than_the_expected_one_is_refused() {
    let expected = signer(0x22).public_key();
    assert_eq!(
        verify_link_attestation(expected, link_key(), &attestation()),
        Err(LinkAttestationError::OtherSigner {
            expected,
            found: signer(0x11).public_key(),
        })
    );
}

#[test]
fn a_changed_signature_or_another_link_key_is_refused() {
    let expected = signer(0x11).public_key();
    for position in [32, 63, 64, 95] {
        let mut changed = attestation();
        changed[position] ^= 1;
        assert_eq!(
            verify_link_attestation(expected, link_key(), &changed),
            Err(LinkAttestationError::InvalidSignature),
            "octet {position}"
        );
    }
    let mut other = link_key();
    other.0[0] ^= 1;
    assert_eq!(
        verify_link_attestation(expected, other, &attestation()),
        Err(LinkAttestationError::InvalidSignature)
    );
}

#[test]
fn a_signature_under_another_context_is_refused() {
    let signer = signer(0x11);
    let mut message = b"mx/v1/link-psk".to_vec();
    message.extend_from_slice(&link_key().0);
    let mut forged = [0; LINK_ATTESTATION_LEN];
    forged[..32].copy_from_slice(&signer.public_key().0);
    let Signature(signature) = signer.sign(&message);
    forged[32..].copy_from_slice(&signature);
    assert_eq!(
        verify_link_attestation(signer.public_key(), link_key(), &forged),
        Err(LinkAttestationError::InvalidSignature)
    );
}

#[test]
fn a_weak_expected_key_is_refused() {
    let weak = PublicKey([0; 32]);
    let mut attestation = attestation();
    attestation[..32].copy_from_slice(&weak.0);
    assert_eq!(
        verify_link_attestation(weak, link_key(), &attestation),
        Err(LinkAttestationError::Key(KeyError::Weak(weak)))
    );
}
