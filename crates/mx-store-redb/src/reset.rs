//! Remise à zéro d'un journal abîmé, sur ordre.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use mx_core::{PublicKey, VerifiedOp};
use mx_ports::{Inserted, Store};
use redb::{Database, ReadableDatabase, ReadableTable};

use crate::gate::Gate;
use crate::{
    admit, check_identity, files, initialise, install, is_registry, RedbOpenError, RedbStore,
    OPERATIONS,
};

/// Ce qu'a fait [`RedbStore::reset`]. Son affichage est l'avertissement à transmettre à
/// l'opérateur du nœud.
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

/// Opérations `_mx` à la signature valide de l'ancien journal, dans l'ordre d'arrivée. Le fichier
/// n'est pas écrit.
///
/// `redb` est ouvert sans contrôle d'intégrité, pour lire ce qui peut l'être : il peut alors
/// paniquer sur une page abîmée, à l'ouverture, à la lecture ou à la fermeture : la panique est
/// retenue et la remise à zéro continue avec ce qui est déjà lu.
fn salvage(path: &Path, theatre: &str, node: PublicKey) -> Result<Vec<VerifiedOp>, RedbOpenError> {
    let file = files::journal(path)?;
    // `redb` ferait d'un fichier vide une base neuve, refusée ensuite comme n'étant pas un journal.
    if file.metadata().map_err(files::io_error)?.len() == 0 {
        return Ok(Vec::new());
    }
    let gate = Gate::new(file);
    let opened = catch_unwind(AssertUnwindSafe(|| {
        let database = gate.database(false)?;
        match check_identity(&database, theatre, node) {
            Err(refusal) if !refusal.is_damaged() => Err(refusal),
            _ => Ok(database),
        }
    }));
    let database = match opened {
        Ok(Ok(database)) => database,
        Ok(Err(refusal)) if !refusal.is_damaged() => return Err(refusal),
        Ok(Err(_)) | Err(_) => return Ok(Vec::new()),
    };
    let mut found = BTreeMap::new();
    // Depuis le début puis depuis la fin : les lignes qui suivent la dernière page illisible sont
    // prises aussi.
    for backwards in [false, true] {
        // Une panique n'arrête que ce sens ; ce qui est déjà pris reste.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            collect(&database, backwards, &mut found);
        }));
    }
    // La fermeture relit le fichier, et panique sur les mêmes pages.
    let _ = catch_unwind(AssertUnwindSafe(|| drop(database)));
    Ok(found.into_values().collect())
}

/// Lit les lignes dans un sens, jusqu'à la première que `redb` ne sait pas rendre.
fn collect(database: &Database, backwards: bool, found: &mut BTreeMap<u64, VerifiedOp>) {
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
            if is_registry(op.op()) {
                found.insert(arrival.0, op);
            }
        }
    }
}

/// Garde l'ancien fichier sous un nom libre. Il reste aussi à sa place : aucun instant sans
/// journal.
fn preserve(path: &Path) -> Result<PathBuf, RedbOpenError> {
    for number in 1..=u16::MAX {
        let kept = files::beside(path, &format!(".damaged-{number}"));
        match fs::hard_link(path, &kept) {
            Ok(()) => {
                files::sync_parent(path)?;
                return Ok(kept);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(files::io_error(error)),
        }
    }
    Err(RedbOpenError::Io(std::io::ErrorKind::AlreadyExists))
}

/// Remplace le journal de `path`, verrou tenu par l'appelant.
pub(crate) fn replace(
    path: &Path,
    theatre: &str,
    node: PublicKey,
) -> Result<ResetReport, RedbOpenError> {
    let ops = salvage(path, theatre, node)?;
    let new = files::beside(path, ".new");
    files::discard(&new)?;
    let database = Database::create(&new).map_err(redb::Error::from)?;
    initialise(&database, theatre, node)?;
    let mut store = RedbStore::load(database, theatre, node)?;
    let mut recovered = 0_usize;
    for op in ops {
        if store.insert(op)? == Inserted::New {
            recovered = recovered.saturating_add(1);
        }
    }
    drop(store);
    let preserved = preserve(path)?;
    install(&new, path)?;
    Ok(ResetReport {
        preserved,
        recovered,
    })
}
