use mx_core::{NodeId, OpId, Operation, PublicKey, UnixMillis};
use mx_crypto::{op_id, Ed25519Signer, VerifyEquivocation};
use mx_engine::{
    encode_envelope_frame, encode_parents_request_frame, Action, Engine, EngineConfig, Event,
    Ingestion, LinkId, MaxHeadsError, MaxHeadsPerAuthor, Output, ParentsRequest, Refusal,
};
use mx_ports::{AllowAll, Signer, Store};
use mx_store_mem::MemStore;
use proptest::prelude::*;

use crate::support::{
    enrolment_op_by, name, obs_at, open_link, registry_enrolling, sealed, signer, state_at, stored,
    ADMIN_SEED, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const STATE: &str = "/t1/c42/state/track/7f3a";
const OTHER_STATE: &str = "/t1/c42/state/track/9999";
const OBS: &str = "/t1/c42/obs/track/7f3a";
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const FROM: LinkId = LinkId(7);

fn author(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn node_with_max(max: usize) -> TestEngine {
    let mut config = crate::support::quiet_config();
    config.max_heads_per_author = MaxHeadsPerAuthor::try_new(max).expect("plafond non nul");
    Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[author(REFERENCE_SEED), author(OTHER_SEED)]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn receive(engine: &mut TestEngine, op: &Operation, seed: [u8; 32]) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: FROM,
            frame: encode_envelope_frame(&sealed(op, seed), 400).expect("tient"),
            now: NOW,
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

fn child(seed: [u8; 32], entity: &str, offset: u64, parents: Vec<OpId>, payload: u8) -> Operation {
    state_at(seed, entity, REFERENCE_HLC + offset, parents, vec![payload])
}

fn heads(engine: &TestEngine, entity: &str) -> Vec<OpId> {
    engine
        .store()
        .heads(&name(entity))
        .expect("têtes de l'entité")
}

#[test]
fn the_ceiling_defaults_to_16_outside_class_0_and_8_in_class_0() {
    assert_eq!(
        crate::support::quiet_config().max_heads_per_author.get(),
        16
    );
    assert_eq!(EngineConfig::class_0().max_heads_per_author.get(), 8);
    assert_eq!(MaxHeadsPerAuthor::try_new(0), Err(MaxHeadsError::Zero));
    assert_eq!(MaxHeadsPerAuthor::try_from(0), Err(MaxHeadsError::Zero));
    assert_eq!(
        MaxHeadsPerAuthor::try_new(5).map(MaxHeadsPerAuthor::get),
        Ok(5)
    );
    assert_eq!(
        MaxHeadsPerAuthor::try_from(3).map(MaxHeadsPerAuthor::get),
        Ok(3)
    );
    assert_eq!(
        MaxHeadsPerAuthor::try_new(8)
            .expect("plafond non nul")
            .to_string(),
        "8"
    );
}

#[test]
fn heads_of_one_author_are_admitted_up_to_the_ceiling_inclusive() {
    let mut engine = node_with_max(3);
    for offset in 1..=3 {
        let payload = u8::try_from(offset).expect("petit");
        let output = receive(
            &mut engine,
            &root(REFERENCE_SEED, STATE, offset, payload),
            REFERENCE_SEED,
        );
        assert!(matches!(
            output.ingestions.as_slice(),
            [Ingestion::Inserted(_)]
        ));
    }
    assert_eq!(stored(engine.store()), 3);
    assert_eq!(heads(&engine, STATE).len(), 3);
}

#[test]
fn the_head_beyond_the_ceiling_is_refused_not_stored_and_not_relayed() {
    let mut engine = node_with_max(2);
    open_link(&mut engine, FROM);
    for offset in 1..=2 {
        let payload = u8::try_from(offset).expect("petit");
        receive(
            &mut engine,
            &root(REFERENCE_SEED, STATE, offset, payload),
            REFERENCE_SEED,
        );
    }
    let beyond = root(REFERENCE_SEED, STATE, 3, 3);
    let beyond_id = op_id(&beyond);
    let output = receive(&mut engine, &beyond, REFERENCE_SEED);
    assert!(
        matches!(
            output.ingestions.as_slice(),
            [Ingestion::Refused(Refusal::TooManyHeads {
                author: refused_author,
                entity: refused_entity,
                heads: refused_heads,
                max: refused_max,
            })] if *refused_author == author(REFERENCE_SEED)
                && *refused_entity == name(STATE)
                && *refused_heads == 3
                && refused_max.get() == 2
        ),
        "refus TooManyHeads attendu, obtenu {:?}",
        output.ingestions
    );
    assert!(output.actions.is_empty());
    assert_eq!(stored(engine.store()), 2);
    assert!(Store::get(engine.store(), &beyond_id)
        .expect("lecture")
        .is_none());
    assert_eq!(heads(&engine, STATE).len(), 2);
    let request =
        ParentsRequest::new(vec![beyond_id.prefix()], Vec::new()).expect("demande valide");
    let frame = encode_parents_request_frame(&request, 200).expect("tient");
    let answer = engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: FROM,
            frame,
            now: NOW,
        })
        .expect("réception");
    assert!(
        answer.actions.is_empty(),
        "l'opération refusée ne doit pas être relayée : {:?}",
        answer.actions
    );
}

#[test]
fn a_full_ceiling_for_one_author_does_not_block_another_author_on_the_same_entity() {
    let mut engine = node_with_max(2);
    for offset in 1..=2 {
        let payload = u8::try_from(offset).expect("petit");
        receive(
            &mut engine,
            &root(REFERENCE_SEED, STATE, offset, payload),
            REFERENCE_SEED,
        );
    }
    let refused = receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 3, 3),
        REFERENCE_SEED,
    );
    assert!(matches!(
        refused.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::TooManyHeads { .. })]
    ));
    let other_first = receive(&mut engine, &root(OTHER_SEED, STATE, 4, 4), OTHER_SEED);
    assert!(matches!(
        other_first.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    let other_second = receive(&mut engine, &root(OTHER_SEED, STATE, 5, 5), OTHER_SEED);
    assert!(matches!(
        other_second.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    let other_third = receive(&mut engine, &root(OTHER_SEED, STATE, 6, 6), OTHER_SEED);
    assert!(matches!(
        other_third.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::TooManyHeads { .. })]
    ));
    assert_eq!(stored(engine.store()), 4);
}

#[test]
fn an_operation_citing_heads_of_its_author_is_admitted_at_the_ceiling() {
    let mut engine = node_with_max(2);
    let first = inserted_id(&receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 1, 1),
        REFERENCE_SEED,
    ));
    let second = inserted_id(&receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 2, 2),
        REFERENCE_SEED,
    ));
    let refused = receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 3, 3),
        REFERENCE_SEED,
    );
    assert!(matches!(
        refused.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::TooManyHeads { .. })]
    ));
    let maintaining = child(REFERENCE_SEED, STATE, 4, vec![first], 4);
    let maintaining_id = inserted_id(&receive(&mut engine, &maintaining, REFERENCE_SEED));
    let mut at_ceiling = heads(&engine, STATE);
    at_ceiling.sort();
    let mut expected = vec![second, maintaining_id];
    expected.sort();
    assert_eq!(at_ceiling, expected);

    let merging = child(REFERENCE_SEED, STATE, 5, vec![second, maintaining_id], 5);
    let merging_id = inserted_id(&receive(&mut engine, &merging, REFERENCE_SEED));
    assert_eq!(heads(&engine, STATE), vec![merging_id]);
    assert_eq!(stored(engine.store()), 4);
}

