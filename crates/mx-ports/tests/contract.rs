//! Le contrat figé de `mx-ports` (D-031, D-045), vu par son API publique.

use mx_core::{PublicKey, Signature};
use mx_ports::Signer;

/// Implémentation de test : sa compilation prouve que `Signer` demande ces deux méthodes et
/// aucune autre.
struct FixedSigner;

impl Signer for FixedSigner {
    fn public_key(&self) -> PublicKey {
        PublicKey([5; 32])
    }

    fn sign(&self, _msg: &[u8]) -> Signature {
        Signature([6; 64])
    }
}

#[test]
fn signer_exposes_its_public_key() {
    assert_eq!(FixedSigner.public_key(), PublicKey([5; 32]));
}
