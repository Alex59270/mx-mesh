//! Implémentation persistante du port `Store` sur `redb`.
#![forbid(unsafe_code)]

mod checksum;
#[cfg(test)]
mod cut;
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
use redb::backends::FileBackend;
use redb::{
    Database, Durability, ReadableDatabase, ReadableTable, TableDefinition, TableError,
    WriteTransaction,
};

pub use error::RedbOpenError;
use gate::{Gate, Support};
pub use reset::ResetReport;

/// Numéro d'arrivée → somme de contrôle et enveloppe encodée par `mx`.
const OPERATIONS: TableDefinition<u64, &[u8]> = TableDefinition::new("mx_operations");
const METADATA: TableDefinition<&[u8], &[u8]> = TableDefinition::new("mx_metadata");
const SCHEMA_KEY: &[u8] = b"schema";
const THEATRE_KEY: &[u8] = b"theatre";
const NODE_KEY: &[u8] = b"node_key";
/// Présente depuis une remise à zéro jusqu'à sa confirmation par l'hôte.
const RESET_KEY: &[u8] = b"pending_reset";

/// Version de la disposition du fichier, écrite en 4 octets gros-boutistes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchemaVersion(pub u32);

const SCHEMA: SchemaVersion = SchemaVersion(2);

/// Rang d'une ligne du journal, dans l'ordre des insertions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrival(pub u64);

/// Taille d'un fichier, en octets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FileSize(pub u64);

/// Journal sur disque, index en mémoire : chaque lecture vient d'un [`MemStore`] rempli à
/// l'ouverture.
///
/// [`Store::insert`] et [`Store::remove_obs`] ne changent que la mémoire : seul
/// [`Store::commit`] écrit le fichier, en une transaction. Détruire le journal ne valide rien.
#[derive(Debug)]
pub struct RedbStore {
    database: Database,
    memory: MemStore,
    next: Arrival,
    /// Ligne de l'`obs` retenue pour chaque entité, à retirer quand une autre la supplante.
    observations: BTreeMap<EntityName, Arrival>,
    /// Lignes à écrire (`Some`) ou à enlever (`None`) à la prochaine validation.
    pending_rows: BTreeMap<u64, Option<Vec<u8>>>,
    /// Une validation a échoué : le fichier n'est plus connu, aucune autre ne réussit.
    failed: bool,
    /// Remise à zéro que l'hôte n'a pas confirmée.
    pending: Option<ResetReport>,
    /// Déclaré après `database` : relâché une fois la base fermée.
    lock: Option<File>,
    /// Le fichier du journal, pour sa taille ; `None` sur un support sans fichier.
    file: Option<File>,
}

