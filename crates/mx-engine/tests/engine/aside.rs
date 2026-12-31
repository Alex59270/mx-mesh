//! Réception d'une écriture retirée qu'une écriture en attente cite : gardée à part, puis rangée
//! avec elle.

use std::collections::BTreeMap;
use std::rc::Rc;

use mx_core::{Hlc, NodeId, OpId, Operation, ParentPrefix, Priority};
use mx_crdt::Mutation;
use mx_crypto::compress;
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_envelope_frame, Action, EngineConfig, Event,
    FrameBody, Ingestion, LinkId, MaxHeadsPerAuthor, Output, Refusal,
};
use mx_ports::{Frame, Store};
use mx_store_mem::MemStore;

use crate::cut_parents::{
    key, node, put, receive, restarted, revoke, revoke_at, sorted, tick, write, TestEngine, BASE,
    CAPTURED, ENTITY, FROM, HONEST, NOW,
};
use crate::cut_parents_retained::{base_registry, engine_with, ENROLLED};
use crate::support::{
    host, name, obs_at, open_link, registry_enrolling_with_expiry, sealed, set, state_at, verified,
    CountingStore,
};

fn receive_frame<S: Store>(engine: &mut TestEngine<S>, frame: Frame, from: LinkId) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from,
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

fn receive_from(engine: &mut TestEngine, op: &Operation, seed: [u8; 32], from: LinkId) -> Output {
    let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    receive_frame(engine, frame, from)
}

/// Une écriture `state` de `seed` datée `BASE + offset`, et son identifiant.
pub(crate) fn write_at(seed: [u8; 32], offset: u64, parents: &[OpId]) -> (Operation, OpId) {
    let value = set(&offset.to_be_bytes());
    let op = state_at(seed, ENTITY, BASE + offset, parents.to_vec(), value);
    let id = verified(&op, seed).id();
    (op, id)
}

fn published(output: &Output) -> usize {
    output
        .actions
        .iter()
        .filter(|action| matches!(action, Action::Publish(_)))
        .count()
}

#[test]
fn a_cut_parent_is_stored_with_the_waiting_write_that_cites_it() {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    revoke(&mut engine);
    let (cut, cut_id) = write_at(CAPTURED, 100, &[valid]);
    let (above, above_id) = write_at(HONEST, 900, &[cut_id]);

    let waiting = receive(&mut engine, &above, HONEST);
    assert!(
        matches!(
            waiting.ingestions.as_slice(),
            [Ingestion::AwaitingParents { .. }]
        ),
        "{:?}",
        waiting.ingestions
    );
    let output = receive(&mut engine, &cut, CAPTURED);

    assert_eq!(
        output.ingestions,
        [Ingestion::KeptAside(cut_id), Ingestion::Inserted(above_id)]
    );
    assert_eq!(published(&output), 1);
    assert_eq!(
        sorted(engine.store().entity_ops(&name(ENTITY)).expect("lecture")),
        sorted(vec![valid, cut_id, above_id])
    );
}

/// Ce que le journal tient pour l'entité.
fn journal(engine: &TestEngine) -> Vec<OpId> {
    sorted(engine.store().entity_ops(&name(ENTITY)).expect("lecture"))
}

/// `V` puis la révocation : rend le nœud et `V`.
fn informed() -> (TestEngine, OpId) {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    revoke(&mut engine);
    (engine, valid)
}

/// [`informed`] au profil de classe 0, débit par voisin mis à part : l'antichambre n'a que douze
/// places.
pub(crate) fn cramped() -> (TestEngine, OpId) {
    let mut config = EngineConfig::class_0();
    config.admission = EngineConfig::default().admission;
    let mut engine = engine_with(MemStore::new(), base_registry(), config);
    let valid = put(&mut engine, HONEST, 10, &[]);
    revoke(&mut engine);
    (engine, valid)
}

/// Une chaîne de `len` retirées sur `under`, de la plus basse à la plus haute.
pub(crate) fn cut_chain(under: OpId, len: u64, offset: u64) -> Vec<(Operation, OpId)> {
    let mut top = under;
    (0..len)
        .map(|rank| {
            let (op, id) = write_at(CAPTURED, offset + rank, &[top]);
            top = id;
            (op, id)
        })
        .collect()
}

