//! Ce que le fichier porte, ce qu'une réouverture retrouve et ce qu'elle refuse.

mod common;
mod killed;

use std::path::Path;

use common::{open, try_open, Scratch, NODE};
use killed::kill;
use mx_core::{
    Attestation, CodecError, Envelope, Hlc, Operation, Priority, PublicKey, Signature, UnixMillis,
    VerifiedOp,
};
use mx_crypto::{op_id, open_proof, seal, seal_batch, seal_batch_proof, Ed25519Signer};
use mx_ports::{Inserted, Signer, Store, StoreError};
use mx_store_redb::{Arrival, FileSize, RedbOpenError, RedbStore, SchemaVersion};
use redb::{
    Database, MultimapTableDefinition, ReadableDatabase, ReadableTable, TableDefinition,
    TableHandle,
};

const OPERATIONS: TableDefinition<u64, &[u8]> = TableDefinition::new("mx_operations");
const METADATA: TableDefinition<&[u8], &[u8]> = TableDefinition::new("mx_metadata");
const STATE: &str = "/t1/c1/state/track/a";
const OBS: &str = "/t1/c1/obs/pos/a";
const REGISTRY: &str = "/t1/_mx/state/key/0123456789abcdef";

fn signer() -> Ed25519Signer {
    Ed25519Signer::from_seed([1; 32])
}

fn operation(entity: &str, ms: u64) -> Operation {
    Operation::new(
        entity.parse().expect("nom"),
        Vec::new(),
        Hlc::default().local_write(UnixMillis(ms)).expect("horloge"),
        signer().public_key(),
        Priority::Routine,
        b"v".to_vec(),
    )
    .expect("opération")
}

fn verified(entity: &str, ms: u64) -> VerifiedOp {
    let envelope = seal(&operation(entity, ms), &signer()).expect("scellement");
    mx_crypto::open(envelope).expect("ouverture")
}

/// Journal qui contient `ops`, fermé.
fn written(path: &Path, ops: &[&VerifiedOp]) {
    let mut store = open(path);
    for op in ops {
        assert_eq!(store.insert((*op).clone()), Ok(Inserted::New));
        store.commit().expect("validation");
    }
}

fn rows(path: &Path) -> Vec<(u64, Vec<u8>)> {
    let database = Database::open(path).expect("redb");
    let read = database.begin_read().expect("lecture");
    let table = read.open_table(OPERATIONS).expect("table");
    table
        .iter()
        .expect("lignes")
        .map(|row| {
            let (number, bytes) = row.expect("ligne");
            (number.value(), bytes.value().to_vec())
        })
        .collect()
}

/// Ligne telle que le fichier la porte : CRC-32 (IEEE) du numéro d'arrivée et de l'enveloppe,
/// en 4 octets gros-boutistes, puis l'enveloppe. Calcul bit à bit, indépendant du crate.
fn framed(number: u64, envelope: &[u8]) -> Vec<u8> {
    let mut crc = !0_u32;
    for byte in number.to_be_bytes().iter().chain(envelope) {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    [&(!crc).to_be_bytes(), envelope].concat()
}

/// Ligne à la somme de contrôle juste.
fn put_row(path: &Path, number: u64, envelope: &[u8]) {
    put_raw_row(path, number, &framed(number, envelope));
}

fn put_raw_row(path: &Path, number: u64, bytes: &[u8]) {
    let database = Database::open(path).expect("redb");
    let write = database.begin_write().expect("écriture");
    write
        .open_table(OPERATIONS)
        .expect("table")
        .insert(number, bytes)
        .expect("ligne");
    write.commit().expect("validation");
}

fn set_metadata(path: &Path, key: &[u8], value: Option<&[u8]>) {
    let database = Database::open(path).expect("redb");
    let write = database.begin_write().expect("écriture");
    {
        let mut table = write.open_table(METADATA).expect("table");
        match value {
            Some(value) => table.insert(key, value).expect("écriture"),
            None => table.remove(key).expect("retrait"),
        };
    }
    write.commit().expect("validation");
}

#[test]
fn the_file_holds_the_identity_and_the_envelopes_in_arrival_order() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let old = verified(OBS, 10);
    let state = verified(STATE, 11);
    let new = verified(OBS, 12);
    written(&path, &[&old, &state, &new]);

    assert_eq!(
        rows(&path),
        [
            (1, framed(1, &state.to_envelope().encode())),
            (2, framed(2, &new.to_envelope().encode()))
        ]
    );
    let database = Database::open(&path).expect("redb");
    let read = database.begin_read().expect("lecture");
    let mut tables: Vec<String> = read
        .list_tables()
        .expect("tables")
        .map(|table| table.name().to_owned())
        .collect();
    tables.sort();
    assert_eq!(tables, ["mx_metadata", "mx_operations"]);
    let metadata = read.open_table(METADATA).expect("table");
    let entries: Vec<(Vec<u8>, Vec<u8>)> = metadata
        .iter()
        .expect("entrées")
        .map(|entry| {
            let (key, value) = entry.expect("entrée");
            (key.value().to_vec(), value.value().to_vec())
        })
        .collect();
    assert_eq!(
        entries,
        [
            (b"node_key".to_vec(), NODE.0.to_vec()),
            (b"schema".to_vec(), vec![0, 0, 0, 2]),
            (b"theatre".to_vec(), b"t1".to_vec()),
        ]
    );
}

