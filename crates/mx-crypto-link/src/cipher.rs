//! Le chiffre que le lien donne à `snow` : son AES-256-GCM, avec une clé effacée à la
//! destruction.

use aes_gcm::aead::inout::InOutBuf;
use aes_gcm::{AeadInOut, Aes256Gcm, KeyInit};
use snow::types::Cipher;
use zeroize::{Zeroize, ZeroizeOnDrop};

pub(crate) const TAG_LEN: usize = 16;

#[derive(Default)]
pub(crate) struct LinkCipher {
    key: [u8; 32],
}

impl LinkCipher {
    /// Reconstruit à chaque trame, comme le fait `snow` ; effacé à sa destruction par la feature
    /// `zeroize` d'`aes-gcm`.
    fn aead(&self) -> Aes256Gcm {
        Aes256Gcm::new((&self.key).into())
    }
}

/// Le nonce AES-GCM de Noise : 4 octets nuls, puis le compteur gros-boutiste.
fn noise_nonce(counter: u64) -> [u8; 12] {
    let mut nonce = [0; 12];
    let (_, position) = nonce.split_at_mut(4);
    position.copy_from_slice(&counter.to_be_bytes());
    nonce
}

impl Drop for LinkCipher {
    fn drop(&mut self) {
        #[cfg(test)]
        let before = self.key;
        self.key.zeroize();
        #[cfg(test)]
        witness::erased(&before, &self.key);
    }
}

impl ZeroizeOnDrop for LinkCipher {}

impl Cipher for LinkCipher {
    fn name(&self) -> &'static str {
        "AESGCM"
    }

    fn set(&mut self, key: &[u8; 32]) {
        #[cfg(test)]
        witness::set(&self.key, key);
        self.key.copy_from_slice(key);
    }

    /// Rend 0, sans rien écrire, si `out` ne contient pas le clair et le sceau : le trait n'a pas
    /// d'erreur ici, et `snow` vérifie la place avant d'appeler.
    fn encrypt(&self, nonce: u64, authtext: &[u8], plaintext: &[u8], out: &mut [u8]) -> usize {
        let Some((body, rest)) = out.split_at_mut_checked(plaintext.len()) else {
            return 0;
        };
        let Some(tag_out) = rest.first_chunk_mut::<TAG_LEN>() else {
            return 0;
        };
        let Ok(buffer) = InOutBuf::new(plaintext, body) else {
            return 0;
        };
        let sealed =
            self.aead()
                .encrypt_inout_detached(&noise_nonce(nonce).into(), authtext, buffer);
        let Ok(tag) = sealed else {
            return 0;
        };
        tag_out.copy_from_slice(&tag);
        plaintext.len().saturating_add(TAG_LEN)
    }

    fn decrypt(
        &self,
        nonce: u64,
        authtext: &[u8],
        ciphertext: &[u8],
        out: &mut [u8],
    ) -> Result<usize, snow::Error> {
        let (message, tag) = ciphertext
            .split_last_chunk::<TAG_LEN>()
            .ok_or(snow::Error::Decrypt)?;
        let body = out.get_mut(..message.len()).ok_or(snow::Error::Decrypt)?;
        let buffer = InOutBuf::new(message, body).map_err(|_| snow::Error::Decrypt)?;
        self.aead()
            .decrypt_inout_detached(&noise_nonce(nonce).into(), authtext, buffer, tag.into())
            .map_err(|_| snow::Error::Decrypt)?;
        Ok(message.len())
    }
}

/// Le témoin des essais : les clés posées dans un [`LinkCipher`] et pas encore effacées, sur le
/// fil d'exécution de l'essai.
#[cfg(test)]
pub(crate) mod witness {
    extern crate std;

    use alloc::vec::Vec;
    use core::cell::RefCell;

    std::thread_local! {
        static HELD: RefCell<Vec<[u8; 32]>> = const { RefCell::new(Vec::new()) };
    }

    pub(crate) fn held() -> Vec<[u8; 32]> {
        HELD.with_borrow(Vec::clone)
    }

    fn forget(key: &[u8; 32]) {
        HELD.with_borrow_mut(|held| {
            if let Some(at) = held.iter().position(|other| other == key) {
                held.swap_remove(at);
            }
        });
    }

    /// Retire `before` si ce qu'il en reste dans le chiffre détruit est nul.
    pub(super) fn erased(before: &[u8; 32], after: &[u8; 32]) {
        if *after == [0; 32] {
            forget(before);
        }
    }

    /// `new` écrase `old` dans le même chiffre.
    pub(super) fn set(old: &[u8; 32], new: &[u8; 32]) {
        forget(old);
        HELD.with_borrow_mut(|held| held.push(*new));
    }
}

#[cfg(test)]
mod tests;
