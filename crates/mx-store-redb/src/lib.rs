//! Implémentation persistante du port `Store` sur `redb`.
#![forbid(unsafe_code)]

mod checksum;
mod error;
mod files;
mod gate;
mod reset;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use mx_core::{
    Attestation, DataClass, EntityName, Envelope, Hlc, OpId, Operation, ParentPrefix, Priority,
    PublicKey, VerifiedOp,
};
use mx_ports::{Inserted, Store, StoreError, SyncDigest, SyncKey, SyncRange};
use mx_registry::RESERVED_CELL;
use mx_store_mem::MemStore;
use redb::{Database, Durability, ReadableDatabase, ReadableTable, TableDefinition, TableError};

pub use error::RedbOpenError;
use gate::Gate;
pub use reset::ResetReport;

/// Numéro d'arrivée → somme de contrôle et enveloppe encodée par `mx`.
const OPERATIONS: TableDefinition<u64, &[u8]> = TableDefinition::new("mx_operations");
const METADATA: TableDefinition<&[u8], &[u8]> = TableDefinition::new("mx_metadata");
const SCHEMA_KEY: &[u8] = b"schema";
const THEATRE_KEY: &[u8] = b"theatre";
const NODE_KEY: &[u8] = b"node_key";

/// Version de la disposition du fichier, écrite en 4 octets gros-boutistes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchemaVersion(pub u32);

const SCHEMA: SchemaVersion = SchemaVersion(2);

/// Rang d'une ligne du journal, dans l'ordre des insertions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrival(pub u64);

/// Journal sur disque, index en mémoire : chaque lecture vient d'un [`MemStore`] rempli à
/// l'ouverture.
#[derive(Debug)]
pub struct RedbStore {
    database: Database,
    memory: MemStore,
    next: Arrival,
    /// Ligne de l'`obs` retenue pour chaque entité, à retirer quand une autre la supplante.
    observations: BTreeMap<EntityName, Arrival>,
    /// Déclaré après `database` : relâché une fois la base fermée.
    lock: Option<File>,
}