#[test]
fn a_superseded_observation_is_gone_after_reopening() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let (old, new) = (verified(OBS, 10), verified(OBS, 20));
    written(&path, &[&old, &new]);

    let store = open(&path);
    assert_eq!(store.get(&old.id()), Ok(None));
    assert_eq!(store.get(&new.id()), Ok(Some(new)));
    assert_eq!(store.sync_keys(None, 10).expect("clés").len(), 1);
}

#[test]
fn an_observation_loaded_at_opening_is_removed_when_superseded() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let (old, new) = (verified(OBS, 10), verified(OBS, 20));
    written(&path, &[&old]);
    written(&path, &[&new]);
    assert_eq!(rows(&path), [(1, framed(1, &new.to_envelope().encode()))]);
}

#[test]
fn an_operation_already_held_or_already_superseded_writes_nothing() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let (old, new, state) = (verified(OBS, 10), verified(OBS, 20), verified(STATE, 1));
    written(&path, &[&new, &state]);

    let mut store = open(&path);
    for op in [&new, &state, &old] {
        assert_eq!(store.insert(op.clone()), Ok(Inserted::AlreadyPresent));
    }
    store.commit().expect("validation");
    drop(store);
    assert_eq!(
        rows(&path),
        [
            (0, framed(0, &new.to_envelope().encode())),
            (1, framed(1, &state.to_envelope().encode()))
        ]
    );
    assert_eq!(open(&path).get(&state.id()), Ok(Some(state)));
}

#[test]
fn an_operation_received_in_a_batch_is_read_back() {
    let ops = [operation(STATE, 10), operation(OBS, 11)];
    let held = open_proof(seal_batch_proof(&ops, 1, &signer()).expect("lot")).expect("preuve");
    let scratch = Scratch::new();
    let path = scratch.path();
    written(&path, &[&held]);
    assert_eq!(open(&path).get(&held.id()), Ok(Some(held)));
}

#[test]
fn an_empty_file_is_refused_as_a_damaged_journal_and_left_empty() {
    let scratch = Scratch::new();
    let path = scratch.path();
    std::fs::write(&path, []).expect("fichier vide");
    let refused = try_open(&path);
    assert!(
        matches!(&refused, Err(error @ RedbOpenError::Empty) if error.is_damaged()),
        "{refused:?}"
    );
    assert_eq!(std::fs::metadata(&path).expect("journal").len(), 0);
    for suffix in [".damaged-1", ".new"] {
        let mut beside = path.as_os_str().to_owned();
        beside.push(suffix);
        assert!(!Path::new(&beside).exists(), "{suffix}");
    }
}

#[test]
fn a_redb_file_without_any_table_becomes_a_journal() {
    let scratch = Scratch::new();
    let path = scratch.path();
    drop(Database::create(&path).expect("redb"));
    written(&path, &[&verified(STATE, 1)]);
    assert_eq!(rows(&path).len(), 1);
}

#[test]
fn the_journal_of_another_theatre_is_refused() {
    let scratch = Scratch::new();
    let path = scratch.path();
    written(&path, &[]);
    let refused = RedbStore::open(&path, "t2", NODE);
    assert!(
        matches!(&refused, Err(RedbOpenError::OtherTheatre { found }) if found == b"t1"),
        "{refused:?}"
    );
}

