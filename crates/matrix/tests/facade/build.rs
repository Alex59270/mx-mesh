//! `NodeBuilder::build` : ce qui l'empêche, et ce qu'il signale d'un journal relu.

use std::cell::RefCell;
use std::rc::Rc;

use crate::common::*;
use crate::pas::{disk_full, Failing, Fault, Faults};
use matrix::mx_core::{EntityName, Hlc, OpId, Operation, Priority, VerifiedOp};
use matrix::mx_crypto::{open, seal};
use matrix::mx_registry::{self, Registry, RegistryConfig, RegistryError};
use matrix::ports::{Inserted, Signer, Store, StoreError, SyncKey};
use matrix::{BuildError, NodeBuilder, NodeConfig, NodeError, Notice};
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

#[test]
fn a_builder_shows_its_configuration_when_debugged() {
    let shown = format!("{:?}", base());
    assert!(
        shown.starts_with("NodeBuilder { config: NodeConfig"),
        "{shown}"
    );
}

/// Journal dont toute lecture échoue.
struct Broken;

impl Store for Broken {
    fn commit(&mut self) -> Result<(), StoreError> {
        Err(StoreError::Corrupted)
    }

    fn remove_obs(&mut self, _entity: &EntityName) -> Result<(), StoreError> {
        Err(StoreError::Corrupted)
    }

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
    let [enrolment, _] = provisioning("t2", 2);
    let id = enrolment.id();
    let built = base().store(journal([enrolment])).build();
    assert!(matches!(
        built.err(),
        Some(BuildError::Registry {
            op,
            cause: RegistryError::ForeignTheatre { .. }
        }) if op == id
    ));
}

#[test]
fn the_refused_operation_is_named_among_sound_ones() {
    let (name, _) = mx_registry::enrolment("t1", &key(3)).expect("enrôlement");
    let faulty = signed(ADMIN, (name, vec![0x81, 0x81, 0x00]), 2_000);
    let id = faulty.id();
    let [enrolment, grant] = provisioning("t1", 2);
    let built = base()
        .store(journal([enrolment, grant, faulty]))
        .build()
        .err();
    assert!(
        matches!(
            built,
            Some(BuildError::Registry {
                op,
                cause: RegistryError::InvalidContent(_)
            }) if op == id
        ),
        "{built:?}"
    );
}

/// Une opération ordinaire de l'ancre dans le journal n'est pas prise pour une opération de
/// registre.
#[test]
fn only_registry_operations_are_replayed_from_the_journal() {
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

/// Clé d'administration des opérations de [`provisioning`].
const ADMIN: u8 = 0xad;

fn journal(ops: impl IntoIterator<Item = VerifiedOp>) -> MemStore {
    let mut store = MemStore::new();
    for op in ops {
        store.insert(op).expect("insertion");
    }
    store
}

/// Registre `t1` sans opération, dont l'ancre est faite des clés des graines `admins`.
fn anchor(admins: &[u8]) -> Registry {
    Registry::new("t1", admins.iter().map(|seed| key(*seed))).expect("registre")
}

#[test]
fn an_enrolled_key_added_to_the_anchor_does_not_stop_the_build() {
    let store = journal(provisioning("t1", 2));
    let built = base().registry(anchor(&[ADMIN, 2])).store(store).build();
    assert_eq!(built.err(), None);
}

/// Autre clé d'administration, que les tests retirent de l'ancre.
const REMOVED: u8 = 0xbe;

fn signed(author: u8, (entity, payload): (EntityName, Vec<u8>), hlc: u64) -> VerifiedOp {
    let signer = signer(author);
    let op = Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(hlc),
        signer.public_key(),
        Priority::Flash,
        payload,
    )
    .expect("opération");
    open(seal(&op, &signer).expect("scellement")).expect("ouverture")
}

fn revocation(author: u8, target: u8, horizon: u64) -> VerifiedOp {
    let content = mx_registry::revocation("t1", &key(target), Hlc::from_raw(horizon));
    signed(author, content.expect("révocation"), 1_000)
}