impl RedbStore {
    /// Ouvre le journal de `node` dans `theatre`, ou le crée si le fichier est absent.
    /// Un fichier présent mais vide (0 octet) est refusé comme abîmé : l'hôte ne doit pas le créer
    /// d'avance. Une base `redb` sans aucune table est remplie comme un journal neuf : elle repart
    /// de zéro, sans erreur. Les sommes de `redb` sont vérifiées sur tout le fichier, puis chaque
    /// ligne est contrôlée par sa somme et décodée. Seules les signatures des opérations de la
    /// cellule `_mx` sont revérifiées. Un journal refusé à la lecture garde ses octets : rien n'y
    /// est écrit avant qu'il soit accepté. Un fichier `<path>.lock` est créé à côté.
    ///
    /// Sous Unix, le journal et `<path>.lock` sont créés sans aucun droit pour le groupe ni pour
    /// les autres : en 0600, ou moins si l'`umask` en retire au propriétaire. Un journal existant
    /// garde ses droits et s'ouvre tel quel : s'il est plus ouvert, faire `chmod 600` sur lui et
    /// sur les `<path>.damaged-N`. Un `<path>.lock` existant est ramené à 0600, sauf s'il est un
    /// lien symbolique, s'il a un autre nom ou si le système le refuse ; `Ok` ne dit donc pas
    /// qu'il est privé. Ce retour à 0600 ferme un journal partagé par un groupe au second compte,
    /// qui ne peut plus ouvrir le verrou. Le verrou est ouvert en lecture et en écriture : en
    /// 0200, il est refusé. Sous Windows, ces fichiers reçoivent les droits que leur donne leur
    /// dossier, sans contrôle.
    ///
    /// `Ok` ne dit pas que le journal est authentique ni complet. La somme de contrôle détecte
    /// une ligne abîmée, pas une modification volontaire : qui écrit le fichier peut la
    /// recalculer, et une opération hors `_mx` est alors rendue telle qu'écrite, sans contrôle de
    /// sa signature. Ni une ligne retirée ni un fichier remplacé par une ancienne copie ne se
    /// voient, et un journal supprimé repart de zéro sans erreur.
    ///
    /// Après une remise à zéro, lisez [`pending_reset`](Self::pending_reset) : `open` réussit et ne
    /// le signale pas autrement.
    ///
    /// # Errors
    ///
    /// Une variante de [`RedbOpenError`] ; [`RedbOpenError::is_damaged`] dit si le journal est
    /// abîmé. Une erreur de lecture du support rend [`Io`](RedbOpenError::Io), jamais un journal
    /// abîmé. Un dossier parent qui ne se force pas sur le disque est une erreur. Sous Unix, un
    /// `<path>.lock` qui n'est pas un fichier ordinaire rend
    /// [`LockNotAFile`](RedbOpenError::LockNotAFile).
    pub fn open(
        path: impl AsRef<Path>,
        theatre: &str,
        node: PublicKey,
    ) -> Result<Self, RedbOpenError> {
        let path = files::resolve(path.as_ref());
        let lock = files::lock(&path)?;
        match fs::metadata(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                create(&path, theatre, node)?;
            }
            Err(error) => return Err(files::io_error(error)),
        }
        Self::open_locked(&path, lock, theatre, node, &Gate::new)
    }

    /// Ordre explicite de repartir de zéro sur un journal abîmé : remplace le journal de `path`
    /// par un journal neuf qui ne reprend que les opérations `_mx` à la signature valide, et garde
    /// l'ancien fichier à côté. [`open`](Self::open) ne le fait jamais de lui-même.
    ///
    /// Le fichier est d'abord jugé comme par `open`, sans être écrit. Seul un journal
    /// [abîmé](RedbOpenError::is_damaged) est remis à zéro, quel que soit le nœud ou le théâtre
    /// qu'on croit y lire.
    ///
    /// **Joindre un voisin avant d'écrire.** Une révocation qui n'a pas pu être reprise est
    /// oubliée jusqu'au rattrapage, et une écriture `state` faite avant peut passer pour une
    /// équivoque chez les pairs. La remise à zéro n'ajoute aucune interdiction, mais elle peut
    /// perdre l'enrôlement et les droits du nœud : si l'application ne les fournit pas, ses
    /// écritures hors `_mx` sont refusées jusqu'à ce qu'un voisin qui les a dans son journal les
    /// transmette. Le journal neuf garde l'avertissement jusqu'à
    /// [`acknowledge_reset`](Self::acknowledge_reset).
    ///
    /// Sous Unix, le journal neuf et l'ancien fichier conservé ont les droits de l'ancien journal.
    ///
    /// `Ok` ne dit pas que toutes les opérations `_mx` ont été reprises, ni que le fichier abîmé
    /// était un journal de ce nœud. Seules les `_mx` dont le nom porte `theatre` sont reprises. Si
    /// le fichier est vide ou que `redb` ne l'ouvre pas, aucune ne l'est.
    ///
    /// La remise à zéro retient les paniques de `redb` sur des pages abîmées : sous
    /// `panic = "abort"`, elles arrêtent le processus. Elle exige un système de fichiers à liens
    /// physiques : sur FAT ou exFAT, elle échoue sans rien remplacer.
    ///
    /// # Errors
    ///
    /// Une variante de [`RedbOpenError`]. Rien n'est conservé ni remplacé si le journal est sain
    /// ([`NotDamaged`](RedbOpenError::NotDamaged)), absent, déjà ouvert ou inaccessible, si son
    /// verrou est refusé comme par `open`, si c'est
    /// un fichier sain d'un autre théâtre, d'un autre nœud ou de version inconnue, ou une base
    /// `redb` sans les tables d'un journal, même vide. De même pour une erreur de lecture du
    /// support pendant le jugement ou la reprise ([`Io`](RedbOpenError::Io)). Une erreur de disque
    /// pendant le remplacement laisse à `path` l'ancien journal ou le neuf, complet ; l'ancien
    /// peut déjà être conservé à côté.
    pub fn reset(
        path: impl AsRef<Path>,
        theatre: &str,
        node: PublicKey,
    ) -> Result<(Self, ResetReport), RedbOpenError> {
        let path = files::resolve(path.as_ref());
        let lock = files::lock(&path)?;
        let report = reset::replace(&path, theatre, node, &Gate::new)?;
        let store = Self::open_locked(&path, lock, theatre, node, &Gate::new)?;
        Ok((store, report))
    }

    /// Nombre d'opérations que les lectures rendent, validées ou non. Une `obs` supplantée ou
    /// enlevée n'en est plus.
    #[must_use]
    pub fn len(&self) -> usize {
        self.memory.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.memory.is_empty()
    }

    /// Taille du fichier du journal, telle que le système de fichiers la donne : `redb` la fait
    /// grandir par paliers, ce qui n'est pas validé n'y est pas, et elle ne baisse pas forcément
    /// après un retrait. Ce n'est ni la place occupée par les opérations, ni celle des autres
    /// fichiers du journal.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] si le système ne la donne pas.
    pub fn file_size(&self) -> Result<FileSize, StoreError> {
        let file = self
            .file
            .as_ref()
            .ok_or_else(|| backend("journal sans fichier"))?;
        Ok(FileSize(file.metadata().map_err(backend)?.len()))
    }

    /// La remise à zéro que [`acknowledge_reset`](Self::acknowledge_reset) n'a pas encore
    /// confirmée : rendue après [`reset`](Self::reset) puis à chaque ouverture, même après un
    /// arrêt brutal.
    ///
    /// L'hôte la lit **à chaque démarrage**, avant de donner le journal au moteur, transmet
    /// l'avertissement à l'opérateur, puis confirme. `preserved` est nommé d'après le chemin
    /// ouvert : rien ne dit que l'ancien fichier y soit encore.
    #[must_use]
    pub fn pending_reset(&self) -> Option<&ResetReport> {
        self.pending.as_ref()
    }

    /// Confirme que l'opérateur a reçu l'avertissement : il n'est plus redonné. Sans remise à
    /// zéro en attente, rien n'est écrit.
    ///
    /// Ne confirmez qu'une fois l'avertissement transmis : il peut ainsi être vu deux fois, si
    /// une coupure survient entre les deux, mais il n'est pas perdu.
    ///
    /// Une seconde remise à zéro avant la confirmation remplace l'avertissement par le sien ; les
    /// deux anciens fichiers restent.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] : [`pending_reset`](Self::pending_reset) la rend encore, mais la
    /// réouverture peut la trouver déjà effacée.
    pub fn acknowledge_reset(&mut self) -> Result<(), StoreError> {
        if self.pending.is_none() {
            return Ok(());
        }
        self.durably(|write| {
            write.open_table(METADATA)?.remove(RESET_KEY)?;
            Ok(())
        })
        .map_err(backend)?;
        self.pending = None;
        Ok(())
    }

    fn open_locked(
        path: &Path,
        lock: File,
        theatre: &str,
        node: PublicKey,
        support: Support<'_>,
    ) -> Result<Self, RedbOpenError> {
        let gate = gate_on(path, support)?;
        let examined = Self::examine(&gate, path, theatre, node);
        gate.check()?;
        let (mut store, _) = examined?;
        gate.release()
            .map_err(|error| redb::Error::from(redb::StorageError::from(error)))?;
        files::sync_parent(path)?;
        store.lock = Some(lock);
        store.file = Some(File::open(path).map_err(files::io_error)?);
        Ok(store)
    }

    /// Lit le journal de `gate` comme une ouverture, sans rien écrire : le fichier ne change qu'au
    /// relâchement du support. Ce qui est refusé ici est ce que `open` refuse. Le booléen dit que
    /// la base n'avait aucune table.
    fn examine(
        gate: &Gate,
        path: &Path,
        theatre: &str,
        node: PublicKey,
    ) -> Result<(Self, bool), RedbOpenError> {
        let database = gate.database(true)?;
        let blank = is_blank(&database)?;
        let mut store = Self::load(database, theatre, node)?;
        store.pending = reset::pending(&store.database, path)?;
        Ok((store, blank))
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
            pending_rows: BTreeMap::new(),
            failed: false,
            pending: None,
            lock: None,
            file: None,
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

    /// Note la ligne `arrival` à enlever. Une ligne pas encore écrite est seulement oubliée.
    fn drop_row(&mut self, arrival: Arrival) {
        if self.pending_rows.remove(&arrival.0).is_none() {
            self.pending_rows.insert(arrival.0, None);
        }
    }

    /// Écrit en une transaction les lignes en attente.
    fn flush(&mut self) -> Result<(), redb::Error> {
        if self.failed {
            return Err(redb::Error::PreviousIo);
        }
        if self.pending_rows.is_empty() {
            return Ok(());
        }
        let written = self.durably(|write| {
            let mut table = write.open_table(OPERATIONS)?;
            for (&arrival, row) in &self.pending_rows {
                match row {
                    Some(row) => table.insert(arrival, row.as_slice())?,
                    None => table.remove(arrival)?,
                };
            }
            Ok(())
        });
        match written {
            Ok(()) => self.pending_rows.clear(),
            Err(_) => self.failed = true,
        }
        written
    }

    /// Valide ce que `change` écrit, durable au retour.
    fn durably(
        &self,
        change: impl FnOnce(&WriteTransaction) -> Result<(), redb::Error>,
    ) -> Result<(), redb::Error> {
        let mut write = self.database.begin_write()?;
        write.set_durability(Durability::Immediate)?;
        change(&write)?;
        write.commit()?;
        // `redb` peut revenir sans le dire à la validation précédente quand la dernière est
        // abîmée. Une seconde, vide, fait porter l'écriture aux deux.
        self.database.begin_write()?.commit()?;
        Ok(())
    }
}

