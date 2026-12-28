//! Arrêt brutal simulé sans lire un journal ouvert : sous Windows, le verrou de `redb` l'interdit.

use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

use mx_store_redb::RedbStore;

/// Ferme `store` en laissant le fichier comme un processus tué : `redb` n'écrit rien en fermant
/// une base lâchée pendant une panique, et relâche son verrou.
pub(crate) fn kill(store: RedbStore) {
    let _ = catch_unwind(AssertUnwindSafe(move || {
        let _closed = store;
        resume_unwind(Box::new(()));
    }));
}
