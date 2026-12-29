//! Remise à zéro du journal sur ordre : `mx-node reset-journal`.

use std::io;
use std::path::{Path, PathBuf};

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
    /// Ne dit pas si une remise à zéro a abouti : sa trace n'est pas lue, l'ouverture qui la
    /// donnerait écrit dans le journal.
    #[error(
        "journal {journal:?} : journal sain : rien à remettre à zéro ; il n'a pas été touché. Si \
         une remise à zéro vient d'être interrompue, le prochain démarrage affichera ATTENTION{}",
        kept_note(.latest.as_deref())
    )]
    Healthy {
        journal: PathBuf,
        /// Le `.damaged-N` du plus grand `N`, peut-être d'une remise à zéro plus ancienne ;
        /// `None` s'il n'y en a pas ou si le dossier ne se liste pas.
        latest: Option<PathBuf>,
    },
    #[error(
        "verrou {lock:?} : ce n'est pas un fichier ordinaire, et le journal {journal:?} n'a pas \
         été touché. Arrêter le nœud, mettre cet objet de côté, puis relancer la commande"
    )]
    LockNotAFile { journal: PathBuf, lock: PathBuf },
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
         dossier et le disque (FAT et exFAT ne conviennent pas), puis relancer la commande"
    )]
    Failed {
        journal: PathBuf,
        error: RedbOpenError,
    },
}

fn kept_note(latest: Option<&Path>) -> String {
    latest.map_or_else(String::new, |latest| {
        format!(
            ". Ancien journal conservé le plus récent : {latest:?} ; il peut venir d'une remise \
             à zéro plus ancienne"
        )
    })
}

/// Le fichier que `RedbStore` remplace : la cible si `journal` est un lien symbolique, à côté de
/// laquelle il pose le verrou et les `.damaged-N`.
fn target(journal: &Path) -> PathBuf {
    let mut path = journal.to_owned();
    // Autant de liens que Linux en suit.
    for _ in 0..40 {
        let Ok(next) = std::fs::read_link(&path) else {
            break;
        };
        path = path.with_file_name(next);
    }
    path
}

/// Le `<journal>.damaged-N` du plus grand `N`.
fn latest_kept(journal: &Path) -> Option<PathBuf> {
    let journal = target(journal);
    let mut prefix = journal.file_name()?.to_owned();
    prefix.push(".damaged-");
    std::fs::read_dir(journal.parent()?)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name();
            let digits = name
                .as_encoded_bytes()
                .strip_prefix(prefix.as_encoded_bytes())?;
            // `parse` seul accepterait un signe.
            if !digits.iter().all(u8::is_ascii_digit) {
                return None;
            }
            let number: u16 = std::str::from_utf8(digits).ok()?.parse().ok()?;
            Some((number, entry.path()))
        })
        .max_by_key(|(number, _)| *number)
        .map(|(_, path)| path)
}

/// La commande à taper pour rendre à `owner` ceux de `files` qui sont à un autre compte. Un nom
/// hors UTF-8, qu'elle ne peut pas écrire, est dit à part.
#[cfg(unix)]
fn chown_advice(owner: u32, files: &[(PathBuf, u32)]) -> Option<String> {
    let others: Vec<&PathBuf> = files
        .iter()
        .filter(|(_, uid)| *uid != owner)
        .map(|(path, _)| path)
        .collect();
    let by_hand: String = others
        .iter()
        .filter(|path| path.to_str().is_none())
        .map(|path| {
            format!("\nNom hors UTF-8 : rendre {path:?} à la main au compte du nœud (uid {owner}).")
        })
        .collect();
    let quoted: String = others
        .iter()
        .filter_map(|path| path.to_str())
        .map(|path| format!(" '{}'", path.replace('\'', r"'\''")))
        .collect();
    let command = if quoted.is_empty() {
        String::new()
    } else {
        format!("\nTaper :\nsudo chown -h {owner}{quoted}")
    };
    (!others.is_empty()).then(|| {
        format!(
            "Propriétaire différent de celui de l'ancien journal : le nœud risque de ne pas \
             démarrer.{by_hand}{command}"
        )
    })
}

/// [`Config::owner_warning`], l'ancien journal gardé sous `preserved` étant à `owner`.
#[cfg(unix)]
fn owner_advice(owner: u32, preserved: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    // Le journal est `preserved` sans son `.damaged-N`, fixé pendant la remise à zéro : résoudre
    // le réglage de nouveau suivrait un lien posé depuis.
    let journal = preserved.with_extension("");
    let mut lock = journal.clone().into_os_string();
    lock.push(".lock");
    let files: Vec<_> = [journal, lock.into()]
        .into_iter()
        .filter_map(|path| {
            // Par un lien ou un second nom, `chown` donnerait un fichier d'ailleurs.
            let found = std::fs::symlink_metadata(&path).ok()?;
            (found.is_file() && found.nlink() == 1).then(|| (path, found.uid()))
        })
        .collect();
    chown_advice(owner, &files)
}

