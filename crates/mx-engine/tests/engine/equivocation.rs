use std::collections::BTreeSet;
use std::rc::Rc;

use mx_core::{EquivocationProof, OpId, Operation, PublicKey, UnixMillis};
use mx_crypto::{op_id, Ed25519Signer, VerifyEquivocation};
use mx_engine::{
    encode_envelope_frame, Engine, EngineConfig, Event, Ingestion, LinkId, MaxHeadsPerAuthor,
    Output,
};
use mx_ports::AllowAll;
use mx_ports::{Signer, Store};
use mx_store_mem::MemStore;
use proptest::prelude::*;

use crate::support::{
    enrolment_op_by, host, name, registry_enrolling, sealed, signer, state_at, CountingStore,
    Reads, ADMIN_SEED, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine<S = MemStore> = Engine<S, Ed25519Signer, AllowAll>;

const STATE: &str = "/t1/c42/state/track/7f3a";
const OTHER_STATE: &str = "/t1/c42/state/track/9999";
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);

fn author(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn node_with<S: Store>(store: S, config: EngineConfig) -> TestEngine<S> {
    Engine::with_access(
        store,
        signer([0x09; 32]),
        registry_enrolling(&[author(REFERENCE_SEED), author(OTHER_SEED)]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

/// Sans borne de vérifications : les chaînes reçues au même instant la dépasseraient.
fn unbounded() -> EngineConfig {
    let mut config = EngineConfig::default();
    config.admission.verif_budget = None;
    config
}

fn node() -> TestEngine {
    node_with(MemStore::new(), unbounded())
}

fn counting_node() -> (TestEngine<CountingStore>, Rc<Reads>) {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    (node_with(store, unbounded()), reads)
}

fn receive<S: Store>(engine: &mut TestEngine<S>, op: &Operation, seed: [u8; 32]) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame: encode_envelope_frame(&sealed(op, seed), 400).expect("tient"),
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
    let (mut engine, reads) = counting_node();
    let op = root(REFERENCE_SEED, STATE, 1, 1);
    let first = receive(&mut engine, &op, REFERENCE_SEED);
    assert!(matches!(
        first.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    reads.reset();
    let dup = receive(&mut engine, &op, REFERENCE_SEED);
    assert!(matches!(
        dup.ingestions.as_slice(),
        [Ingestion::AlreadyPresent(_)]
    ));
    assert_eq!(
        reads.entity_ops.get(),
        0,
        "un doublon AlreadyPresent ne doit pas scanner entity_ops pour note_equivocation"
    );
}

/// Lectures de la dernière insertion d'une chaîne `state` de `length` opérations.
fn reads_of_the_last_insertion(length: u64) -> (usize, usize, usize) {
    let (mut engine, reads) = counting_node();
    let mut parents = Vec::new();
    for offset in 1..=length {
        let op = state_at(
            REFERENCE_SEED,
            STATE,
            REFERENCE_HLC + offset,
            parents,
            vec![1],
        );
        reads.reset();
        parents = vec![inserted_id(&receive(&mut engine, &op, REFERENCE_SEED))];
    }
    reads.totals()
}

#[test]
fn a_successor_of_the_heads_is_inserted_with_as_many_reads_on_a_long_chain_as_on_a_short_one() {
    let short = reads_of_the_last_insertion(10);
    let long = reads_of_the_last_insertion(1_000);

    assert_eq!(long, short, "(get, heads, entity_ops)");
    assert_eq!(long.2, 0, "le journal de l'entité n'est pas parcouru");
}

/// Temps d'un `handle` d'une opération qui prolonge une chaîne : médiane des 101 insertions qui
/// suivent `length` opérations, et lectures de la dernière.
#[test]
#[ignore = "mesure, en --release"]
fn measure_the_insertion_time_along_a_chain() {
    for length in [10, 100, 1_000, 2_000] {
        let (mut engine, reads) = counting_node();
        let mut parents = Vec::new();
        let mut times = Vec::new();
        for offset in 1..=length + 101 {
            let op = state_at(
                REFERENCE_SEED,
                STATE,
                REFERENCE_HLC + offset,
                parents,
                vec![1],
            );
            let event = Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: LinkId(7),
                frame: encode_envelope_frame(&sealed(&op, REFERENCE_SEED), 400).expect("tient"),
                now: host(NOW),
            };
            reads.reset();
            let start = std::time::Instant::now();
            let output = engine.handle(event).expect("réception");
            if offset > length {
                times.push(start.elapsed());
            }
            parents = vec![inserted_id(&output)];
        }
        times.sort();
        println!(
            "{length} opérations : {:?} par insertion, (get, heads, entity_ops) = {:?}",
            times.get(50).expect("101 mesures"),
            reads.totals()
        );
    }
}

#[test]
fn a_shared_parent_is_still_searched_when_only_one_of_the_parents_is_a_head() {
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
    receive(&mut engine, &first, REFERENCE_SEED);
    let elsewhere = root(OTHER_SEED, STATE, 3, 6);
    let elsewhere_id = inserted_id(&receive(&mut engine, &elsewhere, OTHER_SEED));

    let second = state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + 4,
        vec![parent_id, elsewhere_id],
        vec![2],
    );
    let output = receive(&mut engine, &second, REFERENCE_SEED);

    assert_eq!(equivocation_proofs(&output).len(), 1);
}

/// Auteur de chaque opération et positions, parmi les opérations tenues, de ses parents.
fn histories() -> impl Strategy<Value = Vec<(bool, Vec<usize>)>> {
    prop::collection::vec(
        (any::<bool>(), prop::collection::vec(any::<usize>(), 0..=2)),
        1..16,
    )
}

/// Paire que rend la recherche dans tout le journal de l'entité : la première opération tenue du
/// même auteur qui forme avec `op` deux racines ou partage un de ses parents.
fn full_search(engine: &TestEngine, op: &Operation) -> Option<(OpId, OpId)> {
    let store = engine.store();
    let held = store.entity_ops(&name(STATE)).expect("journal");
    let other_id = held.into_iter().find(|id| {
        let other = store.get(id).expect("lecture").expect("tenue");
        let other = other.op();
        other.author() == op.author()
            && ((op.parents().is_empty() && other.parents().is_empty())
                || op.parents().iter().any(|p| other.parents().contains(p)))
    })?;
    let id = op_id(op);
    Some((id.min(other_id), id.max(other_id)))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn the_proofs_are_those_of_a_search_through_the_whole_journal(history in histories()) {
        // Un plafond bas fait aussi passer par le refus, qui cherche l'équivoque de son côté.
        let mut config = EngineConfig::default();
        config.max_heads_per_author = MaxHeadsPerAuthor::try_new(2).expect("plafond non nul");
        let mut engine = node_with(MemStore::new(), config);
        let mut reported = BTreeSet::new();
        for (offset, (other, picks)) in history.into_iter().enumerate() {
            let seed = if other { OTHER_SEED } else { REFERENCE_SEED };
            let held = engine.store().entity_ops(&name(STATE)).expect("journal");
            let parents: BTreeSet<OpId> = picks
                .iter()
                .filter_map(|pick| held.get(pick.checked_rem(held.len())?).copied())
                .collect();
            let hlc = REFERENCE_HLC + 1 + u64::try_from(offset).expect("petit");
            let op = state_at(seed, STATE, hlc, parents.into_iter().collect(), vec![1]);
            let expected = full_search(&engine, &op).filter(|_| !reported.contains(&other));

            let output = receive(&mut engine, &op, seed);

            let emitted: Vec<(OpId, OpId)> = equivocation_proofs(&output)
                .iter()
                .map(|proof| (op_id(proof.op_a()), op_id(proof.op_b())))
                .collect();
            prop_assert_eq!(&emitted, &expected.into_iter().collect::<Vec<_>>());
            if expected.is_some() {
                reported.insert(other);
            }
        }
    }
}