/// Livre `above` puis la chaîne de la plus haute à la plus basse, et rend chaque sortie.
fn top_down<S: Store>(
    engine: &mut TestEngine<S>,
    above: &Operation,
    chain: &[(Operation, OpId)],
) -> Vec<Ingestion> {
    let mut seen = receive(engine, above, HONEST).ingestions;
    for (op, _) in chain.iter().rev() {
        seen.extend(receive(engine, op, CAPTURED).ingestions);
    }
    seen
}

fn kept_count(ingestions: &[Ingestion]) -> usize {
    ingestions
        .iter()
        .filter(|ingestion| matches!(ingestion, Ingestion::KeptAside(_)))
        .count()
}

/// Les préfixes demandés par `output`, trame par trame.
fn requested(output: &Output) -> Vec<Vec<ParentPrefix>> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => match decode_frame(frame).expect("trame") {
                FrameBody::ParentsRequest(request) => Some(request.prefixes().to_vec()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn a_cut_write_that_nothing_cites_is_refused_and_stored_nowhere() {
    let (mut engine, valid) = informed();
    let (cut, _) = write_at(CAPTURED, 100, &[valid]);

    let output = receive(&mut engine, &cut, CAPTURED);

    assert!(
        matches!(
            output.ingestions.as_slice(),
            [Ingestion::Refused(Refusal::Unauthorized { .. })]
        ),
        "{:?}",
        output.ingestions
    );
    assert_eq!(journal(&engine), vec![valid]);
}

#[test]
fn twelve_cut_writes_are_kept_and_stored_with_the_write_that_stands_on_them() {
    let (mut engine, valid) = informed();
    let chain = cut_chain(valid, 12, 100);
    let (above, above_id) = write_at(HONEST, 900, &[chain[11].1]);

    let seen = top_down(&mut engine, &above, &chain);

    assert_eq!(kept_count(&seen), 12);
    assert_eq!(seen.last(), Some(&Ingestion::Inserted(above_id)));
    let mut expected: Vec<OpId> = chain.iter().map(|(_, id)| *id).collect();
    expected.extend([valid, above_id]);
    assert_eq!(journal(&engine), sorted(expected));
}

#[test]
fn a_thirteenth_cut_write_of_one_chain_has_no_place_and_nothing_is_stored() {
    let (mut engine, valid) = cramped();
    let chain = cut_chain(valid, 13, 100);
    let (above, _) = write_at(HONEST, 900, &[chain[12].1]);

    let seen = top_down(&mut engine, &above, &chain);

    // Les douze plus hautes restent ; la plus basse n'a pas de place.
    assert_eq!(kept_count(&seen), 12);
    assert!(
        matches!(
            seen.last(),
            Some(Ingestion::Refused(Refusal::Unauthorized { .. }))
        ),
        "{seen:?}"
    );
    // Douze retirées sur une absente : l'attente n'est pas rouverte.
    let waits = seen
        .iter()
        .filter(|ingestion| matches!(ingestion, Ingestion::AwaitingParents { .. }));
    assert_eq!(waits.count(), 1, "{seen:?}");
    assert_eq!(journal(&engine), vec![valid]);
}

/// `held` retirées arrivées avant la révocation, puis `given` de plus sous une même écriture.
fn over_held_cut_writes(held: u64, given: u64) -> (TestEngine, Vec<Ingestion>) {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    let chain = cut_chain(valid, held + given, 100);
    let (before, after) = chain.split_at(usize::try_from(held).expect("tient"));
    for (op, _) in before {
        receive(&mut engine, op, CAPTURED);
    }
    revoke(&mut engine);
    let (above, _) = write_at(HONEST, 900, &[chain[chain.len() - 1].1]);
    let seen = top_down(&mut engine, &above, after);
    (engine, seen)
}

#[test]
fn the_cut_writes_of_the_journal_count_with_the_given_ones() {
    let (engine, seen) = over_held_cut_writes(1, 11);
    assert!(
        matches!(seen.last(), Some(Ingestion::Inserted(_))),
        "{seen:?}"
    );
    assert_eq!(journal(&engine).len(), 14);

    let (engine, seen) = over_held_cut_writes(1, 12);
    assert!(
        matches!(
            seen.last(),
            Some(Ingestion::Refused(Refusal::TooManyCutParents { .. }))
        ),
        "{seen:?}"
    );
    assert_eq!(journal(&engine).len(), 2, "aucune retirée de plus");
}

#[test]
fn a_neighbor_that_floods_does_not_evict_the_cut_writes_of_another() {
    let (mut engine, valid) = cramped();
    let other = LinkId(8);
    let (first, first_id) = write_at(CAPTURED, 100, &[valid]);
    let (second, second_id) = write_at(CAPTURED, 101, &[valid]);
    let (above, above_id) = write_at(HONEST, 900, &[first_id, second_id]);
    // Les écritures du voisin qui inonde attendent d'abord : sans le partage entre voisins,
    // celles de l'autre, plus récentes, partiraient les premières.
    let flood: Vec<Operation> = (0..14)
        .map(|rank| {
            let (cut, cut_id) = write_at(CAPTURED, 200 + rank, &[valid]);
            let (_, never) = write_at(CAPTURED, 300 + rank, &[valid]);
            let (waiting, _) = write_at(HONEST, 400 + rank, &[cut_id, never]);
            receive(&mut engine, &waiting, HONEST);
            cut
        })
        .collect();
    receive_from(&mut engine, &above, HONEST, other);
    receive_from(&mut engine, &first, CAPTURED, other);
    for cut in &flood {
        receive(&mut engine, cut, CAPTURED);
    }

    let output = receive_from(&mut engine, &second, CAPTURED, other);

    assert_eq!(
        output.ingestions,
        [
            Ingestion::KeptAside(second_id),
            Ingestion::Inserted(above_id)
        ]
    );
}

/// `from` donne une retirée de rang `rank`, citée par une écriture qui attend aussi un parent que
/// personne n'envoie.
fn fill(engine: &mut TestEngine, valid: OpId, rank: u64, from: LinkId) -> OpId {
    let (cut, cut_id) = write_at(CAPTURED, 200 + rank, &[valid]);
    let (_, never) = write_at(CAPTURED, 300 + rank, &[valid]);
    let (waiting, _) = write_at(HONEST, 400 + rank, &[cut_id, never]);
    receive(engine, &waiting, HONEST);
    receive_from(engine, &cut, CAPTURED, from);
    cut_id
}

#[test]
fn a_full_aside_shared_equally_takes_the_place_of_the_neighbor_that_gives() {
    let (mut engine, valid) = cramped();
    let other = LinkId(8);
    let (first, first_id) = write_at(CAPTURED, 100, &[valid]);
    let (second, second_id) = write_at(CAPTURED, 101, &[valid]);
    let (above, above_id) = write_at(HONEST, 900, &[first_id, second_id]);
    receive(&mut engine, &above, HONEST);
    receive_from(&mut engine, &first, CAPTURED, other);
    for rank in 0..5 {
        fill(&mut engine, valid, rank, other);
    }
    for rank in 5..12 {
        fill(&mut engine, valid, rank, FROM);
    }

    let output = receive(&mut engine, &second, CAPTURED);

    assert_eq!(
        output.ingestions,
        [
            Ingestion::KeptAside(second_id),
            Ingestion::Inserted(above_id)
        ]
    );
}

#[test]
fn between_neighbors_holding_as_much_the_one_that_gives_loses_its_own_place() {
    let (mut engine, valid) = cramped();
    let (other, third) = (LinkId(8), LinkId(9));
    let (first, first_id) = write_at(CAPTURED, 100, &[valid]);
    let (second, second_id) = write_at(CAPTURED, 101, &[valid]);
    let (above, above_id) = write_at(HONEST, 900, &[first_id, second_id]);
    receive(&mut engine, &above, HONEST);
    receive_from(&mut engine, &first, CAPTURED, other);
    let mut youngest_of_other = first_id;
    for rank in 0..5 {
        youngest_of_other = fill(&mut engine, valid, rank, other);
    }
    fill(&mut engine, valid, 5, third);
    for rank in 6..11 {
        fill(&mut engine, valid, rank, FROM);
    }

    let output = receive(&mut engine, &second, CAPTURED);
    let (probe, probe_id) = write_at(HONEST, 950, &[youngest_of_other]);
    let probed = receive(&mut engine, &probe, HONEST);

    assert_eq!(
        output.ingestions,
        [
            Ingestion::KeptAside(second_id),
            Ingestion::Inserted(above_id)
        ]
    );
    assert_eq!(probed.ingestions, [Ingestion::Inserted(probe_id)]);
}

#[test]
fn in_leaf_mode_a_thirteenth_neighbor_leaves_the_oldest_cut_write_in_its_place() {
    let (mut engine, valid) = cramped();
    let (first, first_id) = write_at(CAPTURED, 100, &[valid]);
    let (second, second_id) = write_at(CAPTURED, 101, &[valid]);
    let (above, above_id) = write_at(HONEST, 900, &[first_id, second_id]);
    receive(&mut engine, &above, HONEST);
    receive_from(&mut engine, &first, CAPTURED, LinkId(20));
    for rank in 0..11 {
        fill(&mut engine, valid, u64::from(rank), LinkId(21 + rank));
    }

    let output = receive_from(&mut engine, &second, CAPTURED, LinkId(40));

    assert_eq!(
        output.ingestions,
        [
            Ingestion::KeptAside(second_id),
            Ingestion::Inserted(above_id)
        ]
    );
}

#[test]
fn a_waiting_write_costs_no_more_journal_reads_while_nothing_is_kept_aside() {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_with(store, base_registry(), EngineConfig::default());
    let (_, missing) = write_at(ENROLLED, 100, &[]);
    let (waiting, _) = write_at(ENROLLED, 200, &[missing]);
    reads.reset();

    receive(&mut engine, &waiting, ENROLLED);

    // Les deux lectures du parent, comme avant l'antichambre.
    assert_eq!(reads.totals(), (2, 0, 0));
}

#[test]
fn a_kept_cut_write_is_no_candidate_for_another_prefix() {
    let (mut engine, valid) = informed();
    fill(&mut engine, valid, 0, FROM);
    let (_, unknown) = write_at(CAPTURED, 100, &[valid]);
    let (above, _) = write_at(HONEST, 900, &[unknown]);
    let unit = compress(&sealed(&above, HONEST)).expect("compressible");
    let frame = encode_compressed_frame(&unit, 400).expect("tient");

    let output = receive_frame(&mut engine, frame, FROM);

    assert!(
        matches!(
            output.ingestions.as_slice(),
            [Ingestion::AwaitingReferences { .. }]
        ),
        "{:?}",
        output.ingestions
    );
}

#[test]
fn a_compressed_write_that_waits_for_something_else_cites_no_other_cut_write() {
    let (mut engine, valid) = informed();
    let (_, unknown) = write_at(CAPTURED, 100, &[valid]);
    let (above, _) = write_at(HONEST, 900, &[unknown]);
    let unit = compress(&sealed(&above, HONEST)).expect("compressible");
    let frame = encode_compressed_frame(&unit, 400).expect("tient");
    receive_frame(&mut engine, frame, FROM);
    let (other, _) = write_at(CAPTURED, 101, &[valid]);

    let output = receive(&mut engine, &other, CAPTURED);

    assert!(
        matches!(
            output.ingestions.as_slice(),
            [Ingestion::Refused(Refusal::Unauthorized { .. })]
        ),
        "{:?}",
        output.ingestions
    );
}

/// `informed` au profil de classe 0, débit par voisin mis à part : tout arrive au même instant.
fn informed_class_0() -> (TestEngine, OpId) {
    let mut config = EngineConfig::class_0();
    config.admission = EngineConfig::default().admission;
    let mut engine = engine_with(MemStore::new(), base_registry(), config);
    let valid = put(&mut engine, ENROLLED, 10, &[]);
    revoke(&mut engine);
    (engine, valid)
}

#[test]
fn a_class_0_node_stores_twelve_cut_writes() {
    let (mut engine, valid) = informed_class_0();
    let chain = cut_chain(valid, 12, 100);
    let (above, above_id) = write_at(ENROLLED, 900, &[chain[11].1]);

    receive(&mut engine, &above, ENROLLED);
    let mut seen = Vec::new();
    for (op, _) in chain.iter().rev() {
        seen.extend(receive(&mut engine, op, CAPTURED).ingestions);
    }

    assert_eq!(kept_count(&seen), 12);
    assert_eq!(seen.last(), Some(&Ingestion::Inserted(above_id)));
    assert_eq!(journal(&engine).len(), 14);
}

#[test]
fn two_neighbors_giving_seven_cut_writes_at_once_both_get_stored() {
    let (mut engine, valid) = informed();
    let neighbors = [(FROM, 100, 900), (LinkId(8), 200, 901)];
    let chains = neighbors.map(|(link, offset, top)| {
        let chain = cut_chain(valid, 7, offset);
        let (above, above_id) = write_at(HONEST, top, &[chain[6].1]);
        receive_from(&mut engine, &above, HONEST, link);
        (link, chain, above_id)
    });

    for depth in (0..7).rev() {
        for (link, chain, _) in &chains {
            receive_from(&mut engine, &chain[depth].0, CAPTURED, *link);
        }
    }

    let stored = journal(&engine);
    assert!(chains.iter().all(|(_, _, above)| stored.contains(above)));
    assert_eq!(stored.len(), 17);
}

#[test]
fn eight_neighbors_giving_twelve_cut_writes_at_once_all_get_stored() {
    let (mut engine, valid) = informed();
    let chains: Vec<_> = (0..8)
        .map(|neighbor| {
            let link = LinkId(20 + neighbor);
            let chain = cut_chain(valid, 12, 1_000 + 100 * u64::from(neighbor));
            let top = 3_000 + u64::from(neighbor);
            let (above, above_id) = write_at(HONEST, top, &[chain[11].1]);
            receive_from(&mut engine, &above, HONEST, link);
            (link, chain, above_id)
        })
        .collect();

    for depth in (0..12).rev() {
        for (link, chain, _) in &chains {
            receive_from(&mut engine, &chain[depth].0, CAPTURED, *link);
        }
    }

    let stored = journal(&engine);
    assert!(chains.iter().all(|(_, _, above)| stored.contains(above)));
    // `V`, puis douze retirées et leur enfant par voisin.
    assert_eq!(stored.len(), 105);
}

#[test]
fn outside_leaf_mode_ninety_six_cut_writes_have_a_place_and_no_more() {
    let (mut engine, valid) = informed();
    let cuts: Vec<(Operation, OpId)> = (0..97)
        .map(|rank| write_at(CAPTURED, 1_000 + rank, &[valid]))
        .collect();
    let (_, never) = write_at(CAPTURED, 2_000, &[valid]);
    // Deux retirées par attente : le tampon d'attente n'en tient que soixante-quatre.
    for (offset, pair) in (3_000..).zip(cuts.chunks(2)) {
        let mut parents: Vec<OpId> = pair.iter().map(|(_, id)| *id).collect();
        parents.push(never);
        let (waiting, _) = write_at(HONEST, offset, &sorted(parents));
        receive(&mut engine, &waiting, HONEST);
    }

    let seen: Vec<Ingestion> = cuts
        .iter()
        .flat_map(|(cut, _)| receive(&mut engine, cut, CAPTURED).ingestions)
        .collect();

    assert_eq!(kept_count(&seen), 96);
    assert!(
        matches!(
            seen.last(),
            Some(Ingestion::Refused(Refusal::Unauthorized { .. }))
        ),
        "{seen:?}"
    );
}

#[test]
fn an_observation_is_never_kept_aside() {
    let (mut engine, _) = informed();
    let obs = obs_at(CAPTURED, "/t1/c42/obs/track/a", BASE + 100, vec![1]);
    let (above, _) = write_at(HONEST, 900, &[verified(&obs, CAPTURED).id()]);
    receive(&mut engine, &above, HONEST);

    let output = receive(&mut engine, &obs, CAPTURED);

    assert!(
        matches!(output.ingestions.as_slice(), [Ingestion::Refused(_)]),
        "{:?}",
        output.ingestions
    );
}

#[test]
fn a_cut_parent_of_another_entity_is_not_stored() {
    let (mut engine, valid) = informed();
    let value = set(b"o");
    let other = state_at(
        CAPTURED,
        "/t1/c42/state/track/other",
        BASE + 100,
        Vec::new(),
        value,
    );
    let other_id = verified(&other, CAPTURED).id();
    let (above, _) = write_at(HONEST, 900, &[other_id]);
    receive(&mut engine, &above, HONEST);

    let output = receive(&mut engine, &other, CAPTURED);

    assert!(
        matches!(
            output.ingestions.last(),
            Some(Ingestion::Refused(Refusal::ForeignParent { .. }))
        ),
        "{:?}",
        output.ingestions
    );
    assert!(engine.store().get(&other_id).expect("lecture").is_none());
    assert_eq!(journal(&engine), vec![valid]);
}

/// Un nœud qui n'accepte qu'une tête par auteur.
fn single_headed() -> TestEngine {
    let mut config = EngineConfig::default();
    config.max_heads_per_author = MaxHeadsPerAuthor::try_new(1).expect("plafond");
    engine_with(MemStore::new(), base_registry(), config)
}

#[test]
fn a_write_refused_after_its_checks_leaves_no_cut_write_in_the_journal() {
    let mut engine = single_headed();
    let valid = put(&mut engine, ENROLLED, 10, &[]);
    revoke(&mut engine);
    // Une autre branche du même auteur : `above` en ferait une seconde tête.
    let other = put(&mut engine, HONEST, 20, &[]);
    let (cut, cut_id) = write_at(CAPTURED, 100, &[valid]);
    let (above, _) = write_at(HONEST, 900, &[cut_id]);
    receive(&mut engine, &above, HONEST);

    let output = receive(&mut engine, &cut, CAPTURED);

    assert!(
        matches!(
            output.ingestions.last(),
            Some(Ingestion::Refused(Refusal::TooManyHeads { .. }))
        ),
        "{:?}",
        output.ingestions
    );
    assert_eq!(journal(&engine), sorted(vec![valid, other]));
}

#[test]
fn the_heads_are_counted_as_if_the_cut_write_were_already_stored() {
    let mut engine = single_headed();
    let valid = put(&mut engine, HONEST, 10, &[]);
    revoke(&mut engine);
    let (cut, cut_id) = write_at(CAPTURED, 100, &[valid]);
    let (above, above_id) = write_at(HONEST, 900, &[cut_id]);
    receive(&mut engine, &above, HONEST);

    let output = receive(&mut engine, &cut, CAPTURED);

    assert_eq!(
        output.ingestions,
        [Ingestion::KeptAside(cut_id), Ingestion::Inserted(above_id)]
    );
}

#[test]
fn storing_a_cut_write_raises_no_alert_relays_nothing_of_it_and_leaves_the_clock() {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    // Une sœur de la retirée, du même auteur, arrivée avant la révocation.
    put(&mut engine, CAPTURED, 20, &[valid]);
    revoke(&mut engine);
    let far = 3_600_000 << 16;
    let (cut, cut_id) = write_at(CAPTURED, far, &[valid]);
    let (above, _) = write_at(HONEST, 900, &[cut_id]);
    receive(&mut engine, &above, HONEST);

    let output = receive(&mut engine, &cut, CAPTURED);

    assert!(
        !output
            .actions
            .iter()
            .any(|action| matches!(action, Action::Equivocation(_) | Action::Send { .. })),
        "{:?}",
        output.actions
    );
    let written = write(&mut engine);
    let held = engine
        .store()
        .get(&written)
        .expect("lecture")
        .expect("tenue");
    assert!(held.op().hlc() < Hlc::from_raw(BASE + far));
}

#[test]
fn more_than_eight_missing_parents_are_asked_for_eight_at_a_time() {
    let (mut engine, valid) = informed();
    open_link(&mut engine, FROM);
    // Trois retirées, chacune posée sur trois autres que le nœud n'a pas.
    let mut middle = Vec::new();
    for branch in 0..3 {
        let below: Vec<OpId> = (0..3)
            .map(|rank| write_at(CAPTURED, 100 + branch * 10 + rank, &[valid]).1)
            .collect();
        middle.push(write_at(CAPTURED, 200 + branch, &below));
    }
    let middle_ids: Vec<OpId> = middle.iter().map(|(_, id)| *id).collect();
    let (top, top_id) = write_at(CAPTURED, 300, &middle_ids);
    let (above, _) = write_at(HONEST, 900, &[top_id]);
    receive(&mut engine, &above, HONEST);
    receive(&mut engine, &top, CAPTURED);
    for (op, _) in &middle {
        receive(&mut engine, op, CAPTURED);
    }

    let again = receive(&mut engine, &top, CAPTURED);

    let asked = requested(&again);
    assert_eq!(asked.iter().map(Vec::len).collect::<Vec<_>>(), [8]);
}

#[test]
fn a_compressed_write_waiting_for_a_cut_parent_is_reopened_once_it_is_kept() {
    let (mut engine, valid) = informed();
    let (cut, cut_id) = write_at(CAPTURED, 100, &[valid]);
    let (above, above_id) = write_at(HONEST, 900, &[cut_id]);
    let unit = compress(&sealed(&above, HONEST)).expect("compressible");
    let frame = encode_compressed_frame(&unit, 400).expect("tient");
    let waiting = receive_frame(&mut engine, frame, FROM);
    assert!(
        matches!(
            waiting.ingestions.as_slice(),
            [Ingestion::AwaitingReferences { .. }]
        ),
        "{:?}",
        waiting.ingestions
    );

    let output = receive(&mut engine, &cut, CAPTURED);

    assert_eq!(
        output.ingestions,
        [Ingestion::KeptAside(cut_id), Ingestion::Inserted(above_id)]
    );
}

#[test]
fn an_unauthorized_write_costs_no_journal_read_without_a_revocation() {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let registry = registry_enrolling_with_expiry(&[key(CAPTURED)], BASE + 50);
    let mut engine = engine_with(store, registry, EngineConfig::default());
    let (op, _) = write_at(CAPTURED, 100, &[]);
    reads.reset();

    let output = receive(&mut engine, &op, CAPTURED);

    assert!(
        matches!(
            output.ingestions.as_slice(),
            [Ingestion::Refused(Refusal::Unauthorized { .. })]
        ),
        "{:?}",
        output.ingestions
    );
    assert_eq!(reads.totals(), (0, 0, 0));
}

/// L'auteur de `X`, révoqué pendant qu'elle attend, à partir de `horizon` ; rend `(V, W, X)` et
/// ce que produit l'arrivée de `W`.
fn child_author_revoked_at(horizon: u64) -> (TestEngine, [OpId; 3], Output) {
    let (mut engine, valid) = informed();
    let (cut, cut_id) = write_at(CAPTURED, 100, &[valid]);
    let (above, above_id) = write_at(HONEST, 900, &[cut_id]);
    receive(&mut engine, &above, HONEST);
    revoke_at(&mut engine, HONEST, horizon, 3_000);
    let output = receive(&mut engine, &cut, CAPTURED);
    (engine, [valid, cut_id, above_id], output)
}

#[test]
fn a_child_cut_while_it_waits_leaves_no_cut_write_in_the_journal() {
    let (engine, [valid, ..], output) = child_author_revoked_at(BASE + 500);

    assert!(
        matches!(
            output.ingestions.last(),
            Some(Ingestion::Refused(Refusal::Unauthorized { .. }))
        ),
        "{:?}",
        output.ingestions
    );
    assert_eq!(journal(&engine), vec![valid]);
}

#[test]
fn a_child_older_than_the_horizon_of_its_author_is_stored_with_its_cut_parent() {
    let (engine, ids, _) = child_author_revoked_at(BASE + 950);

    assert_eq!(journal(&engine), sorted(ids.to_vec()));
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % bound
    }

    fn index(&mut self, len: usize) -> usize {
        let bound = u64::try_from(len).expect("tient");
        usize::try_from(self.below(bound)).expect("tient")
    }
}

fn mutation(entity: &str, rng: &mut Rng) -> Mutation {
    let key = vec![b"ab"[rng.index(2)]];
    let element = vec![b"xyz"[rng.index(3)]];
    let removes = rng.below(3) == 0;
    match entity.rsplit('/').nth(1) {
        Some("set-track") if removes => Mutation::Remove(element),
        Some("set-track") => Mutation::Add(element),
        Some("map-track") if removes => Mutation::RemoveKey { key },
        Some("map-track") => Mutation::Put {
            key,
            value: element,
        },
        Some("mapset-track") if removes && rng.below(2) == 0 => Mutation::RemoveKey { key },
        Some("mapset-track") if removes => Mutation::DropFrom { key, element },
        Some("mapset-track") => Mutation::AddTo { key, element },
        _ => Mutation::Set(element),
    }
}

/// Une écriture d'une histoire : la clé capturée y écrit avant et après l'horizon.
struct Written {
    op: Operation,
    seed: [u8; 32],
    id: OpId,
    cut: bool,
}

fn history(entity: &str, rng: &mut Rng) -> Vec<Written> {
    let mut written: Vec<Written> = Vec::new();
    for rank in 0..24_u64 {
        let seed = [HONEST, CAPTURED, CAPTURED][rng.index(3)];
        let cut = seed == CAPTURED && rng.below(4) != 0;
        let offset = if cut { 100 + rank } else { 10 + rank };
        let mut parents: Vec<OpId> = Vec::new();
        for _ in 0..1 + rng.below(8) / 7 {
            let back = written.len().min(1 + rng.index(3));
            if let Some(parent) = written.get(written.len() - back) {
                if !parents.contains(&parent.id) {
                    parents.push(parent.id);
                }
            }
        }
        let payload = mutation(entity, rng).encode().expect("encodable");
        let op = Operation::new(
            name(entity),
            parents,
            Hlc::from_raw(BASE + offset),
            key(seed),
            Priority::Routine,
            payload,
        )
        .expect("écriture");
        let id = verified(&op, seed).id();
        written.push(Written { op, seed, id, cut });
    }
    written
}

/// La dernière valeur publiée par un nœud.
#[derive(Default)]
struct Value(Option<Vec<u8>>);

impl Value {
    fn take(&mut self, output: &Output) {
        for action in &output.actions {
            if let Action::Publish(update) = action {
                self.0 = Some(update.value.clone());
            }
        }
    }
}

/// Livre `at`, puis les parents retirés que le nœud n'a pas, de haut en bas, comme un voisin qui
/// répond à ses demandes. Rend le nombre de retirées gardées à part.
fn serve(engine: &mut TestEngine, written: &[Written], at: usize, value: &mut Value) -> usize {
    let by_id: BTreeMap<OpId, usize> = written
        .iter()
        .enumerate()
        .map(|(rank, write)| (write.id, rank))
        .collect();
    let mut kept = 0;
    let mut wanted = vec![at];
    let mut sent = Vec::new();
    while let Some(rank) = wanted.pop() {
        if sent.contains(&rank) {
            continue;
        }
        sent.push(rank);
        let write = &written[rank];
        let output = receive(engine, &write.op, write.seed);
        value.take(&output);
        kept += output
            .ingestions
            .iter()
            .filter(|ingestion| matches!(ingestion, Ingestion::KeptAside(_)))
            .count();
        for parent in write.op.parents() {
            let held = engine.store().get(parent).expect("lecture").is_some();
            let parent = by_id[parent];
            if !held && written[parent].cut {
                wanted.push(parent);
            }
        }
    }
    kept
}

/// Histoires au hasard : après chaque écriture livrée, la valeur publiée est celle d'un nœud qui
/// reconstruit l'entité depuis le même journal. Rend les retirées gardées à part.
fn published_values_match_a_rebuild(entity: &str) -> usize {
    let mut kept = 0;
    for seed in 1..=150_u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let written = history(entity, &mut rng);
        let mut engine = node();
        let mut value = Value::default();
        // Une partie arrive avant la révocation, retirées comprises.
        let known = rng.index(written.len());
        for write in &written[..known] {
            value.take(&receive(&mut engine, &write.op, write.seed));
        }
        value.take(&revoke(&mut engine));
        for at in known..written.len() {
            if written[at].cut {
                continue;
            }
            kept += serve(&mut engine, &written, at, &mut value);
            let mut rebuilt = Value::default();
            rebuilt.take(&tick(&mut restarted(engine.store())));
            assert_eq!(value.0, rebuilt.0, "{entity}, graine {seed}, écriture {at}");
        }
    }
    kept
}

#[test]
fn a_register_stored_with_cut_parents_publishes_what_a_rebuild_gives() {
    assert!(published_values_match_a_rebuild(ENTITY) > 100);
}

#[test]
fn a_set_stored_with_cut_parents_publishes_what_a_rebuild_gives() {
    assert!(published_values_match_a_rebuild("/t1/c42/state/set-track/7f3a") > 100);
}

#[test]
fn a_map_stored_with_cut_parents_publishes_what_a_rebuild_gives() {
    assert!(published_values_match_a_rebuild("/t1/c42/state/map-track/7f3a") > 100);
}

#[test]
fn a_map_of_sets_stored_with_cut_parents_publishes_what_a_rebuild_gives() {
    assert!(published_values_match_a_rebuild("/t1/c42/state/mapset-track/7f3a") > 100);
}
