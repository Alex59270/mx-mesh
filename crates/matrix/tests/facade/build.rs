//! `NodeBuilder::build` : ce qui l'empêche, sans rien démarrer.

use crate::common::*;
use matrix::mx_core::{EntityName, OpId, VerifiedOp};
use matrix::mx_registry::RegistryError;
use matrix::ports::{Inserted, Signer, Store, StoreError, SyncKey};
use matrix::{BuildError, NodeBuilder, NodeConfig};
use mx_store_mem::MemStore;

fn base() -> NodeBuilder<Host, Wire> {
    NodeBuilder::new(config_for(1, ""))
        .adapter(Host::default())
        .transport(Wire::alone(1))
        .registry(registry(&[1]))
}

#[test]
fn a_complete_builder_builds_without_touching_the_transport() {
    let wire = Wire::alone(1);
    base()
        .transport(wire.clone())
        .neighbor(neighbor(2))
        .build()
        .expect("nœud");
    assert!(wire.sent.borrow().is_empty());
}

#[test]
fn the_adapter_the_transport_the_registry_and_the_identity_are_mandatory() {
    let config = || config_for(1, "");
    let no_adapter = NodeBuilder::new(config())
        .transport(Wire::alone(1))
        .registry(registry(&[1]))
        .build();
    assert_eq!(no_adapter.err(), Some(BuildError::MissingAdapter));
    let no_transport = NodeBuilder::new(config())
        .adapter(Host::default())
        .registry(registry(&[1]))
        .build();
    assert_eq!(no_transport.err(), Some(BuildError::MissingTransport));
    let no_registry = NodeBuilder::new(config())
        .adapter(Host::default())
        .transport(Wire::alone(1))
        .build();
    assert_eq!(no_registry.err(), Some(BuildError::MissingRegistry));
    let no_identity = NodeBuilder::new(NodeConfig::default())
        .adapter(Host::default())
        .transport(Wire::alone(1))
        .registry(registry(&[1]))
        .build();
    assert_eq!(no_identity.err(), Some(BuildError::MissingIdentity));
}

#[test]
fn the_identity_file_holds_exactly_32_bytes() {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("identity.key");
    let build = || {
        let toml = format!("[node]\nidentity = {:?}\n", path);
        NodeBuilder::new(load(&toml))
            .adapter(Host::default())
            .transport(Wire::alone(1))
            .registry(registry(&[1]))
            .build()
            .map(|_| ())
    };
    assert_eq!(
        build(),
        Err(BuildError::Identity {
            path: path.to_owned(),
            kind: std::io::ErrorKind::NotFound
        })
    );
    for length in [0, 31, 33] {
        std::fs::write(&path, vec![1; length]).expect("écriture");
        assert_eq!(
            build(),
            Err(BuildError::IdentityLength {
                path: path.to_owned()
            }),
            "{length}"
        );
    }
    std::fs::write(&path, [1; 32]).expect("écriture");
    assert_eq!(build(), Ok(()));
    std::fs::remove_file(&path).expect("suppression");
}

#[test]
fn a_neighbor_is_declared_once() {
    let built = base().neighbor(neighbor(2)).neighbor(neighbor(2)).build();
    assert_eq!(
        built.err(),
        Some(BuildError::DuplicateNeighbor(neighbor(2)))
    );
}

/// Journal dont toute lecture échoue.
struct Broken;

impl Store for Broken {
    fn insert(&mut self, _op: VerifiedOp) -> Result<Inserted, StoreError> {
        Err(StoreError::Corrupted)
    }
    fn get(&self, _id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        Err(StoreError::Corrupted)
    }
    fn heads(&self, _entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        Err(StoreError::Corrupted)
    }
    fn latest_obs(&self, _entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        Err(StoreError::Corrupted)
    }
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        Err(StoreError::Corrupted)
    }
    fn sync_keys(
        &self,
        _after: Option<&SyncKey>,
        _limit: usize,
    ) -> Result<Vec<SyncKey>, StoreError> {
        Err(StoreError::Corrupted)
    }
}

#[test]
fn an_unreadable_journal_stops_the_build() {
    assert_eq!(
        base().store(Broken).build().err(),
        Some(BuildError::Store(StoreError::Corrupted))
    );
}

#[test]
fn a_journal_of_another_theatre_is_refused() {
    let mut store = MemStore::new();
    for op in provisioning("t2", 2) {
        store.insert(op).expect("insertion");
    }
    let built = base().store(store).build();
    assert!(matches!(
        built.err(),
        Some(BuildError::Registry(RegistryError::ForeignTheatre { .. }))
    ));
}

/// Une opération ordinaire de l'ancre dans le journal n'est pas prise pour une opération de
/// registre.
#[test]
fn only_registry_operations_are_replayed_from_the_journal() {
    use matrix::mx_core::{Hlc, Operation, Priority};
    use matrix::mx_crypto::{open, seal};

    let admin = signer(0xad);
    let op = Operation::new(
        "/t1/c42/obs/track/a".parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw(1_000),
        admin.public_key(),
        Priority::Routine,
        vec![1],
    )
    .expect("opération");
    let mut store = MemStore::new();
    store
        .insert(open(seal(&op, &admin).expect("scellement")).expect("ouverture"))
        .expect("insertion");
    assert!(base().store(store).build().is_ok());
}
