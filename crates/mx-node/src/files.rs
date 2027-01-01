//! Lecture bornée des fichiers d'un nœud, écriture des fichiers neufs et droits d'accès.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::cause::Cause;

/// Taille maximale d'un fichier texte lu : configuration, droits, exclusion,
/// certificats et clé TAK.
pub(crate) const TEXT_LIMIT: u64 = 1 << 20;

/// Longueur d'une graine Ed25519, et donc d'un fichier de clé.
pub(crate) const SEED_BYTES: usize = 32;

/// Fichier refusé à la lecture.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FileError {
    #[error(
        "lecture de {path:?} impossible : {} ; vérifier le chemin écrit dans la configuration et \
         les droits du fichier",
        Cause(*.kind)
    )]
    Read { path: PathBuf, kind: io::ErrorKind },
    #[error("{path:?} n'est pas un fichier ordinaire")]
    NotAFile { path: PathBuf },
    #[error("{path:?} est trop grand")]
    TooLarge { path: PathBuf },
    #[error(
        "{path:?} est un secret lisible ou modifiable par d'autres que son propriétaire : \
         faire `chmod 600`"
    )]
    SharedSecret { path: PathBuf },
    #[error("{path:?} est modifiable par le groupe ou les autres : faire `chmod go-w`")]
    Writable { path: PathBuf },
}

/// Ouvre un fichier ordinaire : un tube nommé bloquerait à l'ouverture.
fn open(path: &Path) -> Result<File, FileError> {
    let unreadable = |error: io::Error| FileError::Read {
        path: path.to_owned(),
        kind: error.kind(),
    };
    if !std::fs::metadata(path).map_err(unreadable)?.is_file() {
        return Err(FileError::NotAFile {
            path: path.to_owned(),
        });
    }
    File::open(path).map_err(unreadable)
}

fn bounded(file: File, path: &Path, limit: u64) -> Result<Vec<u8>, FileError> {
    let mut bytes = Vec::new();
    // Un octet de plus suffit à refuser un fichier trop long sans le lire en entier.
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| FileError::Read {
            path: path.to_owned(),
            kind: error.kind(),
        })?;
    if u64::try_from(bytes.len()).map_or(true, |length| length > limit) {
        return Err(FileError::TooLarge {
            path: path.to_owned(),
        });
    }
    Ok(bytes)
}

pub(crate) fn read(path: &Path, limit: u64) -> Result<Vec<u8>, FileError> {
    bounded(open(path)?, path, limit)
}

/// Comme [`read`], et refuse sous Unix un fichier où le groupe ou les autres ont un droit. Hors
/// d'Unix, les droits d'accès ne sont pas contrôlés.
pub(crate) fn read_secret(path: &Path, limit: u64) -> Result<Vec<u8>, FileError> {
    let shared = FileError::SharedSecret {
        path: path.to_owned(),
    };
    read_without(path, limit, 0o077, shared)
}

/// Comme [`read_secret`], mais seule l'écriture est refusée : le fichier choisit ce que le nœud
/// autorise, sa lecture par d'autres est sans effet.
pub(crate) fn read_unshared(path: &Path, limit: u64) -> Result<Vec<u8>, FileError> {
    let writable = FileError::Writable {
        path: path.to_owned(),
    };
    read_without(path, limit, 0o022, writable)
}

/// [`read`], après avoir refusé sous Unix un fichier dont le mode a un bit de `forbidden`.
fn read_without(
    path: &Path,
    limit: u64,
    forbidden: u32,
    refusal: FileError,
) -> Result<Vec<u8>, FileError> {
    let file = open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = file.metadata().map_err(|error| FileError::Read {
            path: path.to_owned(),
            kind: error.kind(),
        })?;
        // Jugé sur le fichier ouvert, et non sur le chemin.
        if metadata.permissions().mode() & forbidden != 0 {
            return Err(refusal);
        }
    }
    #[cfg(not(unix))]
    let _ = (forbidden, refusal);
    bounded(file, path, limit)
}

/// Crée `path`, qui ne doit pas exister. Sous Unix, seul son propriétaire peut le modifier.
pub(crate) fn write_new(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o644);
    write_with(&options, path, content)
}

/// Comme [`write_new`], lisible par son seul propriétaire sous Unix.
pub(crate) fn write_new_secret(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    write_with(&options, path, content)
}

fn write_with(options: &OpenOptions, path: &Path, content: &[u8]) -> io::Result<()> {
    let mut file = options.open(path)?;
    file.write_all(content)?;
    file.sync_all()
}

/// Crée le dossier `path` s'il manque, et le réserve à son propriétaire sous Unix.
pub(crate) fn private_directory(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_existing_file_is_never_overwritten() {
        let path = std::env::temp_dir().join(format!("mx-node-{}", std::process::id()));
        std::fs::write(&path, b"ancien").expect("écriture");
        for write in [write_new, write_new_secret] {
            let refused = write(&path, b"neuf").expect_err("refus");
            assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        }
        assert_eq!(std::fs::read(&path).expect("lecture"), b"ancien");
        std::fs::remove_file(&path).expect("suppression");
    }
}