/// Ce que rend le premier `step` d'un nœud reconstruit sur `store`, sans voisin.
fn restart(admins: &[u8], store: MemStore) -> Vec<Notice> {
    restart_on(anchor(admins), store)
}

fn restart_on(registry: Registry, store: MemStore) -> Vec<Notice> {
    let mut node = base()
        .registry(registry)
        .store(store)
        .build()
        .expect("nœud");
    node.step(at(0)).expect("premier pas")
}

fn ignored(seed: u8, op: &VerifiedOp) -> Notice {
    Notice::PromotedKeyOpIgnored {
        key: key(seed),
        op: op.id(),
    }
}

#[test]
fn the_enrolment_and_the_rights_of_a_promoted_key_are_ignored_and_reported() {
    let [enrolment, grant] = provisioning("t1", 2);
    let prefix = "".parse().expect("préfixe");
    let content = mx_registry::acl_retraction("t1", &key(2), &prefix, Hlc::from_raw(1));
    let retraction = signed(ADMIN, content.expect("retrait"), 1_000);
    let mut expected = [&enrolment, &grant, &retraction].map(|op| (op.id(), ignored(2, op)));
    expected.sort_by_key(|(id, _)| *id);

    let store = journal([enrolment, grant, retraction]);
    assert_eq!(restart(&[ADMIN, 2], store), expected.map(|(_, n)| n));
}

/// La révocation d'une clé devenue clé d'administration reste valide : elle n'est pas ignorée.
#[test]
fn the_revocation_of_a_promoted_key_is_not_ignored() {
    let [enrolment, _] = provisioning("t1", 2);
    let expected = vec![ignored(2, &enrolment)];
    let store = journal([enrolment, revocation(ADMIN, 2, 1)]);
    assert_eq!(restart(&[ADMIN, 2], store), expected);
}

#[test]
fn the_notices_are_ordered_by_key_and_given_once() {
    let ops: Vec<_> = [2, 3, 4]
        .into_iter()
        .map(|seed| (key(seed), seed, provisioning("t1", seed)))
        .collect();
    let mut expected: Vec<_> = ops
        .iter()
        .flat_map(|(key, seed, ops)| ops.iter().map(|op| (*key, op.id(), ignored(*seed, op))))
        .collect();
    expected.sort_by_key(|(key, id, _)| (*key, *id));
    let store = journal(ops.into_iter().flat_map(|(_, _, ops)| ops));

    let mut node = base()
        .registry(anchor(&[ADMIN, 2, 3, 4]))
        .store(store)
        .build()
        .expect("nœud");
    let expected: Vec<_> = expected.into_iter().map(|(_, _, n)| n).collect();
    assert_eq!(node.step(at(0)), Ok(expected));
    assert_eq!(node.step(at(1)), Ok(Vec::new()));
}

#[test]
fn a_node_shut_down_before_its_first_step_still_reports() {
    let [enrolment, _] = provisioning("t1", 2);
    let expected = vec![ignored(2, &enrolment)];
    let mut node = base()
        .registry(anchor(&[ADMIN, 2]))
        .store(journal([enrolment]))
        .build()
        .expect("nœud");
    assert_eq!(node.shutdown(at(0)), Ok(expected));
}

#[test]
fn an_empty_journal_reports_nothing() {
    assert_eq!(restart(&[ADMIN], MemStore::new()), Vec::new());
}

#[test]
fn the_revocations_of_a_removed_admin_key_are_listed_once_and_in_order() {
    let store = journal([
        revocation(REMOVED, 5, 500),
        revocation(0xbf, 5, 600),
        revocation(REMOVED, 6, 500),
    ]);
    let mut expected = [key(5), key(6)];
    expected.sort();
    assert_eq!(
        restart(&[ADMIN], store),
        expected.map(Notice::RevocationIneffective)
    );
}

