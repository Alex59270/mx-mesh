use std::cell::Cell;
use std::convert::Infallible;

use mx_core::OpId;
use mx_crdt::{Causality, EntityState, Entry, Mutation, StateError};

use crate::support::{author, entry, id, name, MemDag, MAP, MAPSET, SET, STATE};

struct CountingDag {
    inner: MemDag,
    calls: Cell<usize>,
}

impl CountingDag {
    fn new(inner: MemDag) -> Self {
        Self {
            inner,
            calls: Cell::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.get()
    }
}

impl Causality for CountingDag {
    type Error = Infallible;

    fn parents(&self, id: &OpId) -> Result<Option<Vec<OpId>>, Infallible> {
        self.calls.set(self.calls.get() + 1);
        self.inner.parents(id)
    }
}

struct FailingDag;

impl Causality for FailingDag {
    type Error = &'static str;

    fn parents(&self, _id: &OpId) -> Result<Option<Vec<OpId>>, Self::Error> {
        Err("boom")
    }
}

const CHAIN_LEN: usize = 32;

#[test]
fn register_rebuild_prunes_in_linear_dag_reads() {
    let mut dag = MemDag::new();
    let mut payloads = Vec::with_capacity(CHAIN_LEN);
    let mut parent_vecs = Vec::with_capacity(CHAIN_LEN);
    for i in 0..CHAIN_LEN {
        let op = u8::try_from(i + 1).expect("u8");
        let parents = if i == 0 {
            Vec::new()
        } else {
            vec![id(u8::try_from(i).expect("u8"))]
        };
        dag.record(id(op), &parents);
        parent_vecs.push(parents);
        payloads.push(Mutation::Set(vec![op]).encode().expect("encodable"));
    }

    let entries = (0..CHAIN_LEN).map(|i| {
        let op = u8::try_from(i + 1).expect("u8");
        entry(
            id(op),
            &parent_vecs[i],
            u64::try_from(i + 1).expect("u64"),
            author(1),
            &payloads[i],
        )
    });

    let counting = CountingDag::new(dag);
    let rebuilt = EntityState::rebuild(&name(STATE), entries, &counting).expect("rebuild");
    assert_eq!(
        rebuilt.snapshot().map(|s| s.value),
        Some(vec![u8::try_from(CHAIN_LEN).expect("u8")])
    );
    assert!(
        counting.calls() <= CHAIN_LEN,
        "Register::prune doit rester O(M) (<= {CHAIN_LEN} lectures), obtenu {}",
        counting.calls()
    );
}

#[test]
fn orset_rebuild_prunes_in_linear_dag_reads() {
    let mut dag = MemDag::new();
    let mut payloads = Vec::with_capacity(CHAIN_LEN);
    let mut parent_vecs = Vec::with_capacity(CHAIN_LEN);
    for i in 0..CHAIN_LEN {
        let op = u8::try_from(i + 1).expect("u8");
        let parents = if i == 0 {
            Vec::new()
        } else {
            vec![id(u8::try_from(i).expect("u8"))]
        };
        dag.record(id(op), &parents);
        parent_vecs.push(parents);
        let mutation = if i % 2 == 0 {
            Mutation::Add(b"x".to_vec())
        } else {
            Mutation::Remove(b"x".to_vec())
        };
        payloads.push(mutation.encode().expect("encodable"));
    }

    let mut incremental = EntityState::new(&name(SET)).expect("set");
    for i in 0..CHAIN_LEN {
        let op = u8::try_from(i + 1).expect("u8");
        incremental
            .apply(
                &entry(
                    id(op),
                    &parent_vecs[i],
                    u64::try_from(i + 1).expect("u64"),
                    author(1),
                    &payloads[i],
                ),
                &dag,
            )
            .expect("apply");
    }

    let entries = (0..CHAIN_LEN).map(|i| {
        let op = u8::try_from(i + 1).expect("u8");
        entry(
            id(op),
            &parent_vecs[i],
            u64::try_from(i + 1).expect("u64"),
            author(1),
            &payloads[i],
        )
    });

    let counting = CountingDag::new(dag);
    let rebuilt = EntityState::rebuild(&name(SET), entries, &counting).expect("rebuild");
    assert_eq!(rebuilt, incremental);
    assert!(
        counting.calls() <= 2 * CHAIN_LEN,
        "OrSet::prune doit rester O(M) (<= {} lectures), obtenu {}",
        2 * CHAIN_LEN,
        counting.calls()
    );
}

#[test]
fn ormap_register_rebuild_prunes_in_linear_dag_reads() {
    let mut dag = MemDag::new();
    let mut payloads = Vec::with_capacity(CHAIN_LEN);
    let mut parent_vecs = Vec::with_capacity(CHAIN_LEN);
    for i in 0..CHAIN_LEN {
        let op = u8::try_from(i + 1).expect("u8");
        let parents = if i == 0 {
            Vec::new()
        } else {
            vec![id(u8::try_from(i).expect("u8"))]
        };
        dag.record(id(op), &parents);
        parent_vecs.push(parents);
        let mutation = if i % 3 == 2 {
            Mutation::RemoveKey { key: b"k".to_vec() }
        } else {
            Mutation::Put {
                key: b"k".to_vec(),
                value: vec![op],
            }
        };
        payloads.push(mutation.encode().expect("encodable"));
    }

    let mut incremental = EntityState::new(&name(MAP)).expect("map");
    for i in 0..CHAIN_LEN {
        let op = u8::try_from(i + 1).expect("u8");
        incremental
            .apply(
                &entry(
                    id(op),
                    &parent_vecs[i],
                    u64::try_from(i + 1).expect("u64"),
                    author(1),
                    &payloads[i],
                ),
                &dag,
            )
            .expect("apply");
    }

    let entries = (0..CHAIN_LEN).map(|i| {
        let op = u8::try_from(i + 1).expect("u8");
        entry(
            id(op),
            &parent_vecs[i],
            u64::try_from(i + 1).expect("u64"),
            author(1),
            &payloads[i],
        )
    });

    let counting = CountingDag::new(dag);
    let rebuilt = EntityState::rebuild(&name(MAP), entries, &counting).expect("rebuild");
    assert_eq!(rebuilt, incremental);
    assert!(
        counting.calls() <= 2 * CHAIN_LEN,
        "OrMap(Register)::prune doit rester O(M) (<= {} lectures), obtenu {}",
        2 * CHAIN_LEN,
        counting.calls()
    );
}

#[test]
fn ormap_set_rebuild_prunes_in_linear_dag_reads() {
    let mut dag = MemDag::new();
    let mut payloads = Vec::with_capacity(CHAIN_LEN);
    let mut parent_vecs = Vec::with_capacity(CHAIN_LEN);
    for i in 0..CHAIN_LEN {
        let op = u8::try_from(i + 1).expect("u8");
        let parents = if i == 0 {
            Vec::new()
        } else {
            vec![id(u8::try_from(i).expect("u8"))]
        };
        dag.record(id(op), &parents);
        parent_vecs.push(parents);
        let mutation = match i % 4 {
            0 => Mutation::AddTo {
                key: b"k".to_vec(),
                element: b"e".to_vec(),
            },
            1 => Mutation::DropFrom {
                key: b"k".to_vec(),
                element: b"e".to_vec(),
            },
            2 => Mutation::AddTo {
                key: b"k".to_vec(),
                element: b"f".to_vec(),
            },
            _ => Mutation::RemoveKey { key: b"k".to_vec() },
        };
        payloads.push(mutation.encode().expect("encodable"));
    }

    let mut incremental = EntityState::new(&name(MAPSET)).expect("mapset");
    for i in 0..CHAIN_LEN {
        let op = u8::try_from(i + 1).expect("u8");
        incremental
            .apply(
                &entry(
                    id(op),
                    &parent_vecs[i],
                    u64::try_from(i + 1).expect("u64"),
                    author(1),
                    &payloads[i],
                ),
                &dag,
            )
            .expect("apply");
    }

    let entries = (0..CHAIN_LEN).map(|i| {
        let op = u8::try_from(i + 1).expect("u8");
        entry(
            id(op),
            &parent_vecs[i],
            u64::try_from(i + 1).expect("u64"),
            author(1),
            &payloads[i],
        )
    });

    let counting = CountingDag::new(dag);
    let rebuilt = EntityState::rebuild(&name(MAPSET), entries, &counting).expect("rebuild");
    assert_eq!(rebuilt, incremental);
    assert!(
        counting.calls() <= 4 * CHAIN_LEN,
        "OrMap(Set)::prune doit rester O(M) (<= {} lectures), obtenu {}",
        4 * CHAIN_LEN,
        counting.calls()
    );
}

#[test]
fn prune_handles_empty_single_diamond_and_causality_error() {
    let dag = MemDag::new();
    for entity in [STATE, SET, MAP, MAPSET] {
        let empty = EntityState::rebuild(&name(entity), std::iter::empty::<Entry<'_>>(), &dag)
            .expect("empty");
        assert_eq!(empty.snapshot(), None);
    }

    // Diamant : 1 <- {2, 3} <- 4
    let mut diamond = MemDag::new();
    let p1: Vec<OpId> = vec![];
    let p2 = vec![id(1)];
    let p3 = vec![id(1)];
    let p4 = vec![id(2), id(3)];
    diamond.record(id(1), &p1);
    diamond.record(id(2), &p2);
    diamond.record(id(3), &p3);
    diamond.record(id(4), &p4);

    let sets: Vec<Vec<u8>> = (1_u8..=4)
        .map(|v| Mutation::Set(vec![v]).encode().expect("encodable"))
        .collect();
    let entries = [
        entry(id(1), &p1, 10, author(1), &sets[0]),
        entry(id(2), &p2, 20, author(1), &sets[1]),
        entry(id(3), &p3, 30, author(2), &sets[2]),
        entry(id(4), &p4, 5, author(1), &sets[3]),
    ];
    let counting = CountingDag::new(diamond);
    let rebuilt = EntityState::rebuild(&name(STATE), entries, &counting).expect("diamond");
    assert_eq!(rebuilt.snapshot().map(|s| s.value), Some(vec![4]));
    assert_eq!(counting.calls(), 4);

    // Erreur de causalité propagée par prune.
    let err = EntityState::rebuild(
        &name(STATE),
        [entry(id(1), &[], 1, author(1), &sets[0])],
        &FailingDag,
    );
    assert!(matches!(err, Err(StateError::Causality("boom"))));

    // Un retrait seul n'efface rien : le journal illisible n'est pas lu.
    let remove = Mutation::Remove(b"x".to_vec()).encode().expect("encodable");
    let lone = EntityState::rebuild(
        &name(SET),
        [entry(id(1), &[], 1, author(1), &remove)],
        &FailingDag,
    )
    .expect("aucune lecture");
    let mut merged = lone.clone();
    merged.merge(&lone, &FailingDag).expect("aucune lecture");
    assert_eq!(merged, lone);
}

#[test]
fn orset_distinct_elements_prunes_without_quadratic_dag_reads() {
    let mut dag = MemDag::new();
    let mut payloads = Vec::with_capacity(CHAIN_LEN);
    let mut parent_vecs = Vec::with_capacity(CHAIN_LEN);
    for i in 0..CHAIN_LEN {
        let op = u8::try_from(i + 1).expect("u8");
        let parents = if i == 0 {
            Vec::new()
        } else {
            vec![id(u8::try_from(i).expect("u8"))]
        };
        dag.record(id(op), &parents);
        parent_vecs.push(parents);
        payloads.push(Mutation::Add(vec![op]).encode().expect("encodable"));
    }

    let entries = (0..CHAIN_LEN).map(|i| {
        let op = u8::try_from(i + 1).expect("u8");
        entry(
            id(op),
            &parent_vecs[i],
            u64::try_from(i + 1).expect("u64"),
            author(1),
            &payloads[i],
        )
    });

    let counting = CountingDag::new(dag);
    let rebuilt = EntityState::rebuild(&name(SET), entries, &counting).expect("rebuild");
    assert!(rebuilt.snapshot().is_some());
    assert_eq!(
        counting.calls(),
        0,
        "M éléments distincts sans retrait ne doivent lire aucun parent"
    );
}

#[test]
fn ormap_register_distinct_keys_prunes_without_quadratic_dag_reads() {
    let mut dag = MemDag::new();
    let mut payloads = Vec::with_capacity(CHAIN_LEN);
    let mut parent_vecs = Vec::with_capacity(CHAIN_LEN);
    for i in 0..CHAIN_LEN {
        let op = u8::try_from(i + 1).expect("u8");
        let parents = if i == 0 {
            Vec::new()
        } else {
            vec![id(u8::try_from(i).expect("u8"))]
        };
        dag.record(id(op), &parents);
        parent_vecs.push(parents);
        payloads.push(
            Mutation::Put {
                key: vec![op],
                value: vec![op],
            }
            .encode()
            .expect("encodable"),
        );
    }

    let entries = (0..CHAIN_LEN).map(|i| {
        let op = u8::try_from(i + 1).expect("u8");
        entry(
            id(op),
            &parent_vecs[i],
            u64::try_from(i + 1).expect("u64"),
            author(1),
            &payloads[i],
        )
    });

    let counting = CountingDag::new(dag);
    let rebuilt = EntityState::rebuild(&name(MAP), entries, &counting).expect("rebuild");
    assert!(rebuilt.snapshot().is_some());
    assert_eq!(
        counting.calls(),
        0,
        "M clés distinctes sans retrait ne doivent lire aucun parent"
    );
}

#[test]
fn ormap_set_distinct_keys_prunes_without_quadratic_dag_reads() {
    let mut dag = MemDag::new();
    let mut payloads = Vec::with_capacity(CHAIN_LEN);
    let mut parent_vecs = Vec::with_capacity(CHAIN_LEN);
    for i in 0..CHAIN_LEN {
        let op = u8::try_from(i + 1).expect("u8");
        let parents = if i == 0 {
            Vec::new()
        } else {
            vec![id(u8::try_from(i).expect("u8"))]
        };
        dag.record(id(op), &parents);
        parent_vecs.push(parents);
        payloads.push(
            Mutation::AddTo {
                key: vec![op],
                element: vec![op],
            }
            .encode()
            .expect("encodable"),
        );
    }

    let entries = (0..CHAIN_LEN).map(|i| {
        let op = u8::try_from(i + 1).expect("u8");
        entry(
            id(op),
            &parent_vecs[i],
            u64::try_from(i + 1).expect("u64"),
            author(1),
            &payloads[i],
        )
    });

    let counting = CountingDag::new(dag);
    let rebuilt = EntityState::rebuild(&name(MAPSET), entries, &counting).expect("rebuild");
    assert!(rebuilt.snapshot().is_some());
    assert_eq!(
        counting.calls(),
        0,
        "M clés/éléments distincts sans retrait ne doivent lire aucun parent"
    );
}

/// Reconstruit `entity` depuis une chaîne où chaque opération cite la précédente.
fn rebuild_chain(entity: &str, mutations: &[Mutation]) -> (EntityState, usize) {
    let mut dag = MemDag::new();
    let ops: Vec<(OpId, Vec<OpId>, Vec<u8>)> = mutations
        .iter()
        .zip(1_u8..)
        .map(|(mutation, op)| {
            let parents = if op == 1 {
                Vec::new()
            } else {
                vec![id(op - 1)]
            };
            dag.record(id(op), &parents);
            (id(op), parents, mutation.encode().expect("encodable"))
        })
        .collect();
    let entries = ops
        .iter()
        .zip(1_u64..)
        .map(|((op, parents, payload), hlc)| entry(*op, parents, hlc, author(1), payload));
    let counting = CountingDag::new(dag);
    let rebuilt = EntityState::rebuild(&name(entity), entries, &counting).expect("rebuild");
    (rebuilt, counting.calls())
}

fn put(key: &[u8]) -> Mutation {
    Mutation::Put {
        key: key.to_vec(),
        value: b"v".to_vec(),
    }
}

fn remove_key(key: &[u8]) -> Mutation {
    Mutation::RemoveKey { key: key.to_vec() }
}

fn add_to(key: &[u8], element: &[u8]) -> Mutation {
    Mutation::AddTo {
        key: key.to_vec(),
        element: element.to_vec(),
    }
}

fn drop_from(key: &[u8], element: &[u8]) -> Mutation {
    Mutation::DropFrom {
        key: key.to_vec(),
        element: element.to_vec(),
    }
}

#[test]
fn a_lone_remove_reads_no_parent() {
    // Une écriture d'abord sur autre chose : le retrait a un ancêtre à parcourir.
    let cases = [
        (
            SET,
            vec![
                Mutation::Add(b"y".to_vec()),
                Mutation::Remove(b"x".to_vec()),
            ],
        ),
        (MAP, vec![put(b"j"), remove_key(b"k")]),
        (MAPSET, vec![add_to(b"j", b"e"), drop_from(b"k", b"e")]),
        (MAPSET, vec![add_to(b"j", b"e"), remove_key(b"k")]),
        (MAPSET, vec![drop_from(b"k", b"e"), remove_key(b"k")]),
    ];
    for (entity, mutations) in cases {
        assert_eq!(rebuild_chain(entity, &mutations).1, 0, "{mutations:?}");
    }
}

#[test]
fn of_two_chained_removes_only_the_last_one_is_retained() {
    let remove = || Mutation::Remove(b"x".to_vec());
    for (entity, mutations, retained) in [
        (SET, [remove(), remove()], 1 + 40),
        (MAP, [remove_key(b"k"), remove_key(b"k")], 1 + 40),
        (
            MAPSET,
            [drop_from(b"k", b"e"), drop_from(b"k", b"e")],
            1 + 1 + 40,
        ),
        (MAPSET, [remove_key(b"k"), remove_key(b"k")], 1 + 40),
    ] {
        let (state, _) = rebuild_chain(entity, &mutations);
        assert_eq!(state.retained_bytes(), retained, "{mutations:?}");
    }
}

#[test]
fn a_removed_key_has_its_ancestors_read_once_whatever_the_number_of_its_elements() {
    let ops = [
        add_to(b"k", b"e"),
        add_to(b"k", b"f"),
        add_to(b"k", b"g"),
        remove_key(b"k"),
    ];
    let (state, calls) = rebuild_chain(MAPSET, &ops);
    assert_eq!(calls, ops.len());
    assert_eq!(state.retained_bytes(), 1 + 32 + 8);
}
