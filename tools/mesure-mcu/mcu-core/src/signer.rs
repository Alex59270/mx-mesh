use core::sync::atomic::{AtomicUsize, Ordering};

use mx_core::{PublicKey, Signature};
use mx_ports::Signer;

/// Signataire factice : le harnais MCU ne signe jamais d'écriture locale ni d'accusé.
/// Incrémente `calls` si `sign` venait à être appelé, pour prouver l'absence de signature.
#[derive(Debug)]
pub struct CountingSigner<'a> {
    public_key: PublicKey,
    calls: &'a AtomicUsize,
}

impl<'a> CountingSigner<'a> {
    #[must_use]
    pub const fn new(public_key: PublicKey, calls: &'a AtomicUsize) -> Self {
        Self { public_key, calls }
    }
}

impl Signer for CountingSigner<'_> {
    fn public_key(&self) -> PublicKey {
        self.public_key
    }

    fn sign(&self, _msg: &[u8]) -> Signature {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Signature([0; 64])
    }
}

/// Vraie signature Ed25519, comptée comme la factice : lie le code de signature dans le firmware.
#[cfg(feature = "signature")]
#[derive(Debug)]
pub struct Ed25519CountingSigner<'a> {
    inner: mx_crypto::Ed25519Signer,
    calls: &'a AtomicUsize,
}

#[cfg(feature = "signature")]
impl<'a> Ed25519CountingSigner<'a> {
    #[must_use]
    pub fn new(seed: [u8; 32], calls: &'a AtomicUsize) -> Self {
        Self {
            inner: mx_crypto::Ed25519Signer::from_seed(seed),
            calls,
        }
    }
}

#[cfg(feature = "signature")]
impl Signer for Ed25519CountingSigner<'_> {
    fn public_key(&self) -> PublicKey {
        self.inner.public_key()
    }

    fn sign(&self, msg: &[u8]) -> Signature {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.inner.sign(msg)
    }
}
