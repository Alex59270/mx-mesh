//! Le contrat figé de `mx-ports` (D-031, D-045), vu par son API publique.

use std::error::Error;

use mx_core::{PublicKey, Signature};
use mx_ports::{ReconcileError, Signer, StoreError, TransportError};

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

#[test]
fn every_port_error_is_a_std_error() {
    fn assert_error<E: Error + Send + Sync + 'static>() {}
    assert_error::<StoreError>();
    assert_error::<TransportError>();
    assert_error::<ReconcileError>();
}

#[test]
fn port_errors_have_a_message_and_keep_their_cause() {
    let backend = StoreError::Backend("disque plein".into());
    assert!(backend.to_string().contains("disque plein"));
    assert!(!StoreError::Corrupted.to_string().is_empty());

    let too_large = TransportError::FrameTooLarge { len: 300, max: 200 }.to_string();
    assert!(too_large.contains("300") && too_large.contains("200"));

    let reconcile = ReconcileError::Store(backend.clone());
    let cause = reconcile.source().expect("cause du stockage");
    assert_eq!(cause.to_string(), backend.to_string());
}
