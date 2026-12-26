use mx_core::{EquivocationProof, OpId, Operation, PublicKey, UnixMillis};
use mx_crypto::{op_id, Ed25519Signer, VerifyEquivocation};
use mx_engine::{encode_envelope_frame, Engine, EngineConfig, Event, Ingestion, LinkId, Output};
use mx_ports::AllowAll;
use mx_ports::{Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    enrolment_op_by, host, name, registry_enrolling, sealed, signer, state_at, ADMIN_SEED,
    REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const STATE: &str = "/t1/c42/state/track/7f3a";
const OTHER_STATE: &str = "/t1/c42/state/track/9999";
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn author(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn node() -> TestEngine {
    Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[author(REFERENCE_SEED), author(OTHER_SEED)]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn receive(engine: &mut TestEngine, op: &Operation, seed: [u8; 32]) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame: encode_envelope_frame(&sealed(op, seed), 200).expect("tient"),
            now: host(NOW),
        })
        .expect("réception")
}

fn inserted_id(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("une insertion attendue, obtenu {other:?}"),
    }
}

fn root(seed: [u8; 32], entity: &str, offset: u64, payload: u8) -> Operation {
    state_at(
        seed,
        entity,
        REFERENCE_HLC + offset,
        Vec::new(),
        vec![payload],
    )
}

#[test]
fn two_concurrent_ops_of_one_author_count_one_equivocation_for_that_author() {
    let mut engine = node();
    receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 1, 1),
        REFERENCE_SEED,
    );
    receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 2, 2),
        REFERENCE_SEED,
    );
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 1);
    assert_eq!(engine.equivocations(&author(OTHER_SEED)), 0);
}

#[test]
fn concurrent_ops_of_two_different_authors_count_no_equivocation() {
    let mut engine = node();
    receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 1, 1),
        REFERENCE_SEED,
    );
    receive(&mut engine, &root(OTHER_SEED, STATE, 2, 2), OTHER_SEED);
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);
    assert_eq!(engine.equivocations(&author(OTHER_SEED)), 0);
}

#[test]
fn a_chain_by_one_author_counts_no_equivocation() {
    let mut engine = node();
    let first = receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 1, 1),
        REFERENCE_SEED,
    );
    let second = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 2,
        vec![inserted_id(&first)],
        vec![2],
    );
    receive(&mut engine, &second, REFERENCE_SEED);
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);
}

#[test]
fn the_same_op_received_twice_counts_no_equivocation() {
    let mut engine = node();
    let op = root(REFERENCE_SEED, STATE, 1, 1);
    receive(&mut engine, &op, REFERENCE_SEED);
    receive(&mut engine, &op, REFERENCE_SEED);
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);
}

#[test]
fn ops_of_one_author_on_two_entities_count_no_equivocation() {
    let mut engine = node();
    receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 1, 1),
        REFERENCE_SEED,
    );
    receive(
        &mut engine,
        &root(REFERENCE_SEED, OTHER_STATE, 2, 2),
        REFERENCE_SEED,
    );
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);
}

fn equivocation_proofs(output: &Output) -> Vec<EquivocationProof> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            mx_engine::Action::Equivocation(proof) => Some(proof.clone()),
            _ => None,
        })
        .collect()
}

fn heads(engine: &TestEngine, entity: &str) -> Vec<OpId> {
    engine
        .store()
        .heads(&name(entity))
        .expect("têtes de l'entité")
}

#[test]
fn an_equivocation_between_roots_is_detected_when_the_first_is_no_longer_a_head() {
    let mut engine = node();
    let first = root(REFERENCE_SEED, STATE, 1, 1);
    let first_id = inserted_id(&receive(&mut engine, &first, REFERENCE_SEED));
    let citing = state_at(
        OTHER_SEED,
        STATE,
        REFERENCE_HLC + 2,
        vec![first_id],
        vec![9],
    );
    let citing_id = inserted_id(&receive(&mut engine, &citing, OTHER_SEED));
    assert_eq!(heads(&engine, STATE), vec![citing_id]);
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);

    let second = root(REFERENCE_SEED, STATE, 3, 2);
    let output = receive(&mut engine, &second, REFERENCE_SEED);
    let proofs = equivocation_proofs(&output);
    assert_eq!(proofs.len(), 1);
    assert_eq!(proofs.first().map(EquivocationProof::verify), Some(Ok(())));
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 1);
}

#[test]
fn a_shared_parent_equivocation_is_detected_when_the_first_is_no_longer_a_head() {
    let mut engine = node();
    let parent = root(OTHER_SEED, STATE, 1, 5);
    let parent_id = inserted_id(&receive(&mut engine, &parent, OTHER_SEED));
    let first = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 2,
        vec![parent_id],
        vec![1],
    );
    let first_id = inserted_id(&receive(&mut engine, &first, REFERENCE_SEED));
    let citing = state_at(
        OTHER_SEED,
        STATE,
        REFERENCE_HLC + 3,
        vec![first_id],
        vec![6],
    );
    let citing_id = inserted_id(&receive(&mut engine, &citing, OTHER_SEED));
    assert_eq!(heads(&engine, STATE), vec![citing_id]);
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);

    let second = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 4,
        vec![parent_id],
        vec![2],
    );
    let output = receive(&mut engine, &second, REFERENCE_SEED);
    let proofs = equivocation_proofs(&output);
    assert_eq!(proofs.len(), 1);
    assert_eq!(proofs.first().map(EquivocationProof::verify), Some(Ok(())));
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 1);
}