impl RedbStore {
    /// Ouvre le journal de `node` dans `theatre`, ou le crée si le fichier est absent.
    /// Un fichier présent mais vide (0 octet) est refusé comme abîmé : l'hôte ne doit pas le créer
    /// d'avance. Les sommes de `redb` sont vérifiées sur tout le fichier, puis chaque ligne est
    /// contrôlée par sa somme et décodée. Seules les signatures des opérations de la cellule `_mx`
    /// sont revérifiées. Un journal refusé à la lecture garde ses octets : rien n'y est écrit
    /// avant qu'il soit accepté. Un fichier `<path>.lock` est créé à côté.
    ///
    /// `Ok` ne dit pas que le journal est authentique ni complet. La somme de contrôle détecte
    /// une ligne abîmée, pas une modification volontaire : qui écrit le fichier peut la
    /// recalculer, et une opération hors `_mx` est alors rendue telle qu'écrite, sans contrôle de
    /// sa signature. Ni une ligne retirée ni un fichier remplacé par une ancienne copie ne se
    /// voient, et un journal supprimé repart de zéro sans erreur.
    ///
    /// # Errors
    ///
    /// Une variante de [`RedbOpenError`] ; [`RedbOpenError::is_damaged`] dit si le journal est
    /// abîmé. Un dossier parent qui ne se force pas sur le disque est une erreur.
    pub fn open(
        path: impl AsRef<Path>,
        theatre: &str,
        node: PublicKey,
    ) -> Result<Self, RedbOpenError> {
        let path = files::resolve(path.as_ref());
        let lock = files::lock(&path)?;
        match fs::metadata(&path) {
            Ok(held) if held.len() > 0 => {}
            Ok(_) => return Err(RedbOpenError::Empty),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                create(&path, theatre, node)?;
            }
            Err(error) => return Err(files::io_error(error)),
        }
        Self::open_locked(&path, lock, theatre, node)
    }

    /// Ordre explicite de repartir de zéro : remplace le journal de `path` par un journal neuf qui
    /// ne reprend que les opérations `_mx` à la signature valide, et garde l'ancien fichier à
    /// côté. [`open`](Self::open) ne le fait jamais de lui-même.
    ///
    /// **Joindre un voisin avant d'écrire.** Une révocation qui n'a pas pu être reprise est
    /// oubliée jusqu'au rattrapage, et une écriture `state` faite avant peut passer pour une
    /// équivoque chez les pairs. Rien n'est interdit ensuite.
    ///
    /// `Ok` ne dit pas que toutes les opérations `_mx` ont été reprises, ni que le journal était
    /// abîmé : un journal sain est aussi remis à zéro. Seules les `_mx` dont le nom porte
    /// `theatre` sont reprises. Si le fichier est vide ou que `redb` ne l'ouvre pas, aucune ne
    /// l'est. Si ses métadonnées sont illisibles, ni le théâtre ni le nœud du fichier ne sont
    /// contrôlés.
    ///
    /// La remise à zéro retient les paniques de `redb` sur des pages abîmées : sous
    /// `panic = "abort"`, elles arrêtent le processus. Elle exige un système de fichiers à liens
    /// physiques : sur FAT ou exFAT, elle échoue sans rien remplacer.
    ///
    /// # Errors
    ///
    /// Une variante de [`RedbOpenError`]. Rien n'est remplacé si le fichier est absent, déjà
    /// ouvert ou inaccessible, d'un autre théâtre ou d'un autre nœud, de version inconnue, ou si
    /// c'est une base qui n'est pas un journal. Une erreur de disque pendant le remplacement
    /// laisse à `path` l'ancien journal ou le neuf, complet ; l'ancien peut déjà être conservé à
    /// côté.
    pub fn reset(
        path: impl AsRef<Path>,
        theatre: &str,
        node: PublicKey,
    ) -> Result<(Self, ResetReport), RedbOpenError> {
        let path = files::resolve(path.as_ref());
        let lock = files::lock(&path)?;
        let report = reset::replace(&path, theatre, node)?;
        Ok((Self::open_locked(&path, lock, theatre, node)?, report))
    }

    fn open_locked(
        path: &Path,
        lock: File,
        theatre: &str,
        node: PublicKey,
    ) -> Result<Self, RedbOpenError> {
        let (gate, mut store) = Self::examine(path, theatre, node)?;
        gate.release()
            .map_err(|error| redb::Error::from(redb::StorageError::from(error)))?;
        files::sync_parent(path)?;
        store.lock = Some(lock);
        Ok(store)
    }

    /// Lit le journal comme une ouverture, sans rien écrire : le fichier ne change qu'au
    /// relâchement du support rendu. Ce qui est refusé ici est ce que `open` refuse.
    fn examine(path: &Path, theatre: &str, node: PublicKey) -> Result<(Gate, Self), RedbOpenError> {
        let gate = Gate::new(files::journal(path)?);
        let store = Self::load(gate.database(true)?, theatre, node)?;
        Ok((gate, store))
    }

    fn load(database: Database, theatre: &str, node: PublicKey) -> Result<Self, RedbOpenError> {
        if is_blank(&database)? {
            initialise(&database, theatre, node)?;
        }
        check_identity(&database, theatre, node)?;
        let mut store = Self {
            database,
            memory: MemStore::new(),
            next: Arrival(0),
            observations: BTreeMap::new(),
            lock: None,
        };
        store.reload()?;
        Ok(store)
    }

    fn reload(&mut self) -> Result<(), RedbOpenError> {
        let read = self.database.begin_read().map_err(redb::Error::from)?;
        let table = read.open_table(OPERATIONS).map_err(redb::Error::from)?;
        for row in table.iter().map_err(redb::Error::from)? {
            let (number, bytes) = row.map_err(redb::Error::from)?;
            let arrival = Arrival(number.value());
            let op = verify(arrival, bytes.value())?;
            let entity = op.op().id().clone();
            let observation = op.op().class() == DataClass::Obs;
            if self.memory.insert(op)? == Inserted::New && observation {
                self.observations.insert(entity, arrival);
            }
            let next = number.value().checked_add(1);
            self.next = Arrival(next.ok_or(RedbOpenError::ArrivalExhausted)?);
        }
        Ok(())
    }

    /// Écrit la ligne et retire `superseded` dans la même validation, durable au retour.
    fn commit(
        &self,
        arrival: Arrival,
        bytes: &[u8],
        superseded: Option<Arrival>,
    ) -> Result<(), redb::Error> {
        let mut write = self.database.begin_write()?;
        write.set_durability(Durability::Immediate)?;
        {
            let mut table = write.open_table(OPERATIONS)?;
            table.insert(arrival.0, checksum::seal(arrival, bytes).as_slice())?;
            if let Some(old) = superseded {
                table.remove(old.0)?;
            }
        }
        write.commit()?;
        // `redb` peut revenir sans le dire à la validation précédente quand la dernière est
        // abîmée. Une seconde, vide, fait porter l'écriture aux deux.
        self.database.begin_write()?.commit()?;
        Ok(())
    }
}