/// Support monté sur le journal de `path`. Un fichier vide est refusé : `redb` en ferait une base
/// neuve, et y écrirait à la fermeture.
fn gate_on(path: &Path, support: Support<'_>) -> Result<Gate, RedbOpenError> {
    let file = files::journal(path)?;
    if file.metadata().map_err(files::io_error)?.len() == 0 {
        return Err(RedbOpenError::Empty);
    }
    Ok(support(file))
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
    // Créé ici : `redb` laisserait à l'`umask` le choix de ses droits.
    let file = files::create_private(&new)?;
    let database = Database::builder()
        .set_cache_size(gate::CACHE_BYTES)
        .create_with_backend(FileBackend::new(file))
        .map_err(redb::Error::from)?;
    initialise(&database, theatre, node)?;
    Ok((new, database))
}

/// Met `new` à la place de `path`, avec les droits du fichier remplacé.
fn install(new: &Path, path: &Path) -> Result<(), RedbOpenError> {
    let permissions = match fs::metadata(path) {
        Ok(replaced) => Some(replaced.permissions()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(files::io_error(error)),
    };
    // Ouvert en écriture, que Windows exige pour forcer un fichier, et avant de poser des droits
    // qui peuvent l'interdire.
    let file = fs::OpenOptions::new()
        .write(true)
        .open(new)
        .map_err(files::io_error)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions).map_err(files::io_error)?;
    }
    file.sync_all().map_err(files::io_error)?;
    drop(file);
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
    /// Une transaction, puis une seconde, vide. Après une erreur, toute validation de ce journal
    /// échoue : seule la réouverture dit ce que le fichier porte, tout le lot ou rien.
    fn commit(&mut self) -> Result<(), StoreError> {
        self.flush().map_err(backend)
    }

    /// Une opération rendue [`Inserted::New`] n'est dans le fichier qu'après
    /// [`commit`](Store::commit).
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
        let row = checksum::seal(arrival, &op.to_envelope().encode());
        let inserted = self.memory.insert(op)?;
        if let Some(old) = superseded {
            self.drop_row(old);
        }
        self.pending_rows.insert(arrival.0, Some(row));
        self.next = Arrival(next);
        if observation {
            self.observations.insert(entity, arrival);
        }
        Ok(inserted)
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

    /// La ligne ne quitte le fichier qu'à [`commit`](Store::commit).
    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
        let Some(&arrival) = self.observations.get(entity) else {
            return Ok(());
        };
        self.memory.remove_obs(entity)?;
        self.observations.remove(entity);
        self.drop_row(arrival);
        Ok(())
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
        inner: Arc<InMemoryBackend>,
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
        observation_of("/t1/c1/obs/pos/a", ms)
    }

    fn observation_of(entity: &str, ms: u64) -> VerifiedOp {
        let signer = Ed25519Signer::from_seed([1; 32]);
        let op = Operation::new(
            entity.parse().expect("nom"),
            Vec::new(),
            Hlc::default().local_write(UnixMillis(ms)).expect("horloge"),
            signer.public_key(),
            Priority::Routine,
            Vec::new(),
        )
        .expect("opération");
        open(seal(&op, &signer).expect("scellement")).expect("ouverture")
    }

    /// Le lot suit les entités, pas les `obs` reçues : 30 s à 1 000 `obs` par seconde sur 5
    /// entités font 5 lignes, puis autant à écrire et 5 à enlever.
    #[test]
    fn a_batch_grows_with_the_entities_and_not_with_the_observations_received() {
        let (mut store, ..) = failing();
        for (first, rows) in [(0, 5), (30_000, 10)] {
            for n in 0..30_000 {
                let entity = format!("/t1/c1/obs/pos/{}", n % 5);
                let op = observation_of(&entity, first + n + 1);
                assert_eq!(store.insert(op), Ok(Inserted::New));
            }
            assert_eq!(store.pending_rows.len(), rows);
            store.commit().expect("validation");
        }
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

    /// Journal en mémoire sur un support qui obéit à `syncs_left`, et ce support.
    fn failing() -> (RedbStore, Arc<InMemoryBackend>, Arc<AtomicUsize>) {
        let syncs_left = Arc::new(AtomicUsize::new(usize::MAX));
        let disk = Arc::new(InMemoryBackend::new());
        let database = Database::builder()
            .create_with_backend(Failing {
                inner: disk.clone(),
                syncs_left: syncs_left.clone(),
            })
            .expect("redb");
        let store = RedbStore::load(database, "t1", PublicKey([7; 32])).expect("journal");
        (store, disk, syncs_left)
    }

    /// `obs` que porte le fichier relu après une coupure, pour l'entité de `op`.
    fn reopened(disk: &InMemoryBackend, name: &str, op: &VerifiedOp) -> Option<VerifiedOp> {
        let path = std::env::temp_dir().join(format!("mx-{name}-{}", std::process::id()));
        fs::write(&path, bytes(disk)).expect("image");
        let store = RedbStore::open(&path, "t1", PublicKey([7; 32])).expect("journal");
        let held = store.latest_obs(op.op().id()).expect("lecture");
        drop(store);
        fs::remove_file(files::beside(&path, ".lock")).expect("retrait");
        fs::remove_file(path).expect("retrait");
        held
    }

    /// La première synchronisation est celle du lot, la seconde celle qui le fait porter aux deux
    /// validations : sur l'échec de l'une comme de l'autre, `commit` échoue, les fois suivantes
    /// aussi, et le fichier relu porte l'ancienne ligne ou la nouvelle.
    fn check_that_a_failed_commit_stays_failed(allowed: usize) {
        let (mut store, disk, syncs_left) = failing();
        let (old, new) = (observation(10), observation(20));
        assert_eq!(store.insert(old.clone()), Ok(Inserted::New));
        assert_eq!(store.commit(), Ok(()));

        syncs_left.store(allowed, Ordering::Relaxed);
        assert_eq!(store.insert(new.clone()), Ok(Inserted::New));
        for _ in 0..2 {
            let refused = store.commit();
            assert!(
                matches!(refused, Err(StoreError::Backend(_))),
                "{allowed} : {refused:?}"
            );
            syncs_left.store(usize::MAX, Ordering::Relaxed);
        }
        assert_eq!(store.latest_obs(old.op().id()), Ok(Some(new.clone())));
        let held = reopened(&disk, &format!("commit-{allowed}"), &old);
        assert!(
            held == Some(old) || held == Some(new),
            "{allowed} : {held:?}"
        );
    }

    #[test]
    fn a_commit_failing_at_the_first_sync_stays_failed_and_leaves_a_journal_that_opens() {
        check_that_a_failed_commit_stays_failed(0);
    }

    #[test]
    fn a_commit_failing_at_the_second_sync_stays_failed_and_leaves_a_journal_that_opens() {
        check_that_a_failed_commit_stays_failed(1);
    }

    /// Un retrait dont la validation échoue, à l'une ou l'autre synchronisation : l'`obs` reste
    /// absente des lectures, et le fichier relu la porte encore ou ne la porte plus.
    fn check_that_a_failed_removal_leaves_a_journal_that_opens(allowed: usize) {
        let (mut store, disk, syncs_left) = failing();
        let kept = observation(10);
        assert_eq!(store.insert(kept.clone()), Ok(Inserted::New));
        assert_eq!(store.commit(), Ok(()));

        syncs_left.store(allowed, Ordering::Relaxed);
        assert_eq!(store.remove_obs(kept.op().id()), Ok(()));
        let refused = store.commit();
        assert!(
            matches!(refused, Err(StoreError::Backend(_))),
            "{allowed} : {refused:?}"
        );
        assert_eq!(store.latest_obs(kept.op().id()), Ok(None));
        let held = reopened(&disk, &format!("removal-{allowed}"), &kept);
        assert!(held.is_none() || held == Some(kept), "{allowed} : {held:?}");
    }

    #[test]
    fn a_removal_failing_at_the_first_sync_leaves_a_journal_that_opens() {
        check_that_a_failed_removal_leaves_a_journal_that_opens(0);
    }

    #[test]
    fn a_removal_failing_at_the_second_sync_leaves_a_journal_that_opens() {
        check_that_a_failed_removal_leaves_a_journal_that_opens(1);
    }

    /// Même quand les changements qui suivent ne laissent plus rien à écrire : un `Ok` ferait
    /// croire le lot perdu rattrapé.
    #[test]
    fn a_commit_after_a_failure_fails_even_with_nothing_left_to_write() {
        let (mut store, _, syncs_left) = failing();
        let op = observation(10);
        assert_eq!(store.insert(op.clone()), Ok(Inserted::New));
        syncs_left.store(0, Ordering::Relaxed);
        assert!(store.commit().is_err());
        syncs_left.store(usize::MAX, Ordering::Relaxed);
        assert_eq!(store.remove_obs(op.op().id()), Ok(()));
        let refused = store.commit();
        assert!(
            matches!(refused, Err(StoreError::Backend(_))),
            "{refused:?}"
        );
    }

    /// Sans rien en attente après `prepare`, `commit` n'écrit rien : un support qui refuse tout ne
    /// le voit pas.
    fn check_that_a_commit_leaves_the_support_alone(prepare: fn(&mut RedbStore), case: &str) {
        let (mut store, _, syncs_left) = failing();
        syncs_left.store(0, Ordering::Relaxed);
        prepare(&mut store);
        assert_eq!(store.commit(), Ok(()), "{case}");
    }

    #[test]
    fn a_commit_on_a_new_journal_does_not_touch_the_support() {
        check_that_a_commit_leaves_the_support_alone(|_| {}, "journal neuf");
    }

    #[test]
    fn a_commit_after_removing_an_absent_observation_does_not_touch_the_support() {
        check_that_a_commit_leaves_the_support_alone(
            |store| assert_eq!(store.remove_obs(observation(10).op().id()), Ok(())),
            "rien à enlever",
        );
    }

    /// Une `obs` retirée avant d'avoir été écrite ne laisse rien en attente.
    #[test]
    fn a_commit_after_removing_an_unwritten_observation_does_not_touch_the_support() {
        check_that_a_commit_leaves_the_support_alone(
            |store| {
                let op = observation(10);
                assert_eq!(store.insert(op.clone()), Ok(Inserted::New));
                assert_eq!(store.remove_obs(op.op().id()), Ok(()));
            },
            "jamais écrite",
        );
    }

    /// Après une validation réussie, plus rien n'attend.
    #[test]
    fn a_committed_batch_is_not_written_again() {
        let (mut store, _, syncs_left) = failing();
        assert_eq!(store.insert(observation(10)), Ok(Inserted::New));
        assert_eq!(store.commit(), Ok(()));
        syncs_left.store(0, Ordering::Relaxed);
        assert_eq!(store.commit(), Ok(()));
    }

    /// Le fichier mis en place par renommage garde les droits de sa création.
    #[cfg(unix)]
    #[test]
    fn the_journal_prepared_beside_is_private() {
        use std::os::unix::fs::PermissionsExt;

        let directory = std::env::temp_dir().join(format!("mx-blank-{}", std::process::id()));
        fs::create_dir_all(&directory).expect("dossier");

        let prepared = blank_beside(&directory.join("journal"), "t1", PublicKey([7; 32]));
        let (new, database) = prepared.expect("journal neuf");

        let mode = fs::metadata(&new).expect("état").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        drop(database);
        fs::remove_dir_all(directory).expect("retrait");
    }

    /// Dossier à soi qui porte le fichier neuf à mettre en place.
    #[cfg(unix)]
    fn to_install(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let directory =
            std::env::temp_dir().join(format!("mx-install-{name}-{}", std::process::id()));
        fs::create_dir_all(&directory).expect("dossier");
        let (new, path) = (directory.join("neuf"), directory.join("journal"));
        fs::write(&new, b"neuf").expect("fichier neuf");
        (directory, new, path)
    }

    /// Les droits copiés ne doivent pas interdire d'ouvrir le fichier neuf en écriture.
    #[cfg(unix)]
    #[test]
    fn a_read_only_file_is_replaced_and_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let (directory, new, path) = to_install("droits");
        fs::write(&path, b"ancien").expect("ancien fichier");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).expect("droits");
        // Sauté si les droits sont sans effet pour ce compte (administrateur).
        if fs::OpenOptions::new().write(true).open(&path).is_err() {
            install(&new, &path).expect("mise en place");
            assert_eq!(fs::read(&path).expect("lecture"), b"neuf");
            let mode = fs::metadata(&path).expect("état").permissions().mode();
            assert_eq!(mode & 0o777, 0o400);
        }
        fs::remove_dir_all(directory).expect("retrait");
    }

    /// Une boucle de liens : les droits ne se lisent pas, alors que le renommage passerait.
    #[cfg(unix)]
    #[test]
    fn permissions_that_cannot_be_read_stop_the_replacement() {
        let (directory, new, path) = to_install("illisibles");
        std::os::unix::fs::symlink(&path, &path).expect("lien");

        let refused = install(&new, &path);

        assert!(matches!(refused, Err(RedbOpenError::Io(_))), "{refused:?}");
        assert!(fs::read_link(&path).is_ok(), "rien de remplacé");
        assert_eq!(fs::read(&new).expect("lecture"), b"neuf");
        fs::remove_dir_all(directory).expect("retrait");
    }

    /// Octets que le support porte, comme un processus tué les laisserait.
    fn bytes(disk: &InMemoryBackend) -> Vec<u8> {
        let length = usize::try_from(disk.len().expect("taille")).expect("taille");
        let mut out = vec![0; length];
        disk.read(0, &mut out).expect("lecture");
        out
    }

    /// Les deux synchronisations de la confirmation, chacune à son tour, puis une coupure : le
    /// fichier relu porte la trace ou ne la porte plus, et s'ouvre dans les deux cas.
    #[test]
    fn a_failed_acknowledgement_leaves_a_journal_that_opens() {
        for allowed in [0, 1] {
            let syncs_left = Arc::new(AtomicUsize::new(usize::MAX));
            let disk = Arc::new(InMemoryBackend::new());
            let database = Database::builder()
                .create_with_backend(Failing {
                    inner: disk.clone(),
                    syncs_left: syncs_left.clone(),
                })
                .expect("redb");
            let node = PublicKey([7; 32]);
            let mut store = RedbStore::load(database, "t1", node).expect("journal");
            store
                .durably(|write| {
                    write
                        .open_table(METADATA)?
                        .insert(RESET_KEY, [0, 1, 0, 0, 0, 0, 0, 0, 0, 2].as_slice())?;
                    Ok(())
                })
                .expect("trace");
            let report = reset::pending(&store.database, Path::new("journal"))
                .expect("lecture")
                .expect("trace");
            assert_eq!(report.recovered, 2);
            store.pending = Some(report.clone());

            syncs_left.store(allowed, Ordering::Relaxed);
            let refused = store.acknowledge_reset();
            assert!(
                matches!(refused, Err(StoreError::Backend(_))),
                "{allowed} : {refused:?}"
            );
            assert_eq!(store.pending_reset(), Some(&report));

            let path = std::env::temp_dir()
                .join(format!("mx-acknowledge-{allowed}-{}", std::process::id()));
            fs::write(&path, bytes(&disk)).expect("image");
            let reopened = RedbStore::open(&path, "t1", node).expect("journal");
            let pending = reopened.pending_reset();
            assert!(
                pending.is_none_or(|p| p.recovered == report.recovered),
                "{allowed} : {pending:?}"
            );
            drop(reopened);
            fs::remove_file(files::beside(&path, ".lock")).expect("retrait");
            fs::remove_file(path).expect("retrait");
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
            E::NotDamaged,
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
