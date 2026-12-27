//! Dossiers temporaires et ouverture d'un journal pour les tests.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use mx_core::PublicKey;
use mx_store_redb::{RedbOpenError, RedbStore};

pub(crate) const NODE: PublicKey = PublicKey([7; 32]);

/// Dossier propre à un test, supprimé à la fin.
#[derive(Debug)]
pub(crate) struct Scratch {
    directory: PathBuf,
    files: AtomicUsize,
}

impl Scratch {
    pub(crate) fn new() -> Self {
        Self::under(Path::new(env!("CARGO_TARGET_TMPDIR")))
    }

    pub(crate) fn under(root: &Path) -> Self {
        static DIRECTORIES: AtomicUsize = AtomicUsize::new(0);
        let number = DIRECTORIES.fetch_add(1, Ordering::Relaxed);
        let directory = root.join(format!("mx-journal-{}-{number}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("dossier");
        Self {
            directory,
            files: AtomicUsize::new(0),
        }
    }

    pub(crate) fn path(&self) -> PathBuf {
        let number = self.files.fetch_add(1, Ordering::Relaxed);
        self.directory.join(format!("{number}.redb"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

pub(crate) fn try_open(path: &Path) -> Result<RedbStore, RedbOpenError> {
    RedbStore::open(path, "t1", NODE)
}

pub(crate) fn open(path: &Path) -> RedbStore {
    try_open(path).expect("journal")
}
