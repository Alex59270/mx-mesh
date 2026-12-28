//! Coût et résultat de l'intégration après une coupure où les deux côtés ont écrit la même
//! entité.

use mx_core::OpId;
use mx_crdt::{EntityState, Mutation};

use crate::support::{author, entry, name, CountingDag, MemDag, MAP, MAPSET, SET, STATE};

const COMMON: u16 = 40;
const PER_SIDE: u16 = 8;

fn op(index: u16) -> OpId {
    let [high, low] = index.to_be_bytes();
    let mut raw = [0; 32];
    raw[0] = high;
    raw[1] = low;
    OpId(raw)
}

/// Histoire commune en chaîne, puis deux chaînes concurrentes qui partent de son bout. Le côté A
/// est intégré avant le côté B ; rend les lectures faites par chaque opération du côté B.
fn reads_of_the_other_side(entity: &str, mutation: impl Fn(u16) -> Mutation) -> Vec<usize> {
    let mut dag = MemDag::new();
    let mut chain = Vec::new();
    for index in 0..COMMON + 2 * PER_SIDE {
        let parents = if index == 0 {
            Vec::new()
        } else if index == COMMON + PER_SIDE {
            vec![op(COMMON - 1)]
        } else {
            vec![op(index - 1)]
        };
        dag.record(op(index), &parents);
        chain.push((parents, mutation(index).encode().expect("encodable")));
    }
    let dag = CountingDag::new(dag);
    let mut state = EntityState::new(&name(entity)).expect("classe");
    let mut reads = Vec::new();
    for (index, (parents, payload)) in (0_u16..).zip(&chain) {
        let before = dag.calls();
        state
            .apply(
                &entry(op(index), parents, u64::from(index), author(1), payload),
                &dag,
            )
            .expect("apply");
        if index >= COMMON + PER_SIDE {
            reads.push(dag.calls() - before);
        }
    }
    reads
}

/// La première opération reçue redescend l'histoire à la recherche de l'écriture de l'autre côté ;
/// les suivantes citent une opération déjà tenue et ne lisent plus rien.
fn assert_only_the_first_reads(reads: &[usize]) {
    assert!(reads[0] > 0, "la première redescend l'histoire : {reads:?}");
    assert!(
        reads[1..].iter().all(|&read| read == 0),
        "lectures par opération reçue : {reads:?}"
    );
}

fn element() -> Vec<u8> {
    b"x".to_vec()
}

#[test]
fn a_register_stops_reading_at_the_heads_it_holds() {
    let reads =
        reads_of_the_other_side(STATE, |index| Mutation::Set(index.to_be_bytes().to_vec()));
    assert_only_the_first_reads(&reads);
}

#[test]
fn a_set_stops_reading_at_the_adds_it_holds() {
    let reads = reads_of_the_other_side(SET, |_| Mutation::Add(element()));
    assert_only_the_first_reads(&reads);
}

#[test]
fn a_set_stops_reading_at_the_removes_it_holds() {
    let reads = reads_of_the_other_side(SET, |_| Mutation::Remove(element()));
    assert_only_the_first_reads(&reads);
}

#[test]
fn a_map_stops_reading_at_the_puts_it_holds() {
    let reads = reads_of_the_other_side(MAP, |_| Mutation::Put {
        key: element(),
        value: element(),
    });
    assert_only_the_first_reads(&reads);
}

#[test]
fn a_map_stops_reading_at_the_key_removals_it_holds() {
    let reads = reads_of_the_other_side(MAP, |_| Mutation::RemoveKey { key: element() });
    assert_only_the_first_reads(&reads);
}

#[test]
fn a_mapset_stops_reading_at_the_adds_and_drops_it_holds() {
    let added = reads_of_the_other_side(MAPSET, |_| Mutation::AddTo {
        key: element(),
        element: element(),
    });
    assert_only_the_first_reads(&added);
    let dropped = reads_of_the_other_side(MAPSET, |_| Mutation::DropFrom {
        key: element(),
        element: element(),
    });
    assert_only_the_first_reads(&dropped);
}

#[test]
fn a_child_applied_before_its_parent_leaves_the_parent_held_without_an_error() {
    let (parent, child, grandchild) = (op(1), op(2), op(3));
    let mut dag = MemDag::new();
    dag.record(parent, &[]);
    dag.record(child, &[parent]);
    dag.record(grandchild, &[child]);
    let set = |value: u8| Mutation::Set(vec![value]).encode().expect("encodable");

    let mut state = EntityState::new(&name(STATE)).expect("classe");
    for (id, parents, hlc, value) in [
        (child, vec![parent], 2, 2),
        (parent, vec![], 9, 1),
        (grandchild, vec![child], 3, 3),
    ] {
        state
            .apply(&entry(id, &parents, hlc, author(1), &set(value)), &dag)
            .expect("aucune erreur hors contrat");
    }

    assert_eq!(state.snapshot().map(|s| s.value), Some(vec![1]));
}