#[test]
fn the_proof_is_ordered_by_op_id_whichever_operation_arrives_first() {
    let first = root(REFERENCE_SEED, STATE, 1, 1);
    let second = root(REFERENCE_SEED, STATE, 2, 2);
    let (low, high) = if op_id(&first) < op_id(&second) {
        (first, second)
    } else {
        (second, first)
    };

    let mut engine = node();
    let early = receive(&mut engine, &low, REFERENCE_SEED);
    assert!(equivocation_proofs(&early).is_empty());
    let output = receive(&mut engine, &high, REFERENCE_SEED);
    let proofs = equivocation_proofs(&output);
    assert_eq!(proofs.len(), 1);
    assert_eq!(proofs.first().map(EquivocationProof::op_a), Some(&low));
    assert_eq!(proofs.first().map(EquivocationProof::op_b), Some(&high));
    assert_eq!(proofs.first().map(EquivocationProof::verify), Some(Ok(())));

    let mut engine = node();
    let early = receive(&mut engine, &high, REFERENCE_SEED);
    assert!(equivocation_proofs(&early).is_empty());
    let output = receive(&mut engine, &low, REFERENCE_SEED);
    let proofs = equivocation_proofs(&output);
    assert_eq!(proofs.len(), 1);
    assert_eq!(proofs.first().map(EquivocationProof::op_a), Some(&low));
    assert_eq!(proofs.first().map(EquivocationProof::op_b), Some(&high));
    assert_eq!(proofs.first().map(EquivocationProof::verify), Some(Ok(())));
}

#[test]
fn registry_ops_under_the_reserved_cell_never_emit_an_equivocation_action() {
    let mut engine = node();
    let target = author(REFERENCE_SEED);
    for offset in [1, 2] {
        let op = enrolment_op_by(ADMIN_SEED, &target, REFERENCE_HLC + offset);
        let output = receive(&mut engine, &op, ADMIN_SEED);
        assert!(matches!(
            output.ingestions.as_slice(),
            [Ingestion::Inserted(_)]
        ));
        assert!(equivocation_proofs(&output).is_empty());
    }
    assert_eq!(engine.equivocations(&author(ADMIN_SEED)), 0);
}

#[test]
fn one_equivocation_per_author_and_entity_without_automatic_revocation() {
    let mut engine = node();
    let first = receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 1, 1),
        REFERENCE_SEED,
    );
    assert!(equivocation_proofs(&first).is_empty());
    let second = receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 2, 2),
        REFERENCE_SEED,
    );
    let proofs = equivocation_proofs(&second);
    assert_eq!(proofs.len(), 1);
    assert_eq!(proofs.first().map(EquivocationProof::verify), Some(Ok(())));
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 1);

    let third_output = receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 3, 3),
        REFERENCE_SEED,
    );
    let third_id = inserted_id(&third_output);
    assert!(equivocation_proofs(&third_output).is_empty());
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 1);

    let _ = receive(
        &mut engine,
        &root(REFERENCE_SEED, OTHER_STATE, 4, 4),
        REFERENCE_SEED,
    );
    let other = receive(
        &mut engine,
        &root(REFERENCE_SEED, OTHER_STATE, 5, 5),
        REFERENCE_SEED,
    );
    let other_proofs = equivocation_proofs(&other);
    assert_eq!(other_proofs.len(), 1);
    assert_eq!(
        other_proofs.first().map(EquivocationProof::verify),
        Some(Ok(()))
    );
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 2);

    let later = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 6,
        vec![third_id],
        vec![6],
    );
    let output = receive(&mut engine, &later, REFERENCE_SEED);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 2);
}

#[test]
fn duplicate_state_op_does_not_scan_entity_ops_for_equivocation() {
    use std::cell::Cell;
    use std::rc::Rc;

    use mx_core::{EntityName, ParentPrefix, VerifiedOp};
    use mx_ports::{Inserted, StoreError, SyncKey};

    #[derive(Debug, Default)]
    struct CountingStore {
        inner: MemStore,
        entity_ops_calls: Rc<Cell<usize>>,
    }

    impl Store for CountingStore {
        fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
            self.inner.insert(op)
        }
        fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
            self.inner.get(id)
        }
        fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
            self.inner.heads(entity)
        }
        fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
            self.inner.latest_obs(entity)
        }
        fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
            self.inner.missing_parents()
        }
        fn sync_keys(
            &self,
            after: Option<&SyncKey>,
            limit: usize,
        ) -> Result<Vec<SyncKey>, StoreError> {
            self.inner.sync_keys(after, limit)
        }
        fn ops_by_prefix(&self, prefix: ParentPrefix) -> Result<Vec<OpId>, StoreError> {
            self.inner.ops_by_prefix(prefix)
        }
        fn entity_ops(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
            self.entity_ops_calls
                .set(self.entity_ops_calls.get().saturating_add(1));
            self.inner.entity_ops(entity)
        }
    }

    let calls = Rc::new(Cell::new(0));
    let mut engine = Engine::with_access(
        CountingStore {
            inner: MemStore::new(),
            entity_ops_calls: Rc::clone(&calls),
        },
        signer([0x09; 32]),
        registry_enrolling(&[author(REFERENCE_SEED), author(OTHER_SEED)]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let op = root(REFERENCE_SEED, STATE, 1, 1);
    let frame = encode_envelope_frame(&sealed(&op, REFERENCE_SEED), 200).expect("tient");
    let first = engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame: frame.clone(),
            now: host(NOW),
        })
        .expect("réception 1");
    assert!(matches!(
        first.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    calls.set(0);
    let dup = engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame,
            now: host(NOW),
        })
        .expect("réception doublon");
    assert!(matches!(
        dup.ingestions.as_slice(),
        [Ingestion::AlreadyPresent(_)]
    ));
    assert_eq!(
        calls.get(),
        0,
        "un doublon AlreadyPresent ne doit pas scanner entity_ops pour note_equivocation"
    );
}