/// Les autres opérations d'une clé retirée ne comptent pas et ne sont pas signalées.
#[test]
fn the_other_operations_of_a_removed_admin_key_are_not_listed() {
    let content = mx_registry::enrolment("t1", &key(5)).expect("enrôlement");
    let store = journal([signed(REMOVED, content, 1_000)]);
    assert_eq!(restart(&[ADMIN], store), Vec::new());
}

#[test]
fn a_key_also_revoked_by_a_remaining_admin_key_is_not_listed() {
    let store = journal([revocation(REMOVED, 5, 500), revocation(ADMIN, 5, 900)]);
    assert_eq!(restart(&[ADMIN], store), Vec::new());
}

/// La révocation restante peut venir du registre fourni par l'hôte, sans être au journal.
#[test]
fn a_revocation_provisioned_by_the_host_counts_as_remaining() {
    let mut provisioned = anchor(&[ADMIN]);
    provisioned
        .admit(&revocation(ADMIN, 5, 500))
        .expect("admission");
    let mut node = base()
        .registry(provisioned)
        .store(journal([revocation(REMOVED, 5, 500)]))
        .build()
        .expect("nœud");
    assert_eq!(node.step(at(0)), Ok(Vec::new()));
}

#[test]
fn an_admin_key_put_back_in_the_anchor_counts_again() {
    let store = || journal([revocation(REMOVED, 5, 500)]);
    assert_eq!(
        restart(&[ADMIN], store()),
        [Notice::RevocationIneffective(key(5))]
    );
    assert_eq!(restart(&[ADMIN, REMOVED], store()), Vec::new());
}

/// Le journal est relu par pages : la dernière opération d'un long journal compte encore.
#[test]
fn the_whole_of_a_long_journal_is_replayed() {
    let ordinary = (0..300).map(|hlc| {
        let entity = "/t1/c42/state/track/a".parse().expect("nom");
        signed(REMOVED, (entity, vec![1]), hlc)
    });
    let last = revocation(REMOVED, 5, 500);
    let store = journal(ordinary.chain([last]));
    assert_eq!(
        restart(&[ADMIN], store),
        [Notice::RevocationIneffective(key(5))]
    );
}

/// Ancre où deux signatures sont exigées pour une révocation à horizon profond, même à deux clés.
fn anchor_needing_two(admins: &[u8]) -> Registry {
    let config = RegistryConfig::for_anchor(admins.len()).with_k_admin(2);
    Registry::with_config("t1", admins.iter().map(|seed| key(*seed)), config).expect("registre")
}

/// Révocation dont l'horizon précède de plus d'un jour l'opération : une signature seule ne
/// suffit pas.
fn deep_revocation(author: u8, target: u8) -> VerifiedOp {
    let content = mx_registry::revocation("t1", &key(target), Hlc::from_raw(1));
    signed(author, content.expect("révocation"), 1 << 48)
}

/// Horizon de `target` une fois les `ops` admises dans `registry`.
fn horizon_after(mut registry: Registry, ops: &[VerifiedOp], target: u8) -> Option<Hlc> {
    for op in ops {
        registry.admit(op).expect("admission");
    }
    registry.revocation_horizon(&key(target))
}

#[test]
fn a_key_is_listed_when_the_remaining_signatures_no_longer_reach_the_threshold() {
    let ops = || [deep_revocation(ADMIN, 5), deep_revocation(REMOVED, 5)];
    let before = [ADMIN, REMOVED, 0xbf];
    assert_eq!(
        horizon_after(anchor_needing_two(&before), &ops(), 5),
        Some(Hlc::from_raw(1))
    );
    let registry = anchor_needing_two(&before);
    assert_eq!(restart_on(registry, journal(ops())), Vec::new());

    let registry = anchor_needing_two(&[ADMIN, 0xbf]);
    assert_eq!(
        restart_on(registry, journal(ops())),
        [Notice::RevocationIneffective(key(5))]
    );
}

