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
    admit, blank_beside, check_identity, files, install, is_registry, RedbOpenError, RedbStore,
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

/// Opérations `_mx` de `theatre` à la signature valide de l'ancien journal, dans l'ordre
/// d'arrivée. Le fichier n'est pas écrit.
///
/// `redb` est ouvert sans contrôle d'intégrité, pour lire ce qui peut l'être : il peut alors
/// paniquer sur une page abîmée, à l'ouverture ou à la lecture : la panique est retenue et la
/// remise à zéro continue avec ce qui est déjà lu.
fn salvage(path: &Path, theatre: &str, node: PublicKey) -> Result<Vec<VerifiedOp>, RedbOpenError> {
    let file = files::journal(path)?;
    // `redb` ferait d'un fichier vide une base neuve, refusée ensuite comme n'étant pas un journal.
    if file.metadata().map_err(files::io_error)?.len() == 0 {
        return Ok(Vec::new());
    }
    // Le support n'est pas gardé : `redb` libère le fichier avec la base.
    let opened = catch_unwind(AssertUnwindSafe(|| {
        Gate::new(file).database(false).map_err(RedbOpenError::from)
    }));
    let database = match opened {
        Ok(Ok(database)) => database,
        Ok(Err(refusal)) => {
            unless_damaged(path, theatre, node, refusal)?;
            return Ok(Vec::new());
        }
        Err(_) => return Ok(Vec::new()),
    };
    let identity = catch_unwind(AssertUnwindSafe(|| {
        check_identity(&database, theatre, node)
    }));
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
    if let Ok(Err(refusal)) = identity {
        unless_damaged(path, theatre, node, refusal)?;
    }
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

/// Passe outre `refusal`, opposé par la lecture sans contrôle, si le journal est abîmé.
///
/// Une identité lue et différente de la nôtre, ou une base sans nos tables, reste un refus. Ce qui
/// ne se lit pas est jugé par une ouverture avec contrôle.
fn unless_damaged(
    path: &Path,
    theatre: &str,
    node: PublicKey,
    refusal: RedbOpenError,
) -> Result<(), RedbOpenError> {
    use RedbOpenError as E;
    match refusal {
        _ if refusal.is_damaged() => Ok(()),
        E::AlreadyOpen
        | E::Io(_)
        | E::NotAJournal
        | E::UnsupportedSchema { .. }
        | E::OtherTheatre { .. }
        | E::OtherNode { .. } => Err(refusal),
        _ => {
            let verdict = catch_unwind(AssertUnwindSafe(|| {
                RedbStore::examine(path, theatre, node).map(drop)
            }));
            match verdict {
                Ok(Err(error)) if error.is_damaged() => Ok(()),
                Err(_) => Ok(()),
                Ok(_) => Err(refusal),
            }
        }
    }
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
    let (new, database) = blank_beside(path, theatre, node)?;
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
