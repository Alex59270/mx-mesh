//! Ce qui entoure le fichier du journal : son verrou, son dossier, sa mise en place.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use crate::RedbOpenError;

/// Liens symboliques suivis au plus, comme le fait Linux.
const LINKS: usize = 40;

/// Le fichier visé par `path` : remplacer le journal doit remplacer la cible, pas le lien.
pub(crate) fn resolve(path: &Path) -> PathBuf {
    let mut path = path.to_path_buf();
    for _ in 0..LINKS {
        let Ok(target) = fs::read_link(&path) else {
            break;
        };
        path = match path.parent() {
            Some(parent) => parent.join(target),
            None => target,
        };
    }
    path
}

/// `path` suivi de `suffix`.
pub(crate) fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}

pub(crate) fn io_error(error: io::Error) -> RedbOpenError {
    RedbOpenError::Io(error.kind())
}

/// Verrou exclusif du journal, tenu tant que le fichier rendu vit. Il porte sur un fichier à
/// part : le journal, lui, peut être remplacé.
pub(crate) fn lock(path: &Path) -> Result<File, RedbOpenError> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(beside(path, ".lock"))
        .map_err(io_error)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(RedbOpenError::AlreadyOpen),
        Err(TryLockError::Error(error)) => Err(io_error(error)),
    }
}

pub(crate) fn journal(path: &Path) -> Result<File, RedbOpenError> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(io_error)
}

/// Force sur le disque le dossier qui porte `path`, donc les noms créés ou remplacés. Sans effet
/// hors Unix, où un dossier ne s'ouvre pas comme un fichier.
pub(crate) fn sync_parent(path: &Path) -> Result<(), RedbOpenError> {
    if cfg!(not(unix)) {
        return Ok(());
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(io_error)
}

/// Supprime le reste d'une mise en place interrompue.
pub(crate) fn discard(path: &Path) -> Result<(), RedbOpenError> {
    match fs::remove_file(path) /* essai */ {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(io_error(error)), // essai
        _ => Ok(()), // essai
    } // essai
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un dossier ne se supprime pas comme un fichier, sous Unix comme sous Windows.
    #[test]
    fn a_leftover_that_cannot_be_removed_is_an_error() {
        let leftover = std::env::temp_dir().join(format!("mx-discard-{}", std::process::id()));
        fs::create_dir_all(&leftover).expect("dossier");

        let refused = discard(&leftover);

        fs::remove_dir(&leftover).expect("retrait");
        assert!(matches!(refused, Err(RedbOpenError::Io(_))), "{refused:?}");
    }
}
