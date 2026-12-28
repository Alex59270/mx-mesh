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

/// Sous Unix, un fichier que ces options créent n'a de droits que pour son propriétaire.
fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options
}

/// Crée `path`, qui ne doit pas exister, ouvert en lecture et en écriture.
pub(crate) fn create_private(path: &Path) -> Result<File, RedbOpenError> {
    private(OpenOptions::new().read(true).write(true).create_new(true))
        .open(path)
        .map_err(io_error)
}

/// Verrou exclusif du journal, tenu tant que le fichier rendu vit. Il porte sur un fichier à
/// part : le journal, lui, peut être remplacé.
pub(crate) fn lock(path: &Path) -> Result<File, RedbOpenError> {
    let file = open_lock(&beside(path, ".lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(RedbOpenError::AlreadyOpen),
        Err(TryLockError::Error(error)) => Err(io_error(error)),
    }
}

fn lock_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    options
}

#[cfg(not(unix))]
fn open_lock(path: &Path) -> Result<File, RedbOpenError> {
    lock_options().open(path).map_err(io_error)
}

/// Ouvert aussi en lecture : un tube nommé, ouvert en écriture seule, attendrait un lecteur. Le
/// fichier est jugé une fois ouvert.
#[cfg(unix)]
fn open_lock(path: &Path) -> Result<File, RedbOpenError> {
    let not_a_file = || RedbOpenError::LockNotAFile {
        path: path.to_path_buf(),
    };
    let file = match private(lock_options().read(true)).open(path) {
        Ok(file) => file,
        // Un dossier ou une prise refusent l'ouverture, avec une erreur qui ne le dit pas.
        Err(_) if fs::metadata(path).is_ok_and(|found| !found.is_file()) => {
            return Err(not_a_file());
        }
        Err(error) => return Err(io_error(error)),
    };
    if !file.metadata().map_err(io_error)?.is_file() {
        return Err(not_a_file());
    }
    restrict(&file, path);
    Ok(file)
}

/// Ramène à 0600 le verrou ouvert, sans échouer : il ne porte aucune donnée. Rien ne change si
/// `path` est un lien symbolique ou si le fichier a un autre nom, dont les droits changeraient
/// aussi.
#[cfg(unix)]
fn restrict(file: &File, path: &Path) {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let (Ok(opened), Ok(named)) = (file.metadata(), fs::symlink_metadata(path)) else {
        return;
    };
    if (opened.dev(), opened.ino()) == (named.dev(), named.ino()) && opened.nlink() == 1 {
        // Refusé à qui n'est pas propriétaire du fichier : le journal s'ouvre quand même.
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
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
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(io_error(error)),
        _ => Ok(()),
    }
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
