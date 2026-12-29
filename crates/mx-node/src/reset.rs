//! Remise à zéro du journal sur ordre : `mx-node reset-journal`.

use std::io;
use std::path::PathBuf;

use mx_store_redb::{RedbOpenError, RedbStore, ResetReport};

use crate::Config;

/// Ce qu'une remise à zéro fait perdre, dit par la commande et au refus d'un journal abîmé.
pub const RESET_LOSSES: &str = "La remise à zéro fait perdre les données de ce nœud que ses \
     voisins n'ont pas, et des révocations peuvent manquer : seules les opérations `_mx` lisibles \
     et à la signature valide sont reprises. Joindre un voisin avant d'écrire.";

/// Journal non remis à zéro, ou remise à zéro non finie.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ResetJournalError {
    #[error("journal {journal:?} absent : rien à remettre à zéro, rien n'est créé")]
    Absent { journal: PathBuf },
    #[error(
        "journal {journal:?} déjà ouvert : arrêter le mx-node qui emploie ce dossier, puis \
         relancer la commande"
    )]
    Held { journal: PathBuf },
    #[error(
        "journal {journal:?} : {error} ; il n'a pas été touché. Vérifier que ce dossier est bien \
         celui de ce nœud"
    )]
    Refused {
        journal: PathBuf,
        error: RedbOpenError,
    },
    #[error(
        "remise à zéro de {journal:?} impossible ({error}) : rien n'est effacé, l'ancien contenu \
         est à sa place ou conservé à côté (`.damaged-N`). Vérifier la place libre, les droits du \
         dossier et le disque (FAT et exFAT ne conviennent pas), puis relancer la commande : « \
         journal sain » voudrait dire qu'elle avait abouti"
    )]
    Failed {
        journal: PathBuf,
        error: RedbOpenError,
    },
}

impl Config {
    /// Remet à zéro le journal abîmé de [`Config::journal`], comme [`RedbStore::reset`], et le
    /// referme : l'avertissement reste à confirmer, le prochain démarrage le redonne. Le fichier
    /// d'époque n'est ni lu ni écrit.
    ///
    /// **Ordre de l'opérateur seulement** : [`RESET_LOSSES`] dit ce qui est perdu.
    ///
    /// `Ok` ne dit pas que toutes les opérations `_mx` ont été reprises.
    ///
    /// # Errors
    ///
    /// Une variante de [`ResetJournalError`]. Pour [`Absent`](ResetJournalError::Absent), rien
    /// n'est créé. [`Failed`](ResetJournalError::Failed) laisse au chemin du journal l'ancien ou
    /// le neuf, complet.
    pub fn reset_journal(&self) -> Result<ResetReport, ResetJournalError> {
        let journal = self.journal().to_owned();
        // Avant le verrou, que `reset` créerait à côté d'un journal absent.
        if std::fs::symlink_metadata(&journal)
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        {
            return Err(ResetJournalError::Absent { journal });
        }
        match RedbStore::reset(&journal, self.rights().theatre(), self.public_key()) {
            Ok((_, report)) => Ok(report),
            Err(RedbOpenError::AlreadyOpen) => Err(ResetJournalError::Held { journal }),
            Err(
                error @ (RedbOpenError::NotDamaged
                | RedbOpenError::NotAJournal
                | RedbOpenError::OtherTheatre { .. }
                | RedbOpenError::OtherNode { .. }
                | RedbOpenError::UnsupportedSchema { .. }
                | RedbOpenError::LockNotAFile { .. }),
            ) => Err(ResetJournalError::Refused { journal, error }),
            Err(error) => Err(ResetJournalError::Failed { journal, error }),
        }
    }
}
