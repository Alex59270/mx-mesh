//! Support de `redb` qui retient les écritures : rien ne touche le fichier tant que le journal
//! n'est pas accepté. `redb` écrit dès l'ouverture (en-tête, réparation) et à la fermeture, y
//! compris pour un fichier qu'il ou nous refusons ensuite.

use std::fs::File;
use std::io::ErrorKind;
use std::ops::Bound;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use redb::backends::FileBackend;
use redb::{BackendError, Builder, Database, StorageBackend};

use crate::RedbOpenError;

/// Cache de `redb`, à la place de son 1 Gio par défaut.
pub(crate) const CACHE_BYTES: usize = 16 * 1024 * 1024;

/// Écriture retenue, dans l'ordre où `redb` l'a demandée.
#[derive(Debug)]
enum Change {
    Write(u64, Vec<u8>),
    Resize(u64),
    Sync,
}

#[derive(Debug)]
struct Shared {
    file: Box<dyn StorageBackend>,
    /// `None` une fois le fichier accepté : les appels vont droit au fichier.
    held: Mutex<Option<Vec<Change>>>,
    /// Première erreur d'accès du fichier en lecture.
    failure: OnceLock<ErrorKind>,
}

#[derive(Debug, Clone)]
pub(crate) struct Gate(Arc<Shared>);

/// Monte le support de `redb` sur le fichier ouvert. Les tests y glissent des pannes.
pub(crate) type Support<'a> = &'a dyn Fn(File) -> Gate;

fn end(offset: u64, length: usize) -> Result<u64, BackendError> {
    u64::try_from(length)
        .ok()
        .and_then(|length| offset.checked_add(length))
        .ok_or_else(|| BackendError::Io(ErrorKind::InvalidInput.into()))
}

/// Copie dans `out`, lu à `offset`, la part de `data`, écrit à `at`, qui le recouvre.
fn overlay(out: &mut [u8], offset: u64, data: &[u8], at: u64) {
    let into = usize::try_from(at.saturating_sub(offset)).unwrap_or(usize::MAX);
    let from = usize::try_from(offset.saturating_sub(at)).unwrap_or(usize::MAX);
    if let (Some(out), Some(data)) = (out.get_mut(into..), data.get(from..)) {
        for (byte, written) in out.iter_mut().zip(data) {
            *byte = *written;
        }
    }
}

impl Gate {
    pub(crate) fn new(file: File) -> Self {
        Self::over(Box::new(FileBackend::new(file)))
    }

    pub(crate) fn over(file: Box<dyn StorageBackend>) -> Self {
        Self(Arc::new(Shared {
            file,
            held: Mutex::new(Some(Vec::new())),
            failure: OnceLock::new(),
        }))
    }

    /// Base ouverte avec ce support, fichier vérifié en entier si `check`.
    pub(crate) fn database(&self, check: bool) -> Result<Database, redb::Error> {
        let mut builder = Builder::new();
        builder.set_check_integrity_on_open(check);
        builder.set_cache_size(CACHE_BYTES);
        Ok(builder.create_with_backend(self.clone())?)
    }

    /// Retient la première erreur de lecture du fichier. Une fin de fichier prématurée n'en est
    /// pas une : elle vient du contenu.
    fn noted<T>(&self, done: Result<T, BackendError>) -> Result<T, BackendError> {
        if let Err(BackendError::Io(error)) = &done {
            if error.kind() != ErrorKind::UnexpectedEof {
                // Déjà retenue : la première reste.
                let _ = self.0.failure.set(error.kind());
            }
        }
        done
    }

    /// Échoue si une lecture du fichier a échoué, quoi que `redb` en ait fait : il peut ensuite
    /// répondre autre chose, paniquer, ou rendre moins que le fichier ne porte.
    pub(crate) fn check(&self) -> Result<(), RedbOpenError> {
        match self.0.failure.get() {
            Some(kind) => Err(RedbOpenError::Io(*kind)),
            None => Ok(()),
        }
    }

    fn held(&self) -> MutexGuard<'_, Option<Vec<Change>>> {
        self.0.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Rejoue sur le fichier les écritures retenues, synchronisations comprises, puis laisse
    /// passer les suivantes. Sur une erreur, les suivantes restent retenues.
    pub(crate) fn release(&self) -> Result<(), BackendError> {
        let mut held = self.held();
        for change in held.iter().flatten() {
            match change {
                Change::Write(offset, data) => self.0.file.write(*offset, data)?,
                Change::Resize(length) => self.0.file.set_len(*length)?,
                Change::Sync => self.0.file.sync_data()?,
            }
        }
        *held = None;
        Ok(())
    }
}