/// Journal neuf mis en place d'un coup : une coupure laisse `path` tel qu'avant, jamais à moitié
/// écrit.
fn create(path: &Path, theatre: &str, node: PublicKey) -> Result<(), RedbOpenError> {
    // Avant d'écrire : un dossier qui ne se force pas ne reçoit rien.
    files::sync_parent(path)?;
    let (new, database) = blank_beside(path, theatre, node)?;
    drop(database);
    install(&new, path)
}

/// Journal vide préparé à côté de `path`, à mettre en place par [`install`].
fn blank_beside(
    path: &Path,
    theatre: &str,
    node: PublicKey,
) -> Result<(PathBuf, Database), RedbOpenError> {
    let new = files::beside(path, ".new");
    files::discard(&new)?;
    let database = Database::create(&new).map_err(redb::Error::from)?;
    initialise(&database, theatre, node)?;
    Ok((new, database))
}

/// Met `new` à la place de `path`, avec les droits du fichier remplacé.
fn install(new: &Path, path: &Path) -> Result<(), RedbOpenError> {
    if let Ok(replaced) = fs::metadata(path) {
        fs::set_permissions(new, replaced.permissions()).map_err(files::io_error)?;
    }
    File::open(new)
        .and_then(|file| file.sync_all())
        .map_err(files::io_error)?;
    fs::rename(new, path).map_err(files::io_error)?;
    files::sync_parent(path)
}

/// Vrai pour une base sans aucune table : créée à l'instant, ou dont la création de nos tables
/// n'a pas été validée.
fn is_blank(database: &Database) -> Result<bool, redb::Error> {
    let read = database.begin_read()?;
    Ok(read.list_tables()?.all(|_| false) && read.list_multimap_tables()?.all(|_| false))
}

fn initialise(database: &Database, theatre: &str, node: PublicKey) -> Result<(), redb::Error> {
    let write = database.begin_write()?;
    {
        let mut metadata = write.open_table(METADATA)?;
        metadata.insert(SCHEMA_KEY, SCHEMA.0.to_be_bytes().as_slice())?;
        metadata.insert(THEATRE_KEY, theatre.as_bytes())?;
        metadata.insert(NODE_KEY, node.0.as_slice())?;
        write.open_table(OPERATIONS)?;
    }
    write.commit()?;
    Ok(())
}

fn check_identity(
    database: &Database,
    theatre: &str,
    node: PublicKey,
) -> Result<(), RedbOpenError> {
    let read = database.begin_read().map_err(redb::Error::from)?;
    let metadata = match read.open_table(METADATA) {
        Ok(table) => table,
        Err(TableError::TableDoesNotExist(_)) => return Err(RedbOpenError::NotAJournal),
        Err(error) => return Err(redb::Error::from(error).into()),
    };
    let entry = |key: &[u8]| -> Result<Vec<u8>, RedbOpenError> {
        let value = metadata.get(key).map_err(redb::Error::from)?;
        Ok(value.ok_or(RedbOpenError::Metadata)?.value().to_vec())
    };
    let schema = entry(SCHEMA_KEY)?
        .try_into()
        .map_err(|_| RedbOpenError::Metadata)?;
    let found = SchemaVersion(u32::from_be_bytes(schema));
    if found != SCHEMA {
        return Err(RedbOpenError::UnsupportedSchema { found });
    }
    let found = entry(THEATRE_KEY)?;
    if found != theatre.as_bytes() {
        return Err(RedbOpenError::OtherTheatre { found });
    }
    let key = entry(NODE_KEY)?
        .try_into()
        .map_err(|_| RedbOpenError::Metadata)?;
    let found = PublicKey(key);
    if found != node {
        return Err(RedbOpenError::OtherNode { found });
    }
    Ok(())
}

fn verify(arrival: Arrival, row: &[u8]) -> Result<VerifiedOp, RedbOpenError> {
    let bytes = checksum::unseal(arrival, row).ok_or(RedbOpenError::Checksum { arrival })?;
    admit(arrival, bytes)
}

