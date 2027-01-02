//! Époque de la clé partagée gardée sur disque.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use mx_crypto_link::{Epoch, EpochError, EpochStore, OpenError};

use crate::cause::Cause;
use crate::files::{self, FileError};
use crate::LinkError;

/// Plus long que toute ligne valide.
const LINE_LIMIT: u64 = 64;

/// Fichier d'époque refusé.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EpochFileError {
    #[error("{path:?} est déjà tenu par un autre lien ou un autre processus")]
    Locked { path: PathBuf },
    #[error("{path:?} n'est pas un fichier ordinaire")]
    NotAFile { path: PathBuf },
    #[error(
        "fichier d'époque {path:?} : écriture impossible ({cause}), le lien ne s'ouvre pas ; \
         vérifier la place libre et les droits du dossier"
    )]
    NotWritten { path: PathBuf, cause: Cause },
    #[error("{path:?} est un lien symbolique : donner le fichier lui-même")]
    Symlink { path: PathBuf },
    #[error("{path:?} : {kind}")]
    Io { path: PathBuf, kind: io::ErrorKind },
    #[error(
        "fichier d'époque {path:?} absent alors que le journal existe : changer de clé partagée, \
         puis `mx-node reset-epoch <configuration> --new-key`"
    )]
    Missing { path: PathBuf },
    #[error(
        "fichier d'époque {path:?} abîmé : changer de clé partagée, puis `mx-node reset-epoch \
         <configuration> --new-key`"
    )]
    Damaged { path: PathBuf },
    #[error("fichier d'époque {path:?} sain : il n'est pas recréé")]
    Healthy { path: PathBuf },
    #[error("ni fichier d'époque {path:?} ni journal : rien à reprendre, le démarrage le crée")]
    NothingToRecover { path: PathBuf },
    #[error("modes \"noise\" et \"external\" : ce nœud n'a pas d'époque")]
    NoEpochFile,
}

/// Ce que l'écriture durable demande au système de fichiers.
pub(crate) trait Disk: core::fmt::Debug + Send {
    /// Crée `path`, à la place de ce qui s'y trouve, et y écrit `content`. Sous Unix, `mode` est
    /// demandé à la création : l'umask peut encore le restreindre.
    fn write(&mut self, path: &Path, content: &[u8], mode: u32) -> io::Result<File>;
    fn sync(&mut self, file: &File) -> io::Result<()>;
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()>;
    fn sync_parent(&mut self, path: &Path) -> io::Result<()>;
}

#[derive(Debug)]
pub(crate) struct SystemDisk;

impl Disk for SystemDisk {
    fn write(&mut self, path: &Path, content: &[u8], mode: u32) -> io::Result<File> {
        // Créé à neuf : un reste garderait son mode, et un lien symbolique serait suivi.
        match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut options = owner_only();
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
        #[cfg(not(unix))]
        let _ = mode;
        let mut file = options.create_new(true).open(path)?;
        file.write_all(content)?;
        Ok(file)
    }

    fn sync(&mut self, file: &File) -> io::Result<()> {
        file.sync_all()
    }

    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    /// Sans effet hors Unix, où un dossier ne s'ouvre pas comme un fichier.
    fn sync_parent(&mut self, path: &Path) -> io::Result<()> {
        if cfg!(not(unix)) {
            return Ok(());
        }
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        File::open(parent)?.sync_all()
    }
}

/// Options d'écriture d'un fichier que son seul propriétaire lira, sous Unix.
fn owner_only() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

/// `path` suivi de `suffix`.
pub(crate) fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}

/// Verrou relâché explicitement : fermer le fichier ne suffit pas tant qu'un processus lancé
/// entre-temps n'a pas fini de démarrer.
#[derive(Debug)]
struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        // En cas d'échec, la fermeture du fichier reste.
        let _ = self.0.unlock();
    }
}

/// Verrou exclusif de `path`, tenu tant que la valeur rendue vit.
fn lock(path: &Path) -> Result<Lock, EpochFileError> {
    let unusable = |error: io::Error| EpochFileError::Io {
        path: path.to_owned(),
        kind: error.kind(),
    };
    let lock = beside(path, ".lock");
    // Un tube nommé bloquerait à l'ouverture.
    if fs::metadata(&lock).is_ok_and(|it| !it.is_file()) {
        return Err(EpochFileError::NotAFile { path: lock });
    }
    let file = owner_only()
        .create(true)
        .truncate(false)
        .open(lock)
        .map_err(unusable)?;
    match file.try_lock() {
        Ok(()) => Ok(Lock(file)),
        Err(TryLockError::WouldBlock) => Err(EpochFileError::Locked {
            path: path.to_owned(),
        }),
        Err(TryLockError::Error(error)) => Err(unusable(error)),
    }
}

/// Ce que porte le chemin du fichier d'époque.
enum Stored {
    Absent,
    Damaged,
    Last(Epoch),
}

