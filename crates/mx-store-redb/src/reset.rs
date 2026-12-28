//! Remise à zéro d'un journal abîmé, sur ordre.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use mx_core::{PublicKey, VerifiedOp};
use mx_ports::{Inserted, Store};
use redb::{Database, ReadableDatabase, ReadableTable};

use crate::gate::{Gate, Support};
use crate::{
    admit, blank_beside, files, gate_on, install, is_registry, RedbOpenError, RedbStore, METADATA,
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
fn judge(
    path: &Path,
    theatre: &str,
    node: PublicKey,
    support: Support<'_>,
) -> Result<(), RedbOpenError> {
    let gate = match gate_on(path, support) {
        Err(RedbOpenError::Empty) => return Ok(()),
        gate => gate?,
    };
    let verdict = catch_unwind(AssertUnwindSafe(|| {
        RedbStore::examine(&gate, path, theatre, node).map(|(_, blank)| blank)
    }));
    // Avant le verdict : une erreur d'accès peut s'y lire comme un dégât.
    gate.check()?;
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
/// Une erreur de lecture du support fait tout échouer : ce qui serait rendu pourrait être
/// incomplet.
fn salvage(
    path: &Path,
    theatre: &str,
    support: Support<'_>,
) -> Result<Vec<VerifiedOp>, RedbOpenError> {
    let gate = match gate_on(path, support) {
        Err(RedbOpenError::Empty) => return Ok(Vec::new()),
        gate => gate?,
    };
    let salvaged = take_back(&gate, theatre);
    gate.check()?;
    salvaged
}

/// `redb` est ouvert sans contrôle d'intégrité, pour lire ce qui peut l'être : il peut alors
/// paniquer sur une page abîmée, à l'ouverture ou à la lecture : la panique est retenue et la
/// remise à zéro continue avec ce qui est déjà lu.
fn take_back(gate: &Gate, theatre: &str) -> Result<Vec<VerifiedOp>, RedbOpenError> {
    let opened = catch_unwind(AssertUnwindSafe(|| {
        gate.database(false).map_err(RedbOpenError::from)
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
    for number in 1..=u16::MAX
    /* essai */
    {
        match fs::hard_link(path, kept(path, number)) /* essai */ {
            Ok(()) => /* essai */ {
                files::sync_parent(path)?; // essai
                return Ok(number); // essai
            } // essai
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {} // essai
            Err(error) => return Err(files::io_error(error)), // essai
        } // essai
    } // essai
    Err(RedbOpenError::Io(std::io::ErrorKind::AlreadyExists)) // essai
} // essai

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
    support: Support<'_>,
) -> Result<(PathBuf, ResetReport), RedbOpenError> {
    judge(path, theatre, node, support)?;
    let ops = salvage(path, theatre, support)?;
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
    support: Support<'_>,
) -> Result<ResetReport, RedbOpenError> {
    let (new, report) = prepare(path, theatre, node, support)?;
    install(&new, path)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;
    use std::ops::Bound;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use mx_core::{Hlc, Operation, Priority, UnixMillis};
    use mx_crypto::{open, seal, Ed25519Signer};
    use mx_ports::Signer;
    use redb::backends::FileBackend;
    use redb::{BackendError, StorageBackend};

    use super::*;
    use crate::{checksum, initialise, Arrival, SCHEMA_KEY};

    const NODE: PublicKey = PublicKey([7; 32]);

    /// Chemin d'un fichier abîmé, dans un dossier à soi.
    fn damaged(name: &str) -> (Directory, PathBuf) {
        let directory =
            std::env::temp_dir().join(format!("mx-reset-{name}-{}", std::process::id()));
        fs::create_dir_all(&directory).expect("dossier");
        let path = directory.join("journal.redb");
        let directory = Directory(directory);
        fs::write(&path, b"abime").expect("fichier");
        (directory, path)
    }

    /// Sans source, le lien échoue d'une erreur qu'aucun autre nom ne lèverait.
    #[test]
    fn a_link_that_fails_for_another_reason_than_a_taken_name_stops_at_once() {
        let (_directory, path) = damaged("lien");
        fs::remove_file(&path).expect("retrait");

        let refused = preserve(&path);

        assert!(
            matches!(refused, Err(RedbOpenError::Io(ErrorKind::NotFound))),
            "{refused:?}"
        );
    }

    /// Support dont les verrous sont tenus par un autre.
    #[derive(Debug)]
    struct Held(FileBackend);

    impl StorageBackend for Held {
        fn len(&self) -> Result<u64, BackendError> {
            self.0.len()
        }
        fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
            self.0.read(offset, out)
        }
        fn set_len(&self, len: u64) -> Result<(), BackendError> {
            self.0.set_len(len)
        }
        fn sync_data(&self) -> Result<(), BackendError> {
            self.0.sync_data()
        }
        fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
            self.0.write(offset, data)
        }
        fn try_lock_range(&self, _: Bound<u64>, _: Bound<u64>) -> Result<bool, BackendError> {
            Ok(false)
        }
        fn try_lock_shared_range(
            &self,
            _: Bound<u64>,
            _: Bound<u64>,
        ) -> Result<bool, BackendError> {
            Ok(false)
        }
    }

    /// Un refus qui n'est pas un dégât ne vaut pas une reprise vide, que la remise à zéro
    /// suivrait.
    #[test]
    fn a_refusal_that_is_not_damage_stops_the_salvage() {
        let (_directory, path) = journal("refus");

        let refused = salvage(&path, "t1", &|file| {
            Gate::over(Box::new(Held(FileBackend::new(file))))
        });

        assert!(
            matches!(refused, Err(RedbOpenError::AlreadyOpen)),
            "{:?}",
            refused.map(|ops| ops.len())
        );
    }

    #[test]
    fn a_reset_cut_before_the_rename_leaves_a_damaged_journal_that_can_be_reset() {
        let (_directory, path) = damaged("avant");
        prepare(&path, "t1", NODE, &Gate::new).expect("préparation");

        assert_eq!(fs::read(&path).expect("lecture"), b"abime");
        let refused = RedbStore::open(&path, "t1", NODE);
        assert!(refused.is_err_and(|error| error.is_damaged()));
        let (store, report) = RedbStore::reset(&path, "t1", NODE).expect("remise à zéro");
        assert_eq!(report.preserved, kept(&path, 2));
        assert_eq!(store.pending_reset(), Some(&report));
    }

    #[test]
    fn a_reset_cut_just_after_the_rename_is_reported_by_the_next_opening() {
        let (_directory, path) = damaged("apres");
        let (new, report) = prepare(&path, "t1", NODE, &Gate::new).expect("préparation");
        install(&new, &path).expect("renommage");

        let store = RedbStore::open(&path, "t1", NODE).expect("journal");
        assert_eq!(store.pending_reset(), Some(&report));
    }

    /// Panne du support au `at`-ième accès en lecture, compté depuis zéro.
    #[derive(Debug, Clone, Copy)]
    struct Fault {
        at: usize,
        kind: ErrorKind,
        /// Vrai si tout accès suivant panique, comme `redb` peut le faire après une erreur.
        then_panics: bool,
    }

    const NO_FAULT: Fault = Fault {
        at: usize::MAX,
        kind: ErrorKind::Other,
        then_panics: false,
    };

    #[derive(Debug)]
    struct Faulty {
        inner: FileBackend,
        accesses: Arc<AtomicUsize>,
        fault: Fault,
    }

    impl Faulty {
        fn access(&self) -> Result<(), BackendError> {
            let number = self.accesses.fetch_add(1, Ordering::Relaxed);
            if number == self.fault.at {
                return Err(BackendError::Io(self.fault.kind.into()));
            }
            assert!(
                !(self.fault.then_panics && number > self.fault.at),
                "support perdu"
            );
            Ok(())
        }
    }

    impl StorageBackend for Faulty {
        fn len(&self) -> Result<u64, BackendError> {
            self.access()?;
            self.inner.len()
        }
        fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
            self.access()?;
            self.inner.read(offset, out)
        }
        fn set_len(&self, len: u64) -> Result<(), BackendError> {
            self.inner.set_len(len)
        }
        fn sync_data(&self) -> Result<(), BackendError> {
            self.inner.sync_data()
        }
        fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
            self.inner.write(offset, data)
        }
        fn close(&self) -> Result<(), BackendError> {
            self.inner.close()
        }
    }

    /// Support en panne selon `fault`, les accès étant comptés dans `accesses` d'un fichier
    /// ouvert à l'autre.
    fn faulty(fault: Fault, accesses: &Arc<AtomicUsize>) -> impl Fn(fs::File) -> Gate {
        let accesses = accesses.clone();
        move |file| {
            Gate::over(Box::new(Faulty {
                inner: FileBackend::new(file),
                accesses: accesses.clone(),
                fault,
            }))
        }
    }

    const REGISTRY: usize = 50;

    /// Retire le dossier `0` avec tout son contenu, test échoué compris.
    struct Directory(PathBuf);

    impl Drop for Directory {
        fn drop(&mut self) {
            // Sans vérifier : paniquer pendant l'échec d'un test arrêterait le processus.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Journal de 100 opérations, dont `REGISTRY` de `_mx`, écrit en une seule validation, dans un
    /// dossier à soi, en mémoire là où `/dev/shm` existe.
    fn journal(name: &str) -> (Directory, PathBuf) {
        let memory = Path::new("/dev/shm");
        let root = if memory.is_dir() {
            memory.to_path_buf()
        } else {
            std::env::temp_dir()
        };
        let directory = root.join(format!("mx-fault-{name}-{}", std::process::id()));
        fs::create_dir_all(&directory).expect("dossier");
        let path = directory.join("journal.redb");
        let directory = Directory(directory);
        let database = Database::create(&path).expect("redb");
        initialise(&database, "t1", NODE).expect("tables");
        let signer = Ed25519Signer::from_seed([1; 32]);
        let write = database.begin_write().expect("écriture");
        {
            let mut table = write.open_table(OPERATIONS).expect("table");
            for number in 0..100_u64 {
                let name = if number % 2 == 0 {
                    format!("/t1/_mx/state/key/{number:016x}")
                } else {
                    format!("/t1/c1/state/track/{number}")
                };
                let op = Operation::new(
                    name.parse().expect("nom"),
                    Vec::new(),
                    Hlc::default()
                        .local_write(UnixMillis(number))
                        .expect("horloge"),
                    signer.public_key(),
                    Priority::Routine,
                    vec![0xAB; 64],
                )
                .expect("opération");
                let op = open(seal(&op, &signer).expect("scellement")).expect("ouverture");
                let row = checksum::seal(Arrival(number), &op.to_envelope().encode());
                table.insert(number, row.as_slice()).expect("ligne");
            }
        }
        write.commit().expect("validation");
        drop(database);
        (directory, path)
    }

    fn damage_the_schema(path: &Path) {
        let database = Database::open(path).expect("redb");
        let write = database.begin_write().expect("écriture");
        write
            .open_table(METADATA)
            .expect("table")
            .insert(SCHEMA_KEY, [0; 2].as_slice())
            .expect("schéma");
        write.commit().expect("validation");
    }

    /// Met à zéro une page de lignes, au milieu de celles qui portent des opérations `_mx`.
    fn damage_a_page(path: &Path) {
        let mut image = fs::read(path).expect("lecture");
        let pages: Vec<_> = (0..image.len() / 4096)
            .filter(|page| {
                image[page * 4096..(page + 1) * 4096]
                    .windows(14)
                    .any(|seen| seen == b"/t1/_mx/state/")
            })
            .collect();
        let page = pages[pages.len() / 2] * 4096;
        image[page..page + 4096].fill(0);
        fs::write(path, image).expect("écriture");
    }

    /// Fait tomber en panne chaque accès en lecture de la remise à zéro de `path`, tour à tour :
    /// aucun ne la laisse réussir ni toucher au fichier. Puis, sans panne, elle reprend
    /// `recovered` opérations.
    fn fail_every_read_of_a_reset(path: &Path, recovered: usize, then_panics: bool) {
        let image = fs::read(path).expect("lecture");
        let accesses = Arc::new(AtomicUsize::new(0));
        let healthy = faulty(NO_FAULT, &accesses);
        judge(path, "t1", NODE, &healthy).expect("abîmé");
        assert_eq!(
            salvage(path, "t1", &healthy).expect("reprise").len(),
            recovered
        );
        let total = accesses.load(Ordering::Relaxed);

        let mut wrong = Vec::new();
        for at in 0..total {
            let accesses = Arc::new(AtomicUsize::new(0));
            let fault = Fault {
                at,
                kind: ErrorKind::Other,
                then_panics,
            };
            match replace(path, "t1", NODE, &faulty(fault, &accesses)) {
                Err(RedbOpenError::Io(ErrorKind::Other)) => {
                    assert!(fs::read(path).expect("lecture") == image, "{at} : changé");
                    assert!(!kept(path, 1).exists(), "{at} : ancien conservé");
                }
                other => {
                    wrong.push((at, other.map(|report| report.recovered)));
                    fs::write(path, &image).expect("écriture");
                    let _ = fs::remove_file(kept(path, 1));
                }
            }
        }
        assert!(
            wrong.is_empty(),
            "{} accès sur {total}, {recovered} reprises sans panne : {wrong:?}",
            wrong.len()
        );

        let report = replace(path, "t1", NODE, &Gate::new).expect("remise à zéro");
        assert_eq!(report.recovered, recovered);
    }

    #[test]
    fn a_read_error_during_a_reset_replaces_nothing() {
        let (_directory, path) = journal("lecture");
        damage_the_schema(&path);
        fail_every_read_of_a_reset(&path, REGISTRY, false);
    }

    /// Les deux sens de la reprise s'arrêtent à la page abîmée, et une panne s'y ajoute.
    #[test]
    fn a_read_error_on_a_journal_with_a_damaged_page_replaces_nothing() {
        let (_directory, path) = journal("page");
        damage_the_schema(&path);
        damage_a_page(&path);
        let readable = salvage(&path, "t1", &Gate::new).expect("reprise").len();
        assert!((1..REGISTRY).contains(&readable), "{readable}");
        fail_every_read_of_a_reset(&path, readable, false);
    }

    #[test]
    fn a_read_error_followed_by_panics_replaces_nothing() {
        let (_directory, path) = journal("panique");
        damage_the_schema(&path);
        fail_every_read_of_a_reset(&path, REGISTRY, true);
    }

    /// Une panne prise pour un dégât ferait dire abîmé un journal sain, ou d'un format inconnu.
    #[test]
    fn a_read_error_during_an_opening_is_an_access_error() {
        for damaged in [false, true] {
            let (_directory, path) = journal(if damaged { "ouvre-abime" } else { "ouvre-sain" });
            if damaged {
                damage_the_schema(&path);
            }
            let image = fs::read(&path).expect("lecture");
            let open = |fault, accesses: &Arc<AtomicUsize>| {
                let lock = files::lock(&path).expect("verrou");
                RedbStore::open_locked(&path, lock, "t1", NODE, &faulty(fault, accesses))
            };
            let accesses = Arc::new(AtomicUsize::new(0));
            let opened = open(NO_FAULT, &accesses);
            assert_eq!(opened.is_err(), damaged);
            // Lu avant la fermeture, qui lit à son tour.
            let total = accesses.load(Ordering::Relaxed);
            drop(opened);
            fs::write(&path, &image).expect("écriture");

            let mut wrong = Vec::new();
            for at in 0..total {
                // `InvalidData` venu de `redb` dit un fichier étranger ; venu du support, non.
                for kind in [ErrorKind::Other, ErrorKind::InvalidData] {
                    let fault = Fault {
                        at,
                        kind,
                        then_panics: false,
                    };
                    match open(fault, &Arc::default()) {
                        Err(RedbOpenError::Io(seen)) if seen == kind => {}
                        other => wrong.push((at, kind, other.map(drop))),
                    }
                    fs::write(&path, &image).expect("écriture");
                }
            }
            assert!(
                wrong.is_empty(),
                "abîmé {damaged}, {} cas sur {total} accès : {wrong:?}",
                wrong.len()
            );
        }
    }
}