#[test]
fn a_refused_op_that_proves_equivocation_still_emits_it_once_before_the_refusal() {
    let mut engine = node_with_max(1);
    let first = root(REFERENCE_SEED, STATE, 1, 1);
    let first_id = inserted_id(&receive(&mut engine, &first, REFERENCE_SEED));
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);

    let second = root(REFERENCE_SEED, STATE, 2, 2);
    let output = receive(&mut engine, &second, REFERENCE_SEED);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::TooManyHeads { .. })]
    ));
    let [Action::Equivocation(proof)] = output.actions.as_slice() else {
        panic!(
            "preuve d'équivoque attendue avant le refus, obtenu {:?}",
            output.actions
        );
    };
    assert_eq!(proof.verify(), Ok(()));
    assert!(
        proof.op_a() == &second || proof.op_b() == &second,
        "la preuve doit porter l'opération refusée"
    );
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 1);
    assert_eq!(stored(engine.store()), 1);
    assert_eq!(heads(&engine, STATE), vec![first_id]);

    let third = receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 3, 3),
        REFERENCE_SEED,
    );
    assert!(matches!(
        third.ingestions.as_slice(),
        [Ingestion::Refused(Refusal::TooManyHeads { .. })]
    ));
    assert!(third.actions.is_empty());
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 1);
    assert_eq!(stored(engine.store()), 1);
}