fn stored(path: &Path) -> Result<Stored, EpochFileError> {
    let unusable = |kind| EpochFileError::Io {
        path: path.to_owned(),
        kind,
    };
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Stored::Absent),
        Err(error) => return Err(unusable(error.kind())),
        // Le renommage remplacerait le lien, pas sa cible.
        Ok(metadata) if metadata.is_symlink() => {
            return Err(EpochFileError::Symlink {
                path: path.to_owned(),
            })
        }
        Ok(_) => {}
    }
    match files::read(path, LINE_LIMIT) {
        Ok(bytes) => Ok(decode(&bytes).map_or(Stored::Damaged, Stored::Last)),
        Err(FileError::TooLarge { .. }) => Ok(Stored::Damaged),
        Err(FileError::Read { kind, .. }) => Err(unusable(kind)),
        Err(_) => Err(unusable(io::ErrorKind::InvalidInput)),
    }
}

/// La ligne du fichier : la dernière époque rendue et son contrôle.
fn encode(epoch: Epoch) -> String {
    let body = format!("mx-epoch 1 {}", epoch.0);
    format!("{body} {:08x}\n", crc32(body.as_bytes()))
}

/// `None` pour tout écart d'un octet à la ligne écrite par [`encode`].
fn decode(bytes: &[u8]) -> Option<Epoch> {
    let rest = bytes.strip_prefix(b"mx-epoch 1 ")?;
    let number = rest.split(|&byte| byte == b' ').next()?;
    let epoch = Epoch(core::str::from_utf8(number).ok()?.parse().ok()?);
    (encode(epoch).as_bytes() == bytes).then_some(epoch)
}

/// CRC-32 d'IEEE 802.3 : détecte un fichier abîmé, pas une modification volontaire.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// Écrit `content` à `path` : à part, forcé sur le disque, renommé, puis le dossier forcé.
pub(crate) fn install(
    disk: &mut dyn Disk,
    path: &Path,
    content: &[u8],
    mode: u32,
) -> io::Result<()> {
    let new = beside(path, ".new");
    let file = disk.write(&new, content, mode)?;
    disk.sync(&file)?;
    disk.rename(&new, path)?;
    disk.sync_parent(path)
}

/// Dernière époque rendue, gardée dans un fichier verrouillé tant que le magasin vit.
#[derive(Debug)]
pub(crate) struct FileEpochStore {
    path: PathBuf,
    /// Le fichier manquait à l'ouverture, sans journal : premier démarrage.
    first_start: bool,
    issued: Option<Epoch>,
    /// Ce qui a empêché la dernière écriture, que [`EpochError::NotWritten`] ne porte pas.
    failure: Option<io::ErrorKind>,
    disk: Box<dyn Disk>,
    _lock: Lock,
}

impl FileEpochStore {
    pub(crate) fn open(path: &Path, journal_exists: bool) -> Result<Self, EpochFileError> {
        let lock = lock(path)?;
        let first_start = match stored(path)? {
            Stored::Last(_) => false,
            Stored::Absent if !journal_exists => true,
            Stored::Absent => {
                return Err(EpochFileError::Missing {
                    path: path.to_owned(),
                })
            }
            Stored::Damaged => {
                return Err(EpochFileError::Damaged {
                    path: path.to_owned(),
                })
            }
        };
        Ok(Self {
            path: path.to_owned(),
            first_start,
            issued: None,
            failure: None,
            disk: Box::new(SystemDisk),
            _lock: lock,
        })
    }

    /// L'erreur à dire pour `refused`, avec le fichier et la cause d'une écriture manquée.
    pub(crate) fn explain(&self, refused: OpenError) -> LinkError {
        match (refused, self.failure) {
            (OpenError::Epoch(EpochError::NotWritten), Some(kind)) => {
                LinkError::Epoch(EpochFileError::NotWritten {
                    path: self.path.clone(),
                    cause: Cause(kind),
                })
            }
            (refused, _) => LinkError::Open(refused),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_disk(mut self, disk: impl Disk + 'static) -> Self {
        self.disk = Box::new(disk);
        self
    }
}

/// Recrée à 0 le fichier d'époque absent alors que le journal existe, ou abîmé.
pub(crate) fn reset(path: &Path, journal_exists: bool) -> Result<(), EpochFileError> {
    let _lock = lock(path)?;
    let path_buf = || path.to_owned();
    match stored(path)? {
        Stored::Last(_) => Err(EpochFileError::Healthy { path: path_buf() }),
        Stored::Absent if !journal_exists => {
            Err(EpochFileError::NothingToRecover { path: path_buf() })
        }
        Stored::Absent | Stored::Damaged => {
            install(&mut SystemDisk, path, encode(Epoch(0)).as_bytes(), 0o600).map_err(|error| {
                EpochFileError::Io {
                    path: path_buf(),
                    kind: error.kind(),
                }
            })
        }
    }
}

impl EpochStore for FileEpochStore {
    fn next_epoch(&mut self) -> Result<Epoch, EpochError> {
        let next = match stored(&self.path) {
            Ok(Stored::Last(last)) => last.next().ok_or(EpochError::Exhausted)?,
            Ok(Stored::Absent) if self.first_start => Epoch(0),
            _ => return Err(EpochError::NotWritten),
        };
        // Un fichier remplacé par un plus ancien depuis la dernière époque rendue.
        if self.issued.is_some_and(|issued| next <= issued) {
            return Err(EpochError::NotWritten);
        }
        install(
            self.disk.as_mut(),
            &self.path,
            encode(next).as_bytes(),
            0o600,
        )
        .map_err(|error| {
            self.failure = Some(error.kind());
            EpochError::NotWritten
        })?;
        self.issued = Some(next);
        Ok(next)
    }
}

#[cfg(test)]
mod tests;