/// Décode une enveloppe du journal, et revérifie sa signature si elle est de la cellule `_mx`.
fn admit(arrival: Arrival, bytes: &[u8]) -> Result<VerifiedOp, RedbOpenError> {
    let envelope =
        Envelope::decode(bytes).map_err(|source| RedbOpenError::Decode { arrival, source })?;
    let opened = match envelope {
        Envelope::Unit { op, signature } if !is_registry(&op) => {
            Ok(trusted(op, Attestation::Unit(signature)))
        }
        Envelope::BatchProof {
            op,
            position,
            batch_size,
            siblings,
            root_signature,
        } if !is_registry(&op) => Ok(trusted(
            op,
            Attestation::BatchProof {
                position,
                batch_size,
                siblings,
                root_signature,
            },
        )),
        proof @ Envelope::BatchProof { .. } => mx_crypto::open_proof(proof),
        other => mx_crypto::open(other),
    };
    opened.map_err(|source| RedbOpenError::Verify { arrival, source })
}

fn is_registry(op: &Operation) -> bool {
    op.id().cell() == RESERVED_CELL
}

/// Opération hors `_mx` d'une ligne à la somme juste : crue sur la foi du fichier, qui est dans
/// la frontière de confiance.
fn trusted(op: Operation, attestation: Attestation) -> VerifiedOp {
    VerifiedOp::assume_verified(mx_crypto::op_id(&op), op, attestation)
}

/// Ordre de supplantation des `obs` du port.
fn rank(op: &VerifiedOp) -> (Hlc, PublicKey, OpId) {
    (op.op().hlc(), op.op().author(), op.id())
}

fn backend(error: impl std::fmt::Display) -> StoreError {
    StoreError::Backend(error.to_string())
}

