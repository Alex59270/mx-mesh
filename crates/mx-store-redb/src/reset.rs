//! Remise à zéro d'un journal abîmé, sur ordre.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use mx_core::{PublicKey, VerifiedOp};
use mx_ports::{Inserted, Store};
use redb::{Database, ReadableDatabase, ReadableTable};

use crate::gate::Gate;
use crate::{
    admit, blank_beside, files, install, is_registry, RedbOpenError, RedbStore, METADATA,
    OPERATIONS, RESET_KEY,
};

/// Ce qu'a fait [`RedbStore::reset`], redonné par [`RedbStore::pending_reset`] jusqu'à sa
/// confirmation. Son affichage est l'avertissement à transmettre à l'opérateur du nœud.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResetReport {
    /// L'ancien fichier, conservé tel quel.
    pub preserved: PathBuf,
    /// Nombre d'opérations `_mx` reprises dans le journal neuf.
    pub recovered: usize,
}

impl fmt::Display for ResetReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let recovered = match self.recovered {
            0 => "AUCUNE opération _mx reprise, les révocations reçues sont oubliées.".to_owned(),
            count => format!("{count} opération(s) _mx reprise(s), d'autres peuvent manquer."),
        };
        write!(
            f,
            "journal remis à zéro : {recovered} Joindre un voisin avant d'écrire. Ancien fichier \
             conservé : {}",
            self.preserved.display()
        )
    }
}

/// Refuse tout fichier que l'ouverture ne dit pas abîmé. Le fichier n'est pas écrit.
///
/// Une base sans aucune table, que l'ouverture prendrait pour un journal à remplir, est refusée
/// comme n'étant pas un journal.
fn judge(path: &Path, theatre: &str, node: PublicKey) -> Result<(), RedbOpenError> {
    let verdict = catch_unwind(AssertUnwindSafe(|| {
        RedbStore::examine(path, theatre, node).map(|(_, _, blank)| blank)
    }));
    match verdict {
        Ok(Ok(true)) => Err(RedbOpenError::NotAJournal),
        Ok(Ok(false)) => Err(RedbOpenError::NotDamaged),
        Ok(Err(refusal)) if !refusal.is_damaged() => Err(refusal),
        // Une panique de `redb` sur des pages abîmées vaut un dégât.
        Ok(Err(_)) | Err(_) => Ok(()),
    }
}

/// Opérations `_mx` de `theatre` à la signature valide de l'ancien journal, dans l'ordre
/// d'arrivée. Le fichier n'est pas écrit.
///
/// `redb` est ouvert sans contrôle d'intégrité, pour lire ce qui peut l'être : il peut alors
/// paniquer sur une page abîmée, à l'ouverture ou à la lecture : la panique est retenue et la
/// remise à zéro continue avec ce qui est déjà lu.
fn salvage(path: &Path, theatre: &str) -> Result<Vec<VerifiedOp>, RedbOpenError> {
    let file = files::journal(path)?;
    // `redb` ferait d'un fichier vide une base neuve, et y écrirait à la fermeture.
    if file.metadata().map_err(files::io_error)?.len() == 0 {
        return Ok(Vec::new());
    }
    // Le support n'est pas gardé : `redb` libère le fichier avec la base.
    let opened = catch_unwind(AssertUnwindSafe(|| {
        Gate::new(file).database(false).map_err(RedbOpenError::from)
    }));
    let database = match opened {
        Ok(Ok(database)) => database,
        // Un accès refusé n'est pas un dégât : rien n'est remplacé.
        Ok(Err(refusal)) if !refusal.is_damaged() => return Err(refusal),
        Ok(Err(_)) | Err(_) => return Ok(Vec::new()),
    };
    let mut found = BTreeMap::new();
    // Depuis le début puis depuis la fin : les lignes qui suivent la dernière page illisible sont
    // prises aussi.
    for backwards in [false, true] {
        // Une panique n'arrête que ce sens ; ce qui est déjà pris reste.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            collect(&database, theatre, backwards, &mut found);
        }));
    }
    close_unwritten(database);
    Ok(found.into_values().collect())
}

/// Ferme la base sans que `redb` y écrive : sa validation de fermeture relit des pages abîmées,
/// et y panique parfois deux fois, ce qui arrête le processus. `redb` la saute quand la base est
/// lâchée pendant le déroulement d'une panique, lancée ici sans message.
fn close_unwritten(database: Database) {
    // Sans déroulement, la panique lancée ci-dessous arrêterait le processus.
    if cfg!(panic = "abort") {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(move || {
        let _closed = database;
        resume_unwind(Box::new(()));
    }));
}

/// Lit les lignes dans un sens, jusqu'à la première que `redb` ne sait pas rendre.
fn collect(
    database: &Database,
    theatre: &str,
    backwards: bool,
    found: &mut BTreeMap<u64, VerifiedOp>,
) {
    let Ok(read) = database.begin_read() else {
        return;
    };
    let Ok(table) = read.open_table(OPERATIONS) else {
        return;
    };
    let Ok(mut rows) = table.iter() else {
        return;
    };
    while let Some(Ok((number, row))) = if backwards {
        rows.next_back()
    } else {
        rows.next()
    } {
        // La signature fait foi : la somme de contrôle n'est pas exigée ici.
        let Some((_, bytes)) = row.value().split_first_chunk::<4>() else {
            continue;
        };
        let arrival = crate::Arrival(number.value());
        if let Ok(op) = admit(arrival, bytes) {
            if is_registry(op.op()) && op.op().id().theatre() == theatre {
                found.insert(arrival.0, op);
            }
        }
    }
}