#[test]
fn registry_operations_under_the_reserved_cell_ignore_the_ceiling() {
    let mut engine = node_with_max(1);
    let target = author(REFERENCE_SEED);
    for offset in [1, 2] {
        let op = enrolment_op_by(ADMIN_SEED, &target, REFERENCE_HLC + offset);
        let output = receive(&mut engine, &op, ADMIN_SEED);
        assert!(
            matches!(output.ingestions.as_slice(), [Ingestion::Inserted(_)]),
            "enrôlement {offset} : {:?}",
            output.ingestions
        );
    }
}

#[test]
fn observation_operations_ignore_the_ceiling() {
    let mut engine = node_with_max(1);
    for offset in [1, 2] {
        let payload = u8::try_from(offset).expect("petit");
        let op = obs_at(REFERENCE_SEED, OBS, REFERENCE_HLC + offset, vec![payload]);
        let output = receive(&mut engine, &op, REFERENCE_SEED);
        assert!(
            matches!(output.ingestions.as_slice(), [Ingestion::Inserted(_)]),
            "observation {offset} : {:?}",
            output.ingestions
        );
    }
}

#[test]
fn an_operation_already_stored_is_already_present_even_at_the_ceiling() {
    let mut engine = node_with_max(1);
    let first = root(REFERENCE_SEED, STATE, 1, 1);
    let first_id = inserted_id(&receive(&mut engine, &first, REFERENCE_SEED));
    let second = child(REFERENCE_SEED, STATE, 2, vec![first_id], 2);
    inserted_id(&receive(&mut engine, &second, REFERENCE_SEED));
    let again = receive(&mut engine, &first, REFERENCE_SEED);
    assert_eq!(again.ingestions, vec![Ingestion::AlreadyPresent(first_id)]);
    assert!(again.actions.is_empty());
    assert_eq!(stored(engine.store()), 2);
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);
}

#[test]
fn receiving_the_current_head_again_at_the_ceiling_is_already_present() {
    let mut engine = node_with_max(1);
    let op = root(REFERENCE_SEED, STATE, 1, 1);
    let id = inserted_id(&receive(&mut engine, &op, REFERENCE_SEED));
    let again = receive(&mut engine, &op, REFERENCE_SEED);
    assert_eq!(again.ingestions, vec![Ingestion::AlreadyPresent(id)]);
    assert!(again.actions.is_empty());
    assert_eq!(stored(engine.store()), 1);
    assert_eq!(heads(&engine, STATE), vec![id]);
}

#[test]
fn an_out_of_order_chain_waits_for_its_parent_instead_of_hitting_the_ceiling() {
    let mut engine = node_with_max(1);
    let first = root(REFERENCE_SEED, STATE, 1, 1);
    let second = child(REFERENCE_SEED, STATE, 2, vec![op_id(&first)], 2);
    let third = child(REFERENCE_SEED, STATE, 3, vec![op_id(&second)], 3);
    let first_id = inserted_id(&receive(&mut engine, &first, REFERENCE_SEED));

    let waiting = receive(&mut engine, &third, REFERENCE_SEED);
    assert_eq!(
        waiting.ingestions,
        vec![Ingestion::AwaitingParents {
            id: op_id(&third),
            missing: vec![op_id(&second)],
        }]
    );
    assert_eq!(stored(engine.store()), 1);
    assert_eq!(heads(&engine, STATE), vec![first_id]);

    let arrival = receive(&mut engine, &second, REFERENCE_SEED);
    assert_eq!(
        arrival.ingestions,
        vec![
            Ingestion::Inserted(op_id(&second)),
            Ingestion::Inserted(op_id(&third)),
        ]
    );
    assert_eq!(stored(engine.store()), 3);
    assert_eq!(heads(&engine, STATE), vec![op_id(&third)]);
}

#[test]
fn a_foreign_parent_is_refused_before_the_ceiling_without_equivocation() {
    let mut engine = node_with_max(1);
    let head = inserted_id(&receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 1, 1),
        REFERENCE_SEED,
    ));
    let foreign = root(REFERENCE_SEED, OTHER_STATE, 2, 2);
    let foreign_id = inserted_id(&receive(&mut engine, &foreign, REFERENCE_SEED));
    let citing = child(REFERENCE_SEED, STATE, 3, vec![foreign_id], 3);

    let output = receive(&mut engine, &citing, REFERENCE_SEED);
    assert_eq!(
        output.ingestions,
        vec![Ingestion::Refused(Refusal::ForeignParent {
            parent: foreign_id,
            entity: name(STATE),
        })]
    );
    assert!(output.actions.is_empty());
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 0);
    assert_eq!(stored(engine.store()), 2);
    assert_eq!(heads(&engine, STATE), vec![head]);
}

