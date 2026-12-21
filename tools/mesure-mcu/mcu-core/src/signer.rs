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
