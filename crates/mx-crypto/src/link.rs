//! Attestation de la clé X25519 d'un lien chiffré : clé Ed25519 du nœud (32 o) puis sa
//! signature (64 o) de `"mx/v1/link-x25519" ‖ clé X25519 (32 o)`.

use mx_core::{PublicKey, Signature};
use mx_ports::Signer;

use crate::unit::{KeyError, UsableKey};

const LINK_KEY_CONTEXT: &[u8; 17] = b"mx/v1/link-x25519";

/// Taille d'une attestation de clé de lien.
pub const LINK_ATTESTATION_LEN: usize = 96;

/// Clé publique X25519 dédiée au chiffrement d'un lien.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkPublicKey(pub [u8; 32]);

/// Refus d'une attestation de clé de lien.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LinkAttestationError {
    #[error("attestation de la clé {found:?}, et non de la clé attendue {expected:?}")]
    OtherSigner {
        expected: PublicKey,
        found: PublicKey,
    },
    #[error("clé attendue refusée : {0}")]
    Key(#[from] KeyError),
    #[error("signature de l'attestation de lien invalide")]
    InvalidSignature,
}

fn message(link_key: LinkPublicKey) -> [u8; 49] {
    let mut message = [0; 49];
    let (context, key) = message.split_at_mut(LINK_KEY_CONTEXT.len());
    context.copy_from_slice(LINK_KEY_CONTEXT);
    key.copy_from_slice(&link_key.0);
    message
}

/// Atteste `link_key` avec la clé du signataire local. L'attestation n'expire pas.
#[must_use]
pub fn attest_link_key(
    link_key: LinkPublicKey,
    signer: &impl Signer,
) -> [u8; LINK_ATTESTATION_LEN] {
    let mut attestation = [0; LINK_ATTESTATION_LEN];
    let (key, signature) = attestation.split_at_mut(32);
    key.copy_from_slice(&signer.public_key().0);
    signature.copy_from_slice(&signer.sign(&message(link_key)).0);
    attestation
}

/// Vérifie que `attestation` porte la clé `expected` et qu'elle a signé `link_key`.
///
/// # Errors
///
/// [`LinkAttestationError::OtherSigner`] si la clé écrite n'est pas `expected`,
/// [`LinkAttestationError::Key`] si `expected` est refusée,
/// [`LinkAttestationError::InvalidSignature`] si la signature ne porte pas sur `link_key`.
pub fn verify_link_attestation(
    expected: PublicKey,
    link_key: LinkPublicKey,
    attestation: &[u8; LINK_ATTESTATION_LEN],
) -> Result<(), LinkAttestationError> {
    let mut found = [0; 32];
    let mut signature = [0; 64];
    let (key, signed) = attestation.split_at(32);
    found.copy_from_slice(key);
    signature.copy_from_slice(signed);
    if found != expected.0 {
        let found = PublicKey(found);
        return Err(LinkAttestationError::OtherSigner { expected, found });
    }
    UsableKey::try_from(expected)?
        .verify_strict_bytes(&message(link_key), &Signature(signature))
        .map_err(|()| LinkAttestationError::InvalidSignature)
}