#[test]
fn the_journal_of_another_node_is_refused() {
    let scratch = Scratch::new();
    let path = scratch.path();
    written(&path, &[]);
    let refused = RedbStore::open(&path, "t1", PublicKey([8; 32]));
    assert!(
        matches!(refused, Err(RedbOpenError::OtherNode { found }) if found == NODE),
        "{refused:?}"
    );
}

#[test]
fn an_unknown_schema_version_is_refused() {
    let scratch = Scratch::new();
    for version in [0_u32, 1, 3] {
        let path = scratch.path();
        written(&path, &[]);
        set_metadata(&path, b"schema", Some(&version.to_be_bytes()));
        let refused = try_open(&path);
        assert!(
            matches!(
                refused,
                Err(RedbOpenError::UnsupportedSchema { found }) if found == SchemaVersion(version)
            ),
            "{refused:?}"
        );
    }
}

#[test]
fn missing_or_malformed_metadata_is_refused() {
    let scratch = Scratch::new();
    for (key, value) in [
        (b"schema".as_slice(), None),
        (b"schema", Some([1_u8].as_slice())),
        (b"theatre", None),
        (b"node_key", None),
        (b"node_key", Some(&[7_u8; 31])),
    ] {
        let path = scratch.path();
        written(&path, &[]);
        set_metadata(&path, key, value);
        let refused = try_open(&path);
        assert!(
            matches!(refused, Err(RedbOpenError::Metadata)),
            "{key:?} {value:?} : {refused:?}"
        );
    }
}

#[test]
fn a_journal_already_open_is_refused_at_once() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let holder = open(&path);
    let refused = try_open(&path);
    assert!(
        matches!(refused, Err(RedbOpenError::AlreadyOpen)),
        "{refused:?}"
    );
    drop(holder);
    open(&path);
}

#[test]
fn a_foreign_file_is_refused_and_left_unchanged() {
    let scratch = Scratch::new();
    for content in [b"x".as_slice(), &[0; 4096], b"ceci n'est pas un journal\n"] {
        let path = scratch.path();
        std::fs::write(&path, content).expect("fichier");
        let refused = try_open(&path);
        assert!(
            matches!(refused, Err(RedbOpenError::NotRedb)),
            "{refused:?}"
        );
        assert_eq!(std::fs::read(&path).expect("lecture"), content);
    }
}

#[test]
fn another_redb_database_is_refused() {
    let scratch = Scratch::new();
    let table = scratch.path();
    let database = Database::create(&table).expect("redb");
    let write = database.begin_write().expect("écriture");
    write
        .open_table(TableDefinition::<u64, u64>::new("other"))
        .expect("table");
    write.commit().expect("validation");
    drop(database);

    let multimap = scratch.path();
    let database = Database::create(&multimap).expect("redb");
    let write = database.begin_write().expect("écriture");
    write
        .open_multimap_table(MultimapTableDefinition::<u64, u64>::new("other"))
        .expect("table");
    write.commit().expect("validation");
    drop(database);

    for path in [table, multimap] {
        let refused = try_open(&path);
        assert!(
            matches!(refused, Err(RedbOpenError::NotAJournal)),
            "{refused:?}"
        );
    }
}

#[test]
fn a_table_of_an_unexpected_type_is_reported_as_a_redb_error() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let database = Database::create(&path).expect("redb");
    let write = database.begin_write().expect("écriture");
    write
        .open_table(TableDefinition::<u64, u64>::new("mx_metadata"))
        .expect("table");
    write.commit().expect("validation");
    drop(database);
    let refused = try_open(&path);
    assert!(
        matches!(refused, Err(RedbOpenError::Redb(_))),
        "{refused:?}"
    );
}

#[test]
fn a_path_that_cannot_be_opened_reports_the_io_error() {
    let scratch = Scratch::new();
    let refused = try_open(&scratch.path().join("absent"));
    assert!(
        matches!(
            refused,
            Err(RedbOpenError::Io(std::io::ErrorKind::NotFound))
        ),
        "{refused:?}"
    );
}