impl Config {
    /// Le `chown` à faire si la remise à zéro de `report` a laissé le journal ou son verrou à un
    /// autre propriétaire que l'ancien journal. Aucun propriétaire n'est changé. Le journal est
    /// cherché à côté de `report.preserved`, sous son nom sans le `.damaged-N`.
    ///
    /// `None` ne dit pas que le nœud les ouvrira : sont passés sans rien dire un fichier dont le
    /// propriétaire ne se lit pas, un lien symbolique, un fichier à plusieurs noms et tout ce qui
    /// n'est pas un fichier ordinaire. Hors d'Unix, rien n'est comparé.
    ///
    /// La commande est à taper après coup : `chown -h` n'y suit pas un lien symbolique mis à la
    /// place du fichier, mais suit ceux mis à la place d'un dossier du chemin.
    #[must_use]
    pub fn owner_warning(&self, report: &ResetReport) -> Option<String> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let old = std::fs::metadata(&report.preserved).ok()?;
            owner_advice(old.uid(), &report.preserved)
        }
        #[cfg(not(unix))]
        {
            let _ = report;
            None
        }
    }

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
    /// Une variante de [`ResetJournalError`] ; [`Healthy`](ResetJournalError::Healthy) pour un
    /// journal qui n'a rien à remettre à zéro. Pour [`Absent`](ResetJournalError::Absent), rien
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
            Err(RedbOpenError::NotDamaged) => Err(ResetJournalError::Healthy {
                latest: latest_kept(&journal),
                journal,
            }),
            Err(RedbOpenError::LockNotAFile { path }) => Err(ResetJournalError::LockNotAFile {
                journal,
                lock: path,
            }),
            Err(
                error @ (RedbOpenError::NotAJournal
                | RedbOpenError::OtherTheatre { .. }
                | RedbOpenError::OtherNode { .. }
                | RedbOpenError::UnsupportedSchema { .. }),
            ) => Err(ResetJournalError::Refused { journal, error }),
            Err(error) => Err(ResetJournalError::Failed { journal, error }),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_the_files_of_another_owner_are_in_the_command_quoted_for_a_shell() {
        assert_eq!(chown_advice(1000, &[]), None);
        let files = [("/n/a".into(), 1000), ("/n/b".into(), 1000)];
        assert_eq!(chown_advice(1000, &files), None);
        let files = [("/n/l'un".into(), 0), ("/n/b".into(), 1000)];
        let said = chown_advice(1000, &files).expect("avis");
        assert!(said.ends_with(r"sudo chown -h 1000 '/n/l'\''un'"), "{said}");
        let both = [("/n/a".into(), 0), ("/n/b".into(), 0)];
        let said = chown_advice(1000, &both).expect("avis");
        assert!(said.ends_with("sudo chown -h 1000 '/n/a' '/n/b'"), "{said}");
    }

    #[test]
    fn a_name_that_is_not_utf8_is_left_out_of_the_command_and_said_apart() {
        use std::os::unix::ffi::OsStrExt;
        let raw = PathBuf::from(std::ffi::OsStr::from_bytes(b"/n/\xff"));
        let files = [(raw.clone(), 0), ("/n/b".into(), 0)];
        let said = chown_advice(1000, &files).expect("avis");
        let by_hand = format!("rendre {raw:?} à la main au compte du nœud (uid 1000)");
        assert!(said.contains(&by_hand), "{said}");
        assert!(said.ends_with("sudo chown -h 1000 '/n/b'"), "{said}");
        assert!(!said.contains('\u{fffd}'), "{said}");

        let said = chown_advice(1000, &files[..1]).expect("avis");
        assert!(said.contains(&by_hand), "{said}");
        assert!(!said.contains("chown"), "{said}");
        assert_eq!(chown_advice(0, &files), None);
    }

    #[test]
    fn the_journal_and_its_lock_are_found_beside_the_kept_file() {
        use std::os::unix::fs::MetadataExt;
        let dir = std::env::temp_dir().join(format!("mx-node-reset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).expect("dossier");
        let [journal, lock, preserved] = [
            "journal.redb",
            "journal.redb.lock",
            "journal.redb.damaged-12",
        ]
        .map(|name| {
            let path = dir.join(name);
            std::fs::write(&path, b"").expect("écriture");
            path
        });
        let ours = std::fs::metadata(&preserved).expect("ancien").uid();
        assert_eq!(owner_advice(ours, &preserved), None);

        let other = ours.wrapping_add(1);
        let said = owner_advice(other, &preserved).expect("avis");

        let wanted = format!(
            "sudo chown -h {other} '{}' '{}'",
            journal.display(),
            lock.display()
        );
        assert!(said.ends_with(&wanted), "{said}");
        std::fs::remove_dir_all(&dir).expect("retrait");
    }
}