// Une méthode à défaut oubliée ici répondrait juste, mais par le parcours générique du port.
#[deny(clippy::missing_trait_methods)]
impl Store for RedbStore {
    /// Une opération rendue [`Inserted::New`] est durable. Sur une erreur, la mémoire est
    /// inchangée, mais rien ne dit que le disque le soit : la réouverture tranche.
    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        if self.memory.get(&op.id())?.is_some() {
            return Ok(Inserted::AlreadyPresent);
        }
        let entity = op.op().id().clone();
        let observation = op.op().class() == DataClass::Obs;
        if observation
            && self
                .memory
                .latest_obs(&entity)?
                .is_some_and(|held| rank(&held) >= rank(&op))
        {
            return Ok(Inserted::AlreadyPresent);
        }
        let arrival = self.next;
        let next = arrival
            .0
            .checked_add(1)
            .ok_or_else(|| backend(RedbOpenError::ArrivalExhausted))?;
        let superseded = self
            .observations
            .get(&entity)
            .copied()
            .filter(|_| observation);
        self.commit(arrival, &op.to_envelope().encode(), superseded)
            .map_err(backend)?;
        self.next = Arrival(next);
        if observation {
            self.observations.insert(entity, arrival);
        }
        self.memory.insert(op)
    }

    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        self.memory.get(id)
    }

    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.memory.heads(entity)
    }

    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        self.memory.latest_obs(entity)
    }

    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        self.memory.missing_parents()
    }

    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        self.memory.sync_keys(after, limit)
    }

    fn ops_by_prefix(&self, prefix: ParentPrefix) -> Result<Vec<OpId>, StoreError> {
        self.memory.ops_by_prefix(prefix)
    }

    fn entity_ops(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.memory.entity_ops(entity)
    }

    fn entities_by_author(&self, author: &PublicKey) -> Result<Vec<EntityName>, StoreError> {
        self.memory.entities_by_author(author)
    }

    fn entities_by_author_page(
        &self,
        author: &PublicKey,
        after: Option<&EntityName>,
        limit: usize,
    ) -> Result<Vec<EntityName>, StoreError> {
        self.memory.entities_by_author_page(author, after, limit)
    }

    fn sync_keys_by_priority(
        &self,
        priority: Priority,
        after: Option<&SyncKey>,
        limit: usize,
    ) -> Result<Vec<SyncKey>, StoreError> {
        self.memory.sync_keys_by_priority(priority, after, limit)
    }

    fn sync_digest(&self, range: SyncRange, priority: Priority) -> Result<SyncDigest, StoreError> {
        self.memory.sync_digest(range, priority)
    }

    fn max_local_hlc(&self, author: &PublicKey) -> Result<Option<Hlc>, StoreError> {
        self.memory.max_local_hlc(author)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use mx_core::{Operation, UnixMillis};
    use mx_crypto::{open, seal, Ed25519Signer};
    use mx_ports::Signer;
    use redb::backends::InMemoryBackend;
    use redb::{BackendError, StorageBackend};

    use super::*;

    /// Support qui refuse de forcer les écritures une fois épuisé le nombre de synchronisations
    /// permises.
    #[derive(Debug)]
    struct Failing {
        inner: InMemoryBackend,
        syncs_left: Arc<AtomicUsize>,
    }

    impl StorageBackend for Failing {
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
            let left = self.syncs_left.load(Ordering::Relaxed);
            if left == 0 {
                return Err(BackendError::Io(std::io::ErrorKind::StorageFull.into()));
            }
            self.syncs_left.store(left - 1, Ordering::Relaxed);
            self.inner.sync_data()
        }
        fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
            self.inner.write(offset, data)
        }
    }

    fn observation(ms: u64) -> VerifiedOp {
        let signer = Ed25519Signer::from_seed([1; 32]);
        let op = Operation::new(
            "/t1/c1/obs/pos/a".parse().expect("nom"),
            Vec::new(),
            Hlc::default().local_write(UnixMillis(ms)).expect("horloge"),
            signer.public_key(),
            Priority::Routine,
            Vec::new(),
        )
        .expect("opération");
        open(seal(&op, &signer).expect("scellement")).expect("ouverture")
    }

    #[test]
    fn any_changed_byte_of_a_row_is_refused_by_the_checksum() {
        let arrival = Arrival(5);
        let envelope = observation(10).to_envelope().encode();
        let row = checksum::seal(arrival, &envelope);
        assert!(verify(arrival, &row).is_ok());
        for index in 0..row.len() {
            for flip in 1..=u8::MAX {
                let mut damaged = row.clone();
                damaged[index] ^= flip;
                let refused = verify(arrival, &damaged);
                assert!(
                    matches!(refused, Err(RedbOpenError::Checksum { arrival: a }) if a == arrival),
                    "octet {index} ^ {flip} : {refused:?}"
                );
            }
        }
    }

    #[test]
    fn a_row_of_up_to_four_bytes_is_refused() {
        for length in 0..=4 {
            let refused = verify(Arrival(0), &vec![0; length]);
            assert!(
                matches!(refused, Err(RedbOpenError::Checksum { .. })),
                "{length} octets : {refused:?}"
            );
        }
    }

    /// La première synchronisation est celle de l'écriture, la seconde celle qui la fait porter
    /// aux deux validations : sur l'échec de l'une comme de l'autre, rien n'est rendu `New`.
    #[test]
    fn a_failed_disk_write_leaves_the_memory_unchanged() {
        for allowed in [0, 1] {
            let syncs_left = Arc::new(AtomicUsize::new(usize::MAX));
            let backend = Failing {
                inner: InMemoryBackend::new(),
                syncs_left: syncs_left.clone(),
            };
            let database = Database::builder()
                .create_with_backend(backend)
                .expect("redb");
            let mut store = RedbStore::load(database, "t1", PublicKey([7; 32])).expect("journal");
            let (old, new) = (observation(10), observation(20));
            assert_eq!(store.insert(old.clone()), Ok(Inserted::New));

            syncs_left.store(allowed, Ordering::Relaxed);
            let refused = store.insert(new.clone());
            assert!(
                matches!(refused, Err(StoreError::Backend(_))),
                "{allowed} : {refused:?}"
            );
            assert_eq!(store.get(&new.id()), Ok(None));
            assert_eq!(store.latest_obs(old.op().id()), Ok(Some(old)));
        }
    }

    #[test]
    fn a_damaged_journal_is_told_apart_from_one_that_cannot_be_used() {
        use RedbOpenError as E;
        let arrival = Arrival(1);
        let damaged = [
            E::NotRedb,
            E::Truncated,
            E::Metadata,
            E::Checksum { arrival },
            E::Decode {
                arrival,
                source: mx_core::CodecError::Malformed,
            },
            E::Verify {
                arrival,
                source: mx_crypto::OpenError::InvalidSignature,
            },
            E::ArrivalExhausted,
            E::Index(StoreError::Backend(String::new())),
            E::Redb(Box::new(redb::Error::Corrupted(String::new()))),
            E::Redb(Box::new(redb::Error::UpgradeRequired(2))),
        ];
        for error in damaged {
            assert!(error.is_damaged(), "{error:?}");
        }
        let usable = [
            E::AlreadyOpen,
            E::Io(std::io::ErrorKind::PermissionDenied),
            E::NotAJournal,
            E::UnsupportedSchema {
                found: SchemaVersion(9),
            },
            E::OtherTheatre { found: Vec::new() },
            E::OtherNode {
                found: PublicKey([8; 32]),
            },
            E::Redb(Box::new(redb::Error::PreviousIo)),
        ];
        for error in usable {
            assert!(!error.is_damaged(), "{error:?}");
        }
    }
}