#[test]
fn a_truncated_or_too_deeply_nested_row_is_an_error() {
    let scratch = Scratch::new();
    let envelope = verified(STATE, 1).to_envelope().encode();
    let truncated = envelope[..envelope.len() - 1].to_vec();
    // Des tableaux d'un élément, bien plus qu'une enveloppe n'en emboîte.
    let nested = vec![0x81; 100_000];
    for (bytes, expected) in [
        (truncated, CodecError::Malformed),
        (nested, CodecError::TooDeep),
    ] {
        let path = scratch.path();
        written(&path, &[]);
        put_row(&path, 3, &bytes);
        let refused = try_open(&path);
        assert!(
            matches!(
                &refused,
                Err(RedbOpenError::Decode { arrival: Arrival(3), source }) if *source == expected
            ),
            "{expected:?} : {refused:?}"
        );
    }
}

/// Forme 0 et forme 2 d'une opération sur `entity`, à la signature fausse.
fn forged(entity: &str, ms: u64) -> [Envelope; 2] {
    let unit = Envelope::Unit {
        op: operation(entity, ms),
        signature: Signature([0; 64]),
    };
    let Envelope::BatchProof {
        op,
        position,
        batch_size,
        siblings,
        ..
    } = seal_batch_proof(&[operation(entity, ms)], 0, &signer()).expect("lot")
    else {
        panic!("forme 2 attendue");
    };
    let proof = Envelope::BatchProof {
        op,
        position,
        batch_size,
        siblings,
        root_signature: Signature([0; 64]),
    };
    [unit, proof]
}

#[test]
fn a_signature_outside_the_registry_is_not_verified_at_opening() {
    let scratch = Scratch::new();
    for envelope in forged(STATE, 1) {
        let path = scratch.path();
        written(&path, &[]);
        put_row(&path, 1, &envelope.encode());
        let (op, attestation) = match envelope {
            Envelope::Unit { op, signature } => (op, Attestation::Unit(signature)),
            Envelope::BatchProof {
                op,
                position,
                batch_size,
                siblings,
                root_signature,
            } => (
                op,
                Attestation::BatchProof {
                    position,
                    batch_size,
                    siblings,
                    root_signature,
                },
            ),
            _ => panic!("forme 0 ou 2 attendue"),
        };
        let held = open(&path)
            .get(&op_id(&op))
            .expect("lecture")
            .expect("relue sous son identifiant recalculé");
        assert_eq!((held.op(), held.attestation()), (&op, &attestation));
    }
}

#[test]
fn a_whole_batch_outside_the_registry_is_refused() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let whole_batch = seal_batch(&[operation(STATE, 3)], &signer()).expect("lot");
    written(&path, &[]);
    put_row(&path, 1, &whole_batch.encode());
    let refused = try_open(&path);
    assert!(
        matches!(
            refused,
            Err(RedbOpenError::Verify {
                arrival: Arrival(1),
                source: mx_crypto::OpenError::UnsupportedForm
            })
        ),
        "{refused:?}"
    );
}

#[test]
fn a_damaged_row_is_refused_by_its_checksum() {
    let scratch = Scratch::new();
    for entity in [STATE, REGISTRY] {
        let row = framed(1, &verified(entity, 1).to_envelope().encode());
        // Dernier octet : la signature, que rien d'autre ne contrôle hors du registre.
        for index in [0, 3, row.len() - 1] {
            let path = scratch.path();
            written(&path, &[]);
            let mut damaged = row.clone();
            damaged[index] ^= 1;
            put_raw_row(&path, 1, &damaged);
            let refused = try_open(&path);
            assert!(
                matches!(
                    refused,
                    Err(RedbOpenError::Checksum {
                        arrival: Arrival(1)
                    })
                ),
                "{entity} {index} : {refused:?}"
            );
        }
    }
}

#[test]
fn a_row_moved_to_another_arrival_number_is_refused() {
    let scratch = Scratch::new();
    let path = scratch.path();
    written(&path, &[]);
    let row = framed(1, &verified(STATE, 1).to_envelope().encode());
    put_raw_row(&path, 2, &row);
    let refused = try_open(&path);
    assert!(
        matches!(
            refused,
            Err(RedbOpenError::Checksum {
                arrival: Arrival(2)
            })
        ),
        "{refused:?}"
    );
}