#[test]
fn a_key_is_not_listed_while_the_remaining_signatures_reach_the_threshold() {
    let store = journal([
        deep_revocation(ADMIN, 5),
        deep_revocation(0xbf, 5),
        deep_revocation(REMOVED, 5),
    ]);
    let registry = anchor_needing_two(&[ADMIN, 0xbf, 0xc0]);
    assert_eq!(restart_on(registry, store), Vec::new());
}

#[test]
fn the_startup_notices_leave_with_the_error_of_a_failing_first_step() {
    let [enrolment, _] = provisioning("t1", 2);
    let expected = vec![
        ignored(2, &enrolment),
        Notice::RevocationIneffective(key(5)),
    ];
    let faults = Faults::default();
    let store = Failing {
        watch: None,
        inner: Rc::new(RefCell::new(journal([
            enrolment,
            revocation(REMOVED, 5, 500),
        ]))),
        faults: faults.clone(),
    };
    let mut node = base()
        .registry(anchor(&[ADMIN, 2]))
        .store(store)
        .build()
        .expect("nœud");
    *faults.borrow_mut() = Fault::All;
    assert_eq!(
        node.step(at(0)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: expected,
        })
    );
}

#[test]
fn a_single_signature_stops_counting_when_the_anchor_grows_to_three() {
    let store = || journal([deep_revocation(ADMIN, 5)]);
    assert_eq!(restart(&[ADMIN, 0xbf], store()), Vec::new());
    assert_eq!(
        restart(&[ADMIN, 0xbf, 0xc0], store()),
        [Notice::RevocationIneffective(key(5))]
    );
}

#[test]
fn a_single_signature_stops_counting_when_one_key_is_replaced_by_two() {
    let store = journal([deep_revocation(ADMIN, 5)]);
    assert_eq!(
        restart(&[ADMIN, 0xc0, 0xc1], store),
        [Notice::RevocationIneffective(key(5))]
    );
}

#[test]
fn the_revocation_of_an_admin_key_needs_a_second_signature_in_an_anchor_of_three() {
    let store = || journal([revocation(ADMIN, 0xbf, 500)]);
    assert_eq!(restart(&[ADMIN, 0xbf], store()), Vec::new());
    assert_eq!(
        restart(&[ADMIN, 0xbf, 0xc0], store()),
        [Notice::RevocationIneffective(key(0xbf))]
    );
}

#[test]
fn a_revoked_key_promoted_into_an_anchor_of_three_is_listed() {
    let store = || journal([revocation(ADMIN, 5, 500)]);
    assert_eq!(restart(&[ADMIN, 0xbf], store()), Vec::new());
    assert_eq!(
        restart(&[ADMIN, 0xbf, 5], store()),
        [Notice::RevocationIneffective(key(5))]
    );
}

/// Quota de 2 cibles par signataire et par tranche : à HLC égal, la clé de plus grand rang le
/// dépasse.
#[test]
fn a_revocation_beyond_the_solo_quota_is_listed() {
    let admins = [ADMIN, 0xbf, 0xc0];
    let config = RegistryConfig::for_anchor(3).with_solo_revocations_per_window(2);
    let registry = Registry::with_config("t1", admins.map(key), config).expect("registre");
    let store = journal([5, 6, 7].map(|target| revocation(ADMIN, target, 500)));
    let beyond = [5, 6, 7].map(key).into_iter().max().expect("trois cibles");
    assert_eq!(
        restart_on(registry, store),
        [Notice::RevocationIneffective(beyond)]
    );
}

#[test]
fn two_signatures_in_an_anchor_of_three_report_nothing() {
    let store = journal([deep_revocation(ADMIN, 5), deep_revocation(0xbf, 5)]);
    assert_eq!(restart(&[ADMIN, 0xbf, 0xc0], store), Vec::new());
}

#[test]
fn a_key_targeted_twice_is_listed_once() {
    let store = journal([deep_revocation(ADMIN, 5), revocation(REMOVED, 5, 500)]);
    assert_eq!(
        restart(&[ADMIN, 0xbf, 0xc0], store),
        [Notice::RevocationIneffective(key(5))]
    );
}
