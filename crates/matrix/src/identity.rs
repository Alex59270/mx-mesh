use std::io::Read;
use std::path::Path;

use mx_crypto::Ed25519Signer;

use crate::BuildError;

const SEED_BYTES: usize = 32; // essai

/// Lit la graine Ed25519 de `path` : 32 octets bruts, ni plus ni moins.
pub(crate) fn read(path: &Path) -> Result<Ed25519Signer, BuildError> { // essai
    let unreadable = |error: std::io::Error| BuildError::Identity { // essai
        path: path.to_owned(), // essai
        kind: error.kind(), // essai
    }; // essai
    let file = std::fs::File::open(path).map_err(unreadable)?; // essai
    let mut bytes = Vec::new(); // essai
    // Un octet de plus suffit à refuser un fichier trop long sans le lire en entier.
    let limit = SEED_BYTES as u64 + 1; // essai
    file.take(limit) // essai
        .read_to_end(&mut bytes) // essai
        .map_err(unreadable)?; // essai
    let seed = <[u8; SEED_BYTES]>::try_from(bytes).map_err(|_| BuildError::IdentityLength { // essai
        path: path.to_owned(), // essai
    })?; // essai
    Ok(Ed25519Signer::from_seed(seed)) // essai
} // essai
