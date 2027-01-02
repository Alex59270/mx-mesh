//! La clé d'une machine, créée sur elle.

use std::io;
use std::path::{Path, PathBuf};

use matrix::mx_core::PublicKey;
use matrix::mx_crypto::Ed25519Signer;
use matrix::ports::Signer;

use crate::create::{refuse_occupied, unread, unwritten, CreateError};
use crate::files::{self, SEED_BYTES};
use crate::hex;

/// Identité non créée.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InitError {
    #[error(transparent)]
    Create(#[from] CreateError),
    #[error(
        "{secret:?} est écrit, mais l'écriture de {public:?} a échoué : {kind} ; rien n'est prêt : \
         relancer dans un dossier neuf"
    )]
    PublicKeyNotWritten {
        secret: PathBuf,
        public: PathBuf,
        kind: io::ErrorKind,
    },
}

/// Crée sous `directory` l'identité d'une machine : `identity.key`, la graine, et `identity.pub`,
/// la clé publique en 64 chiffres hexadécimaux et une fin de ligne. Rend la clé publique.
///
/// `entropy` rend la graine ; en donner une autre que [`crate::system_entropy`] ne convient qu'à
/// un test.
///
/// Sous Unix, le dossier est en mode 0700 et `identity.key` en 0600 ; ailleurs, aucun droit
/// d'accès n'est posé. `Ok` ne dit pas que les fichiers survivent à une coupure de courant.
///
/// # Errors
///
/// Une variante de [`InitError`]. Un dossier non vide et l'aléa sont jugés avant toute écriture ;
/// après une écriture impossible, `directory` peut rester incomplet.
pub fn init(
    directory: &Path,
    entropy: impl FnOnce() -> io::Result<[u8; SEED_BYTES]>,
) -> Result<PublicKey, InitError> {
    refuse_occupied(directory)?;
    let seed = entropy().map_err(|error| unread(&error))?;
    let public_key = Ed25519Signer::from_seed(seed).public_key();
    files::private_directory(directory).map_err(|error| unwritten(directory, &error))?;
    // La clé secrète d'abord : une clé publique seule ne doit jamais sembler prête.
    let secret = directory.join("identity.key");
    files::write_new_secret(&secret, &seed).map_err(|error| unwritten(&secret, &error))?;
    let public = directory.join("identity.pub");
    let text = format!("{}\n", hex::encode(&public_key.0));
    match files::write_new(&public, text.as_bytes()) {
        Ok(()) => Ok(public_key),
        Err(error) => Err(InitError::PublicKeyNotWritten {
            secret,
            public,
            kind: error.kind(),
        }),
    }
}