#[test]
fn every_registry_signature_is_verified_at_opening() {
    let scratch = Scratch::new();
    let forged = Envelope::Unit {
        op: operation(REGISTRY, 1),
        signature: Signature([0; 64]),
    };
    let Envelope::BatchProof {
        op,
        position,
        batch_size,
        siblings,
        ..
    } = seal_batch_proof(&[operation(REGISTRY, 2)], 0, &signer()).expect("lot")
    else {
        panic!("forme 2 attendue");
    };
    let forged_proof = Envelope::BatchProof {
        op,
        position,
        batch_size,
        siblings,
        root_signature: Signature([0; 64]),
    };
    let whole_batch = seal_batch(&[operation(REGISTRY, 3)], &signer()).expect("lot");
    for (envelope, expected) in [
        (forged, mx_crypto::OpenError::InvalidSignature),
        (forged_proof, mx_crypto::OpenError::InvalidSignature),
        (whole_batch, mx_crypto::OpenError::UnsupportedForm),
    ] {
        let path = scratch.path();
        written(&path, &[&verified(OBS, 1)]);
        put_row(&path, 1, &envelope.encode());
        let refused = try_open(&path);
        assert!(
            matches!(
                &refused,
                Err(RedbOpenError::Verify { arrival: Arrival(1), source }) if *source == expected
            ),
            "{expected:?} : {refused:?}"
        );
    }
}

#[test]
fn exhausted_arrival_numbers_are_an_error_not_an_overwrite() {
    let scratch = Scratch::new();
    let held = verified(STATE, 1).to_envelope().encode();

    let full = scratch.path();
    written(&full, &[]);
    put_row(&full, u64::MAX, &held);
    let refused = try_open(&full);
    assert!(
        matches!(refused, Err(RedbOpenError::ArrivalExhausted)),
        "{refused:?}"
    );

    let last = scratch.path();
    written(&last, &[]);
    put_row(&last, u64::MAX - 1, &held);
    let mut store = open(&last);
    let op = verified(STATE, 2);
    assert!(matches!(
        store.insert(op.clone()),
        Err(StoreError::Backend(_))
    ));
    assert_eq!(store.get(&op.id()), Ok(None));
    store.commit().expect("rien en attente");
    drop(store);
    assert_eq!(rows(&last), [(u64::MAX - 1, framed(u64::MAX - 1, &held))]);
}

/// Fait de `path` un lien sur lui-même : son état ne se lit pas, sans qu'il soit absent. Sous
/// Windows, une jonction, qui ne demande aucun privilège.
fn link_onto_itself(path: &Path) {
    // `mklink` prend pour une option un `/` d'un chemin sans espace.
    let path = &path.components().collect::<std::path::PathBuf>();
    #[cfg(unix)]
    std::os::unix::fs::symlink(path, path).expect("lien");
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([path, path])
            .output()
            .expect("mklink");
        assert!(made.status.success(), "{made:?}");
    }
}

#[test]
fn a_journal_whose_state_cannot_be_read_is_an_access_error_and_creates_nothing() {
    let scratch = Scratch::new();
    let path = scratch.path();
    link_onto_itself(&path);

    let refused = try_open(&path).map(drop);

    assert!(matches!(refused, Err(RedbOpenError::Io(_))), "{refused:?}");
    let mut new = path.into_os_string();
    new.push(".new");
    assert!(!Path::new(&new).exists(), "journal neuf préparé");
}

/// Deux lignes d'`obs` d'une entité, que seul un autre écrivain laisse : la réouverture retient
/// la plus récente, et c'est sa ligne que la suivante retire.
#[test]
fn the_row_of_the_retained_observation_is_the_one_a_newer_one_removes() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let [older, retained, newest] = [10, 20, 30].map(|ms| verified(OBS, ms));
    written(&path, &[&retained]);
    put_row(&path, 1, &older.to_envelope().encode());

    let mut store = open(&path);
    assert_eq!(store.insert(newest.clone()), Ok(Inserted::New));
    store.commit().expect("validation");
    drop(store);

    assert_eq!(
        rows(&path),
        [
            (1, framed(1, &older.to_envelope().encode())),
            (2, framed(2, &newest.to_envelope().encode()))
        ]
    );
}