impl StorageBackend for Gate {
    fn len(&self) -> Result<u64, BackendError> {
        let held = self.held();
        let mut length = self.noted(self.0.file.len())?;
        for change in held.iter().flatten() {
            match change {
                Change::Write(offset, data) => length = length.max(end(*offset, data.len())?),
                Change::Resize(resized) => length = *resized,
                Change::Sync => {}
            }
        }
        Ok(length)
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
        if self.held().is_none() {
            return self.noted(self.0.file.read(offset, out));
        }
        if end(offset, out.len())? > self.len()? {
            return Err(BackendError::Io(ErrorKind::UnexpectedEof.into()));
        }
        out.fill(0);
        let on_disk = self.noted(self.0.file.len())?.saturating_sub(offset);
        let on_disk = usize::try_from(on_disk).map_or(out.len(), |n| n.min(out.len()));
        if let Some(part) = out.get_mut(..on_disk) {
            self.noted(self.0.file.read(offset, part))?;
        }
        for change in self.held().iter().flatten() {
            match change {
                Change::Write(at, data) => overlay(out, offset, data, *at),
                Change::Resize(length) => {
                    let kept = usize::try_from(length.saturating_sub(offset)).ok();
                    if let Some(cut) = kept.and_then(|kept| out.get_mut(kept..)) {
                        cut.fill(0);
                    }
                }
                Change::Sync => {}
            }
        }
        Ok(())
    }

    fn set_len(&self, len: u64) -> Result<(), BackendError> {
        match self.held().as_mut() {
            Some(changes) => changes.push(Change::Resize(len)),
            None => return self.0.file.set_len(len),
        }
        Ok(())
    }

    fn sync_data(&self) -> Result<(), BackendError> {
        match self.held().as_mut() {
            Some(changes) => changes.push(Change::Sync),
            None => return self.0.file.sync_data(),
        }
        Ok(())
    }

    fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
        match self.held().as_mut() {
            Some(changes) => changes.push(Change::Write(offset, data.to_vec())),
            None => return self.0.file.write(offset, data),
        }
        Ok(())
    }

    fn close(&self) -> Result<(), BackendError> {
        self.0.file.close()
    }

    fn try_lock_range(&self, start: Bound<u64>, end: Bound<u64>) -> Result<bool, BackendError> {
        self.0.file.try_lock_range(start, end)
    }

    fn try_lock_shared_range(
        &self,
        start: Bound<u64>,
        end: Bound<u64>,
    ) -> Result<bool, BackendError> {
        self.0.file.try_lock_shared_range(start, end)
    }

    fn lock_range(&self, start: Bound<u64>, end: Bound<u64>) -> Result<(), BackendError> {
        self.0.file.lock_range(start, end)
    }

    fn lock_shared_range(&self, start: Bound<u64>, end: Bound<u64>) -> Result<(), BackendError> {
        self.0.file.lock_shared_range(start, end)
    }

    fn unlock_range(&self, start: Bound<u64>, end: Bound<u64>) -> Result<(), BackendError> {
        self.0.file.unlock_range(start, end)
    }

    fn query_lock_range(&self, start: Bound<u64>, end: Bound<u64>) -> Result<bool, BackendError> {
        self.0.file.query_lock_range(start, end)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use redb::backends::InMemoryBackend;
    use redb::{ReadableDatabase, ReadableTable, TableDefinition};

    use super::*;

    /// Support qui compte les synchronisations reçues.
    #[derive(Debug)]
    struct Counting {
        inner: InMemoryBackend,
        syncs: Arc<AtomicUsize>,
    }

    impl StorageBackend for Counting {
        fn len(&self) -> Result<u64, BackendError> {
            self.inner.len()
        }
        fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
            self.inner.read(offset, out)
        }
        fn set_len(&self, len: u64) -> Result<(), BackendError> {
            self.inner.set_len(len)
        }
        fn sync_data(&self) -> Result<(), BackendError> {
            self.syncs.fetch_add(1, Ordering::Relaxed);
            self.inner.sync_data()
        }
        fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
            self.inner.write(offset, data)
        }
    }

    #[test]
    fn every_held_sync_is_replayed_at_release() {
        let syncs = Arc::new(AtomicUsize::new(0));
        let gate = Gate::over(Box::new(Counting {
            inner: InMemoryBackend::new(),
            syncs: syncs.clone(),
        }));
        gate.set_len(1).expect("taille");
        gate.sync_data().expect("synchronisation");
        gate.write(0, &[1]).expect("écriture");
        gate.sync_data().expect("synchronisation");
        assert_eq!(syncs.load(Ordering::Relaxed), 0);
        gate.release().expect("rejeu");
        assert_eq!(syncs.load(Ordering::Relaxed), 2);
    }

    /// Support qui compte les lectures reçues.
    #[derive(Debug)]
    struct Reads {
        inner: InMemoryBackend,
        count: Arc<AtomicUsize>,
    }

    impl StorageBackend for Reads {
        fn len(&self) -> Result<u64, BackendError> {
            self.inner.len()
        }
        fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
            self.count.fetch_add(1, Ordering::Relaxed);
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
    }

    /// Lectures du support au second parcours d'une table d'environ `mebibytes` Mio.
    fn reads_of_a_second_scan(mebibytes: u64) -> usize {
        const TABLE: TableDefinition<u64, &[u8]> = TableDefinition::new("t");
        let count = Arc::new(AtomicUsize::new(0));
        let gate = Gate::over(Box::new(Reads {
            inner: InMemoryBackend::new(),
            count: count.clone(),
        }));
        let database = gate.database(false).expect("base");
        gate.release().expect("rejeu");
        let transaction = database.begin_write().expect("écriture");
        {
            let mut table = transaction.open_table(TABLE).expect("table");
            for key in 0..mebibytes * 512 {
                table.insert(key, [0; 2000].as_slice()).expect("ligne");
            }
        }
        transaction.commit().expect("validation");
        let scan = || {
            let transaction = database.begin_read().expect("lecture");
            let table = transaction.open_table(TABLE).expect("table");
            for row in table.iter().expect("parcours") {
                row.expect("ligne");
            }
        };
        scan();
        let first = count.load(Ordering::Relaxed);
        scan();
        count.load(Ordering::Relaxed) - first
    }

    #[test]
    fn the_cache_holds_eight_mebibytes_of_rows_but_not_twenty_four() {
        assert_eq!(reads_of_a_second_scan(8), 0);
        assert_ne!(reads_of_a_second_scan(24), 0);
    }

    /// Support qui rend les erreurs `0` une à une, en partant de la dernière, puis réussit.
    #[derive(Debug)]
    struct Erring(Mutex<Vec<ErrorKind>>);

    impl StorageBackend for Erring {
        fn len(&self) -> Result<u64, BackendError> {
            Ok(1)
        }
        fn read(&self, _: u64, _: &mut [u8]) -> Result<(), BackendError> {
            match self.0.lock().expect("verrou").pop() {
                Some(kind) => Err(BackendError::Io(kind.into())),
                None => Ok(()),
            }
        }
        fn set_len(&self, _: u64) -> Result<(), BackendError> {
            Ok(())
        }
        fn sync_data(&self) -> Result<(), BackendError> {
            Ok(())
        }
        fn write(&self, _: u64, _: &[u8]) -> Result<(), BackendError> {
            Ok(())
        }
    }

    #[test]
    fn the_first_access_error_is_kept_and_a_premature_end_is_not_one() {
        let errors = vec![
            ErrorKind::PermissionDenied,
            ErrorKind::Other,
            ErrorKind::UnexpectedEof,
        ];
        let gate = Gate::over(Box::new(Erring(Mutex::new(errors))));
        assert!(read(&gate, 0, 1).is_err());
        assert!(gate.check().is_ok());
        assert!(read(&gate, 0, 1).is_err());
        assert!(read(&gate, 0, 1).is_err());
        assert!(read(&gate, 0, 1).is_ok());
        let kept = gate.check();
        assert!(
            matches!(kept, Err(RedbOpenError::Io(ErrorKind::Other))),
            "{kept:?}"
        );
    }

    fn read(gate: &Gate, offset: u64, length: usize) -> Result<Vec<u8>, BackendError> {
        let mut out = vec![0xEE; length];
        gate.read(offset, &mut out)?;
        Ok(out)
    }

    /// Support qui note les appels de verrou et de fermeture, et répond `answer`.
    #[derive(Debug)]
    struct Locking {
        calls: Arc<Mutex<Vec<&'static str>>>,
        answer: bool,
    }

    impl Locking {
        fn note(&self, call: &'static str) {
            self.calls.lock().expect("verrou").push(call);
        }
    }

    impl StorageBackend for Locking {
        fn len(&self) -> Result<u64, BackendError> {
            Ok(0)
        }
        fn read(&self, _: u64, _: &mut [u8]) -> Result<(), BackendError> {
            Ok(())
        }
        fn set_len(&self, _: u64) -> Result<(), BackendError> {
            Ok(())
        }
        fn sync_data(&self) -> Result<(), BackendError> {
            Ok(())
        }
        fn write(&self, _: u64, _: &[u8]) -> Result<(), BackendError> {
            Ok(())
        }
        fn close(&self) -> Result<(), BackendError> {
            self.note("close");
            Ok(())
        }
        fn try_lock_range(&self, _: Bound<u64>, _: Bound<u64>) -> Result<bool, BackendError> {
            self.note("try_lock");
            Ok(self.answer)
        }
        fn try_lock_shared_range(
            &self,
            _: Bound<u64>,
            _: Bound<u64>,
        ) -> Result<bool, BackendError> {
            self.note("try_lock_shared");
            Ok(self.answer)
        }
        fn lock_range(&self, _: Bound<u64>, _: Bound<u64>) -> Result<(), BackendError> {
            self.note("lock");
            Ok(())
        }
        fn lock_shared_range(&self, _: Bound<u64>, _: Bound<u64>) -> Result<(), BackendError> {
            self.note("lock_shared");
            Ok(())
        }
        fn unlock_range(&self, _: Bound<u64>, _: Bound<u64>) -> Result<(), BackendError> {
            self.note("unlock");
            Ok(())
        }
        fn query_lock_range(&self, _: Bound<u64>, _: Bound<u64>) -> Result<bool, BackendError> {
            self.note("query");
            Ok(self.answer)
        }
    }

    #[test]
    fn locks_and_close_reach_the_file() {
        for answer in [false, true] {
            let calls = Arc::default();
            let gate = Gate::over(Box::new(Locking {
                calls: Arc::clone(&calls),
                answer,
            }));
            let all = (Bound::Unbounded, Bound::Unbounded);
            assert_eq!(gate.try_lock_range(all.0, all.1).expect("essai"), answer);
            assert_eq!(
                gate.try_lock_shared_range(all.0, all.1).expect("essai"),
                answer
            );
            gate.lock_range(all.0, all.1).expect("verrou");
            gate.lock_shared_range(all.0, all.1).expect("verrou");
            gate.unlock_range(all.0, all.1).expect("relâche");
            assert_eq!(
                gate.query_lock_range(all.0, all.1).expect("question"),
                answer
            );
            gate.close().expect("fermeture");
            assert_eq!(
                *calls.lock().expect("verrou"),
                [
                    "try_lock",
                    "try_lock_shared",
                    "lock",
                    "lock_shared",
                    "unlock",
                    "query",
                    "close"
                ]
            );
        }
    }

    #[test]
    fn writes_are_seen_at_once_and_reach_the_file_only_once_released() {
        let path = std::env::temp_dir().join(format!("mx-gate-{}", std::process::id()));
        std::fs::write(&path, [1, 2, 3, 4, 5, 6]).expect("fichier");
        let file = File::options()
            .read(true)
            .write(true)
            .open(&path)
            .expect("fichier");
        let gate = Gate::new(file);

        gate.write(1, &[9, 9]).expect("écriture");
        gate.set_len(2).expect("taille");
        assert_eq!(gate.len().expect("taille"), 2);
        gate.set_len(5).expect("taille");
        gate.write(4, &[7, 8]).expect("écriture");
        gate.sync_data().expect("synchronisation");
        assert_eq!(gate.len().expect("taille"), 6);
        assert_eq!(read(&gate, 0, 6).expect("lecture"), [1, 9, 0, 0, 7, 8]);
        assert_eq!(read(&gate, 2, 3).expect("lecture"), [0, 0, 7]);
        assert!(read(&gate, 5, 2).is_err());
        assert_eq!(std::fs::read(&path).expect("lecture"), [1, 2, 3, 4, 5, 6]);

        gate.release().expect("rejeu");
        assert_eq!(std::fs::read(&path).expect("lecture"), [1, 9, 0, 0, 7, 8]);
        gate.write(0, &[5]).expect("écriture");
        assert_eq!(std::fs::read(&path).expect("lecture"), [5, 9, 0, 0, 7, 8]);
        std::fs::remove_file(path).expect("retrait");
    }
}
