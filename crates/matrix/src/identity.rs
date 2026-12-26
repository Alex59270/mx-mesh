use std::io::Read;
use std::path::Path;

use mx_crypto::Ed25519Signer;

use crate::BuildError;

const SEED_BYTES: usize = 32;

/// Lit la graine Ed25519 de `path` : 32 octets bruts, ni plus ni moins.
pub(crate) fn read(path: &Path) -> Result<Ed25519Signer, BuildError> {
    let unreadable = |error: std::io::Error| BuildError::Identity {
        path: path.to_owned(),
        kind: error.kind(),
    };
    let file = std::fs::File::open(path).map_err(unreadable)?;
    let mut bytes = Vec::new();
    // Un octet de plus suffit à refuser un fichier trop long sans le lire en entier.
    let limit = SEED_BYTES as u64 + 1;
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    let seed = <[u8; SEED_BYTES]>::try_from(bytes).map_err(|_| BuildError::IdentityLength {
        path: path.to_owned(),
    })?;
    Ok(Ed25519Signer::from_seed(seed))
}