#[test]
fn a_pending_operation_is_refused_at_the_ceiling_when_its_parent_arrives() {
    let mut engine = node_with_max(1);
    inserted_id(&receive(
        &mut engine,
        &root(REFERENCE_SEED, STATE, 1, 1),
        REFERENCE_SEED,
    ));
    let parent = root(OTHER_SEED, STATE, 2, 2);
    let parent_id = op_id(&parent);
    let waiting = child(REFERENCE_SEED, STATE, 3, vec![parent_id], 3);
    let waiting_output = receive(&mut engine, &waiting, REFERENCE_SEED);
    assert_eq!(
        waiting_output.ingestions,
        vec![Ingestion::AwaitingParents {
            id: op_id(&waiting),
            missing: vec![parent_id],
        }]
    );

    let arrival = receive(&mut engine, &parent, OTHER_SEED);
    assert_eq!(arrival.ingestions.len(), 2);
    assert!(matches!(
        arrival.ingestions.first(),
        Some(Ingestion::Inserted(id)) if *id == parent_id
    ));
    assert!(matches!(
        arrival.ingestions.get(1),
        Some(Ingestion::Refused(Refusal::TooManyHeads { .. }))
    ));
    assert_eq!(stored(engine.store()), 2);
    assert!(Store::get(engine.store(), &op_id(&waiting))
        .expect("lecture")
        .is_none());
    assert_eq!(heads(&engine, STATE).len(), 2);
}

#[test]
fn a_pending_operation_emits_its_equivocation_when_settle_refuses_it_at_the_ceiling() {
    let mut engine = node_with_max(1);
    let shared = root(OTHER_SEED, STATE, 1, 1);
    let shared_id = inserted_id(&receive(&mut engine, &shared, OTHER_SEED));
    let first = child(REFERENCE_SEED, STATE, 2, vec![shared_id], 1);
    inserted_id(&receive(&mut engine, &first, REFERENCE_SEED));
    let missing = child(OTHER_SEED, STATE, 3, vec![shared_id], 3);
    let missing_id = op_id(&missing);
    let waiting = child(REFERENCE_SEED, STATE, 4, vec![shared_id, missing_id], 2);
    let waiting_output = receive(&mut engine, &waiting, REFERENCE_SEED);
    assert_eq!(
        waiting_output.ingestions,
        vec![Ingestion::AwaitingParents {
            id: op_id(&waiting),
            missing: vec![missing_id],
        }]
    );

    let arrival = receive(&mut engine, &missing, OTHER_SEED);
    assert_eq!(arrival.ingestions.len(), 2);
    assert!(matches!(
        arrival.ingestions.first(),
        Some(Ingestion::Inserted(id)) if *id == missing_id
    ));
    assert!(matches!(
        arrival.ingestions.get(1),
        Some(Ingestion::Refused(Refusal::TooManyHeads { .. }))
    ));
    let proofs: Vec<_> = arrival
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Equivocation(proof) => Some(proof),
            _ => None,
        })
        .collect();
    assert_eq!(proofs.len(), 1);
    assert_eq!(proofs.first().map(|proof| proof.verify()), Some(Ok(())));
    assert!(
        proofs
            .first()
            .is_some_and(|proof| proof.op_a() == &waiting || proof.op_b() == &waiting),
        "la preuve doit porter l'opération ré-ingérée"
    );
    assert_eq!(engine.equivocations(&author(REFERENCE_SEED)), 1);
    assert_eq!(stored(engine.store()), 3);
    assert!(Store::get(engine.store(), &op_id(&waiting))
        .expect("lecture")
        .is_none());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn the_number_of_heads_of_one_author_never_exceeds_the_ceiling(
        max in 1usize..=4,
        plans in prop::collection::vec(
            (0u8..3, prop::collection::vec(0usize..8, 0..=2)),
            0..=12,
        ),
    ) {
        let mut engine = node_with_max(max);
        for (index, (payload, picks)) in plans.into_iter().enumerate() {
            let offset = u64::try_from(index).expect("petit") + 1;
            let current = heads(&engine, STATE);
            let parents = if current.is_empty() || picks.is_empty() {
                Vec::new()
            } else {
                picks
                    .iter()
                    .map(|pick| current[pick % current.len()])
                    .collect()
            };
            let op = child(REFERENCE_SEED, STATE, offset, parents, payload);
            receive(&mut engine, &op, REFERENCE_SEED);
            let owned = heads(&engine, STATE)
                .into_iter()
                .filter(|id| {
                    engine
                        .store()
                        .get(id)
                        .expect("lecture")
                        .is_some_and(|held| held.op().author() == author(REFERENCE_SEED))
                })
                .count();
            prop_assert!(owned <= max, "graine {index}: {owned} têtes pour un plafond de {max}");
        }
    }
}
