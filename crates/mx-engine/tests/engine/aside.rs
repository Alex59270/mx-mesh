//! Réception d'une écriture retirée qu'une écriture en attente cite : gardée à part, puis rangée
//! avec elle.

use std::collections::BTreeMap;

use mx_core::{Hlc, OpId, Operation, Priority};
use mx_crdt::Mutation;
use mx_engine::{Action, Ingestion, Output};
use mx_ports::Store;

use crate::cut_parents::{
    key, node, put, receive, restarted, revoke, sorted, tick, TestEngine, BASE, CAPTURED, ENTITY,
    HONEST,
};
use crate::support::{name, set, state_at, verified};

/// Une écriture `state` de `seed` datée `BASE + offset`, et son identifiant.
fn write_at(seed: [u8; 32], offset: u64, parents: &[OpId]) -> (Operation, OpId) {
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
fn a_cut_parent_is_ranged_with_the_waiting_write_that_cites_it() {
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
        sorted(
            engine
                .store()
                .entity_ops(&crate::support::name(ENTITY))
                .expect("lecture")
        ),
        sorted(vec![valid, cut_id, above_id])
    );
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % bound
    }
}

fn mutation(entity: &str, rng: &mut Rng) -> Mutation {
    let key = vec![b'a' + rng.below(2) as u8];
    let element = vec![b'x' + rng.below(3) as u8];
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
        let seed = [HONEST, CAPTURED, CAPTURED][rng.below(3) as usize];
        let cut = seed == CAPTURED && rng.below(4) != 0;
        let offset = if cut { 100 + rank } else { 10 + rank };
        let mut parents: Vec<OpId> = Vec::new();
        for _ in 0..1 + rng.below(8) / 7 {
            let back = written.len().min(1 + rng.below(3) as usize);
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
        let known = rng.below(written.len() as u64) as usize;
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
fn a_register_ranged_with_cut_parents_publishes_what_a_rebuild_gives() {
    assert!(published_values_match_a_rebuild(ENTITY) > 100);
}

#[test]
fn a_set_ranged_with_cut_parents_publishes_what_a_rebuild_gives() {
    assert!(published_values_match_a_rebuild("/t1/c42/state/set-track/7f3a") > 100);
}

#[test]
fn a_map_ranged_with_cut_parents_publishes_what_a_rebuild_gives() {
    assert!(published_values_match_a_rebuild("/t1/c42/state/map-track/7f3a") > 100);
}

#[test]
fn a_map_of_sets_ranged_with_cut_parents_publishes_what_a_rebuild_gives() {
    assert!(published_values_match_a_rebuild("/t1/c42/state/mapset-track/7f3a") > 100);
}