/// Arrêt brutal ou fermeture : sans `commit`, rien de ce qui a suivi la dernière validation n'est
/// dans le fichier, qui s'ouvre.
fn what_was_not_committed_is_not_in_the_file(killed: bool) {
    let scratch = Scratch::new();
    let [kept, lost_obs, lost_state] = [verified(OBS, 10), verified(OBS, 20), verified(STATE, 21)];
    let path = scratch.path();
    let mut store = open(&path);
    store.insert(kept.clone()).expect("gardée");
    store.commit().expect("validation");
    store.insert(lost_obs.clone()).expect("obs");
    store.insert(lost_state.clone()).expect("state");
    assert_eq!(store.get(&lost_state.id()), Ok(Some(lost_state.clone())));
    if killed {
        kill(store);
    } else {
        drop(store);
    }

    assert_eq!(rows(&path), [(0, framed(0, &kept.to_envelope().encode()))]);
    assert_eq!(
        open(&path).latest_obs(kept.op().id()),
        Ok(Some(kept.clone()))
    );
}

#[test]
fn what_was_not_committed_is_not_in_the_file_of_a_killed_process() {
    what_was_not_committed_is_not_in_the_file(true);
}

#[test]
fn what_was_not_committed_is_not_in_the_file_of_a_closed_journal() {
    what_was_not_committed_is_not_in_the_file(false);
}

#[test]
fn what_was_committed_survives_a_killed_process() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let [obs, state] = [verified(OBS, 10), verified(STATE, 11)];
    let mut store = open(&path);
    store.insert(obs.clone()).expect("obs");
    store.insert(state.clone()).expect("state");
    store.commit().expect("validation");
    kill(store);

    let store = open(&path);
    assert_eq!(store.get(&obs.id()), Ok(Some(obs)));
    assert_eq!(store.get(&state.id()), Ok(Some(state)));
}

/// Le retrait et le remplacement d'une ligne déjà écrite attendent eux aussi la validation : tué
/// avant, le fichier garde les anciennes ; tué après, il n'a que les nouvelles.
fn a_removal_or_a_replacement_waits_for_the_commit(committed: bool) {
    let scratch = Scratch::new();
    let gone = verified(OBS, 10);
    let old = verified("/t1/c1/obs/pos/b", 11);
    let new = verified("/t1/c1/obs/pos/b", 12);
    let path = scratch.path();
    written(&path, &[&gone, &old]);
    let mut store = open(&path);
    store.remove_obs(gone.op().id()).expect("retrait");
    store.insert(new.clone()).expect("nouvelle");
    assert_eq!(store.latest_obs(gone.op().id()), Ok(None));
    assert_eq!(store.latest_obs(new.op().id()), Ok(Some(new.clone())));
    if committed {
        store.commit().expect("validation");
    }
    kill(store);

    let expected = if committed {
        vec![(2, framed(2, &new.to_envelope().encode()))]
    } else {
        vec![
            (0, framed(0, &gone.to_envelope().encode())),
            (1, framed(1, &old.to_envelope().encode())),
        ]
    };
    assert_eq!(rows(&path), expected, "validé : {committed}");
}

#[test]
fn a_removal_or_a_replacement_is_not_in_the_file_before_the_commit() {
    a_removal_or_a_replacement_waits_for_the_commit(false);
}

#[test]
fn a_committed_removal_or_replacement_is_in_the_file() {
    a_removal_or_a_replacement_waits_for_the_commit(true);
}

#[test]
fn len_counts_the_operations_across_a_removal_and_a_reopening() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let mut store = open(&path);
    assert!(store.is_empty());
    for op in [verified(STATE, 1), verified(OBS, 2), verified(OBS, 3)] {
        store.insert(op).expect("insertion");
    }
    assert_eq!(store.len(), 2);
    store.commit().expect("validation");
    drop(store);

    let mut store = open(&path);
    assert_eq!(store.len(), 2);
    store
        .remove_obs(&OBS.parse().expect("nom"))
        .expect("retrait");
    assert_eq!(store.len(), 1);
    assert!(!store.is_empty());
}

#[test]
fn file_size_is_that_of_the_file_and_moves_only_at_a_commit() {
    let scratch = Scratch::new();
    let path = scratch.path();
    let on_disk = || std::fs::metadata(&path).expect("fichier").len();
    let mut store = open(&path);
    let empty = store.file_size().expect("taille");
    assert_eq!(empty, FileSize(on_disk()));

    for ms in 0..5_000 {
        store.insert(verified(STATE, ms)).expect("insertion");
    }
    assert_eq!(store.file_size(), Ok(empty), "rien n'est encore validé");
    store.commit().expect("validation");
    let full = store.file_size().expect("taille");
    assert_eq!(full, FileSize(on_disk()));
    assert!(full > empty, "{full:?} {empty:?}");
}
