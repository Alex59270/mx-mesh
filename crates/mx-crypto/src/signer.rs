use ed25519_dalek::{Signer as _, SigningKey};
use mx_core::{PublicKey, Signature};
use mx_ports::Signer;

/// Signataire Ed25519 du nœud local, construit depuis une graine de 32 octets.
///
/// La graine est la seule source de la clé : rien n'est tiré du système.
#[derive(Debug)]
pub struct Ed25519Signer {
    key: SigningKey,
}

impl Ed25519Signer {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            key: SigningKey::from_bytes(&seed),
        }
    }
}

impl Signer for Ed25519Signer {
    fn public_key(&self) -> PublicKey {
        PublicKey(self.key.verifying_key().to_bytes())
    }

    fn sign(&self, msg: &[u8]) -> Signature {
        Signature(self.key.sign(msg).to_bytes())
    }
}