/// Nom de l'ancien fichier conservé de numéro `number`.
fn kept(path: &Path, number: u16) -> PathBuf {
    files::beside(path, &format!(".damaged-{number}"))
}

/// Garde l'ancien fichier sous un nom libre, dont le numéro est rendu. Il reste aussi à sa place :
/// aucun instant sans journal.
fn preserve(path: &Path) -> Result<u16, RedbOpenError> {
    for number in 1..=u16::MAX {
        match fs::hard_link(path, kept(path, number)) {
            Ok(()) => {
                files::sync_parent(path)?;
                return Ok(number);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(files::io_error(error)),
        }
    }
    Err(RedbOpenError::Io(std::io::ErrorKind::AlreadyExists))
}

/// Trace d'une remise à zéro : numéro du fichier conservé en 2 octets puis nombre repris en
/// 8 octets, gros-boutistes.
pub(crate) fn pending(
    database: &Database,
    path: &Path,
) -> Result<Option<ResetReport>, RedbOpenError> {
    let read = database.begin_read().map_err(redb::Error::from)?;
    let metadata = read.open_table(METADATA).map_err(redb::Error::from)?;
    let Some(trace) = metadata.get(RESET_KEY).map_err(redb::Error::from)? else {
        return Ok(None);
    };
    let (number, recovered) = trace
        .value()
        .split_first_chunk::<2>()
        .ok_or(RedbOpenError::Metadata)?;
    let recovered = <[u8; 8]>::try_from(recovered)
        .ok()
        .and_then(|bytes| usize::try_from(u64::from_be_bytes(bytes)).ok())
        .ok_or(RedbOpenError::Metadata)?;
    Ok(Some(ResetReport {
        preserved: kept(path, u16::from_be_bytes(*number)),
        recovered,
    }))
}

fn record(store: &RedbStore, number: u16, recovered: usize) -> Result<(), redb::Error> {
    let count = u64::try_from(recovered).unwrap_or(u64::MAX);
    let trace = [&number.to_be_bytes()[..], &count.to_be_bytes()].concat();
    store.durably(|write| {
        write
            .open_table(METADATA)?
            .insert(RESET_KEY, trace.as_slice())?;
        Ok(())
    })
}

/// Écrit à côté de `path` le journal neuf, trace comprise, et conserve l'ancien : il ne reste
/// qu'à mettre le neuf en place.
fn prepare(
    path: &Path,
    theatre: &str,
    node: PublicKey,
) -> Result<(PathBuf, ResetReport), RedbOpenError> {
    judge(path, theatre, node)?;
    let ops = salvage(path, theatre)?;
    let (new, database) = blank_beside(path, theatre, node)?;
    let mut store = RedbStore::load(database, theatre, node)?;
    let mut recovered = 0_usize;
    for op in ops {
        if store.insert(op)? == Inserted::New {
            recovered = recovered.saturating_add(1);
        }
    }
    let number = preserve(path)?;
    record(&store, number, recovered)?;
    drop(store);
    let report = ResetReport {
        preserved: kept(path, number),
        recovered,
    };
    Ok((new, report))
}

/// Remplace le journal de `path`, verrou tenu par l'appelant. La trace arrive avec le journal
/// neuf : jamais l'un sans l'autre.
pub(crate) fn replace(
    path: &Path,
    theatre: &str,
    node: PublicKey,
) -> Result<ResetReport, RedbOpenError> {
    let (new, report) = prepare(path, theatre, node)?;
    install(&new, path)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE: PublicKey = PublicKey([7; 32]);

    /// Chemin d'un fichier abîmé, dans un dossier à soi.
    fn damaged(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("mx-reset-{name}-{}", std::process::id()));
        fs::create_dir_all(&directory).expect("dossier");
        let path = directory.join("journal.redb");
        fs::write(&path, b"abime").expect("fichier");
        path
    }

    #[test]
    fn a_reset_cut_before_the_rename_leaves_a_damaged_journal_that_can_be_reset() {
        let path = damaged("avant");
        prepare(&path, "t1", NODE).expect("préparation");

        assert_eq!(fs::read(&path).expect("lecture"), b"abime");
        let refused = RedbStore::open(&path, "t1", NODE);
        assert!(refused.is_err_and(|error| error.is_damaged()));
        let (store, report) = RedbStore::reset(&path, "t1", NODE).expect("remise à zéro");
        assert_eq!(report.preserved, kept(&path, 2));
        assert_eq!(store.pending_reset(), Some(&report));
        fs::remove_dir_all(path.parent().expect("dossier")).expect("retrait");
    }

    #[test]
    fn a_reset_cut_just_after_the_rename_is_reported_by_the_next_opening() {
        let path = damaged("apres");
        let (new, report) = prepare(&path, "t1", NODE).expect("préparation");
        install(&new, &path).expect("renommage");

        let store = RedbStore::open(&path, "t1", NODE).expect("journal");
        assert_eq!(store.pending_reset(), Some(&report));
        fs::remove_dir_all(path.parent().expect("dossier")).expect("retrait");
    }
}
