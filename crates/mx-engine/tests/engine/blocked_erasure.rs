//! Une écriture bloquée n'accuse personne et ne résiste pas à une suppression.

use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{Hlc, OpId, Operation, Priority, Value};
use mx_crdt::Mutation;
use mx_engine::{Action, EngineConfig, Event, Output};
use mx_ports::{LocalWrite, Store};

use crate::cut_parents::{
    blocked, engine_on, inserted, key, node, receive, restarted, revoke, tick, TestEngine, BASE,
    CAPTURED, HONEST, HORIZON, NODE_SEED, NOW,
};
use crate::cut_parents_retained::{base_registry, engine_with, OTHER_ADMIN};
use crate::support::{
    host, name, registry_enrolling, revocation_op, revocation_op_by, verified, CountingStore,
    ADMIN_SEED,
};

const SET: &str = "/t1/c42/state/set-track/7f3a";
const MAP: &str = "/t1/c42/state/map-track/7f3a";
const MAP_SET: &str = "/t1/c42/state/mapset-track/7f3a";
const REGISTER: &str = "/t1/c42/state/track/7f3a";

fn add(element: &str) -> Mutation {
    Mutation::Add(element.into())
}

fn remove(element: &str) -> Mutation {
    Mutation::Remove(element.into())
}

fn op(
    entity: &str,
    seed: [u8; 32],
    offset: u64,
    parents: &[OpId],
    mutation: &Mutation,
) -> Operation {
    Operation::new(
        name(entity),
        parents.to_vec(),
        Hlc::from_raw(BASE + offset),
        key(seed),
        Priority::Routine,
        mutation.encode().expect("encodable"),
    )
    .expect("state d'au plus 3 parents")
}

/// Ce que l'hôte a vu : la dernière valeur publiée de l'entité, les écritures annoncées bloquées
/// et les alertes de contradiction.
#[derive(Debug, Default)]
struct Seen {
    value: Option<Vec<u8>>,
    blocked: Vec<OpId>,
    alerts: usize,
}

impl Seen {
    fn take(&mut self, output: &Output) {
        for action in &output.actions {
            match action {
                Action::Publish(update) => self.value = Some(update.value.clone()),
                Action::Equivocation(_) => self.alerts += 1,
                _ => {}
            }
        }
        self.blocked.extend(blocked(&output.actions));
    }

    fn put<S: Store>(
        &mut self,
        engine: &mut TestEngine<S>,
        op: &Operation,
        seed: [u8; 32],
    ) -> OpId {
        let output = receive(engine, op, seed);
        self.take(&output);
        op_id(op, seed)
    }

    fn revoke<S: Store>(&mut self, engine: &mut TestEngine<S>) {
        let output = receive(engine, &revocation(), ADMIN_SEED);
        self.take(&output);
    }
}

/// La révocation de [`CAPTURED`].
fn revocation() -> Operation {
    revocation_op(&key(CAPTURED), HORIZON, 2_000, Vec::new())
}

fn op_id(op: &Operation, seed: [u8; 32]) -> OpId {
    verified(op, seed).id()
}

fn elements(elements: &[&str]) -> Option<Vec<u8>> {
    let items = elements
        .iter()
        .map(|element| Value::Bytes(element.as_bytes().to_vec()))
        .collect();
    Some(Value::Array(items).encode().expect("encodable"))
}

/// Valeur d'un dictionnaire : `(clé, valeur ou éléments)`.
fn map(entries: Vec<(&str, Value)>) -> Option<Vec<u8>> {
    let items = entries
        .into_iter()
        .map(|(name, held)| Value::Array(vec![Value::Bytes(name.into()), held]))
        .collect();
    Some(Value::Array(items).encode().expect("encodable"))
}

fn bytes(text: &str) -> Value {
    Value::Bytes(text.as_bytes().to_vec())
}

/// `V`, une écriture valide de `kept`, et `len` écritures de la clé capturée dessus.
struct Pile {
    valid: Operation,
    cut: Vec<Operation>,
}

impl Pile {
    fn new(entity: &str, kept: &Mutation, filler: &Mutation, len: u64) -> Self {
        let valid = op(entity, HONEST, 10, &[], kept);
        let mut top = op_id(&valid, HONEST);
        let cut = (0..len)
            .map(|rank| {
                let cut = op(entity, CAPTURED, 100 + rank, &[top], filler);
                top = op_id(&cut, CAPTURED);
                cut
            })
            .collect();
        Self { valid, cut }
    }

    fn set(len: u64) -> Self {
        Self::new(SET, &add("k"), &add("p"), len)
    }

    fn valid_id(&self) -> OpId {
        op_id(&self.valid, HONEST)
    }

    fn top(&self) -> OpId {
        self.cut
            .last()
            .map_or_else(|| self.valid_id(), |cut| op_id(cut, CAPTURED))
    }

    fn deliver<S: Store>(&self, seen: &mut Seen, engine: &mut TestEngine<S>) {
        seen.put(engine, &self.valid, HONEST);
        for cut in &self.cut {
            seen.put(engine, cut, CAPTURED);
        }
    }
}

/// La pile, puis `X` posée dessus, puis la suppression `R` posée sur `V`, concurrente de `X`, puis
/// la révocation ; rend la valeur publiée.
fn value_after(pile: &Pile, x: &Operation, r: &Operation) -> Option<Vec<u8>> {
    let mut engine = node();
    let mut seen = Seen::default();
    pile.deliver(&mut seen, &mut engine);
    seen.put(&mut engine, x, HONEST);
    seen.put(&mut engine, r, HONEST);
    seen.revoke(&mut engine);
    seen.value
}

/// `X` ajoute `e` à la date 900 au-dessus de `cut` écritures retirées ; `R` le supprime à la date
/// `removed_at`.
fn set_value_after(cut: u64, removed_at: u64) -> Option<Vec<u8>> {
    let pile = Pile::set(cut);
    let x = op(SET, HONEST, 900, &[pile.top()], &add("e"));
    let r = op(SET, HONEST, removed_at, &[pile.valid_id()], &remove("e"));
    value_after(&pile, &x, &r)
}

#[test]
fn a_removal_dated_just_after_a_blocked_add_erases_it() {
    assert_eq!(set_value_after(13, 901), elements(&["k"]));
}

#[test]
fn a_removal_of_the_same_date_leaves_a_blocked_add() {
    assert_eq!(set_value_after(13, 900), elements(&["e", "k"]));
}

#[test]
fn a_removal_dated_just_before_a_blocked_add_leaves_it() {
    assert_eq!(set_value_after(13, 899), elements(&["e", "k"]));
}

#[test]
fn a_later_removal_leaves_a_concurrent_add_that_is_not_blocked() {
    assert_eq!(set_value_after(12, 901), elements(&["e", "k"]));
}

#[test]
fn a_later_removal_of_another_element_leaves_a_blocked_add() {
    let pile = Pile::set(13);
    let x = op(SET, HONEST, 900, &[pile.top()], &add("e"));
    let r = op(SET, HONEST, 901, &[pile.valid_id()], &remove("k"));

    assert_eq!(value_after(&pile, &x, &r), elements(&["e"]));
}

#[test]
fn a_blocked_removal_erases_no_blocked_add() {
    let pile = Pile::set(13);
    let x = op(SET, HONEST, 900, &[pile.top()], &add("e"));
    let r = op(SET, HONEST, 901, &[pile.top()], &remove("e"));

    assert_eq!(value_after(&pile, &x, &r), elements(&["e", "k"]));
}

#[test]
fn a_cut_removal_erases_no_blocked_add() {
    let pile = Pile::set(13);
    let x = op(SET, HONEST, 900, &[pile.top()], &add("e"));
    let r = op(SET, CAPTURED, 901, &[pile.valid_id()], &remove("e"));
    let mut engine = node();
    let mut seen = Seen::default();
    pile.deliver(&mut seen, &mut engine);
    seen.put(&mut engine, &x, HONEST);
    seen.put(&mut engine, &r, CAPTURED);

    seen.revoke(&mut engine);

    assert_eq!(seen.value, elements(&["e", "k"]));
}

#[test]
fn an_add_that_is_not_blocked_stays_under_an_erased_blocked_add_of_the_same_element() {
    let pile = Pile::set(13);
    let under = op(SET, HONEST, 500, &[pile.valid_id()], &add("e"));
    let x = op(
        SET,
        HONEST,
        900,
        &[pile.top(), op_id(&under, HONEST)],
        &add("e"),
    );
    let r = op(SET, HONEST, 901, &[pile.valid_id()], &remove("e"));
    let mut engine = node();
    let mut seen = Seen::default();
    pile.deliver(&mut seen, &mut engine);
    seen.put(&mut engine, &under, HONEST);
    seen.put(&mut engine, &x, HONEST);
    seen.put(&mut engine, &r, HONEST);

    seen.revoke(&mut engine);

    assert_eq!(seen.value, elements(&["e", "k"]));
}

#[test]
fn a_later_key_removal_erases_a_blocked_put() {
    let put = |name: &str| Mutation::Put {
        key: name.into(),
        value: b"v".to_vec(),
    };
    let pile = Pile::new(MAP, &put("k"), &put("p"), 13);
    let x = op(MAP, HONEST, 900, &[pile.top()], &put("e"));
    let gone = Mutation::RemoveKey { key: "e".into() };
    let r = op(MAP, HONEST, 901, &[pile.valid_id()], &gone);

    assert_eq!(value_after(&pile, &x, &r), map(vec![("k", bytes("v"))]));
}

/// Ce qui reste d'un dictionnaire d'ensembles après qu'`R`, à la date 901, a suivi le schéma de
/// [`value_after`] contre un ajout bloqué de `e` sous la clé `c`.
fn map_set_value_after(removal: &Mutation) -> Option<Vec<u8>> {
    let add_to = |element: &str| Mutation::AddTo {
        key: b"c".to_vec(),
        element: element.into(),
    };
    let pile = Pile::new(MAP_SET, &add_to("k"), &add_to("p"), 13);
    let x = op(MAP_SET, HONEST, 900, &[pile.top()], &add_to("e"));
    let r = op(MAP_SET, HONEST, 901, &[pile.valid_id()], removal);
    value_after(&pile, &x, &r)
}

#[test]
fn a_later_element_removal_erases_a_blocked_add_to_a_key() {
    let removal = Mutation::DropFrom {
        key: b"c".to_vec(),
        element: b"e".to_vec(),
    };

    let kept = map(vec![("c", Value::Array(vec![bytes("k")]))]);
    assert_eq!(map_set_value_after(&removal), kept);
}

#[test]
fn a_later_key_removal_erases_a_blocked_add_to_that_key() {
    let removal = Mutation::RemoveKey { key: b"c".to_vec() };

    assert_eq!(map_set_value_after(&removal), map(Vec::new()));
}

/// Les moments possibles de la révocation, de `X` et de `R`.
#[derive(Debug, Clone, Copy)]
enum Step {
    Revocation,
    Add,
    Removal,
}

#[test]
fn every_order_of_arrival_gives_the_same_value_and_so_does_a_restart() {
    use Step::{Add, Removal, Revocation};
    let orders = [
        [Add, Removal, Revocation],
        [Removal, Add, Revocation],
        [Add, Revocation, Removal],
        [Removal, Revocation, Add],
        [Revocation, Add, Removal],
        [Revocation, Removal, Add],
    ];
    let pile = Pile::set(13);
    let x = op(SET, HONEST, 900, &[pile.top()], &add("e"));
    let r = op(SET, HONEST, 901, &[pile.valid_id()], &remove("e"));

    for order in orders {
        let mut engine = node();
        let mut seen = Seen::default();
        pile.deliver(&mut seen, &mut engine);
        for step in order {
            match step {
                Revocation => seen.revoke(&mut engine),
                Add => {
                    seen.put(&mut engine, &x, HONEST);
                }
                Removal => {
                    seen.put(&mut engine, &r, HONEST);
                }
            }
        }
        assert_eq!(seen.value, elements(&["k"]), "{order:?}");

        let mut after = restarted(engine.store());
        let mut seen = Seen::default();
        seen.take(&tick(&mut after));
        assert_eq!(seen.value, elements(&["k"]), "redémarrage, {order:?}");
    }
}

fn local<S: Store>(engine: &mut TestEngine<S>, mutation: &Mutation) -> Output {
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(SET),
                priority: Priority::Routine,
                payload: mutation.encode().expect("encodable"),
            },
            now: host(NOW),
        })
        .expect("écriture locale")
}

/// Un nœud informé qui tient un ajout bloqué de `e`, et `children` autres à la suite ; rend la
/// pile et le dernier.
fn informed<S: Store>(engine: &mut TestEngine<S>, seen: &mut Seen, children: u64) -> (Pile, OpId) {
    let pile = Pile::set(13);
    pile.deliver(seen, engine);
    let x = op(SET, HONEST, 900, &[pile.top()], &add("e"));
    let mut x = seen.put(engine, &x, HONEST);
    for rank in 0..children {
        let child = op(SET, HONEST, 901 + rank, &[x], &add("e"));
        x = seen.put(engine, &child, HONEST);
    }
    seen.revoke(engine);
    (pile, x)
}

#[test]
fn a_local_removal_erases_a_blocked_add() {
    let mut engine = node();
    let mut seen = Seen::default();
    informed(&mut engine, &mut seen, 0);

    seen.take(&local(&mut engine, &remove("e")));

    assert_eq!(seen.value, elements(&["k"]));
}

/// Au-delà de 16 écritures bloquées pour une place retenue, la liste des bloquées est incomplète :
/// le journal répond.
#[test]
fn a_local_removal_erases_blocked_adds_that_the_blocked_list_could_not_hold() {
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    let keys = [key(NODE_SEED), key(HONEST), key(CAPTURED)];
    let mut engine = engine_with(
        mx_store_mem::MemStore::new(),
        registry_enrolling(&keys),
        config,
    );
    let mut seen = Seen::default();
    informed(&mut engine, &mut seen, 17);

    seen.take(&local(&mut engine, &remove("e")));

    assert_eq!(seen.value, elements(&["k"]));
}

/// Le recalcul étalé n'a passé qu'une des deux entités quand la suppression arrive sur l'autre.
#[test]
fn a_removal_erases_a_blocked_add_of_an_entity_that_still_waits_for_its_recalculation() {
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = NonZeroUsize::new(1);
    let keys = [key(NODE_SEED), key(HONEST), key(CAPTURED)];
    let mut engine = engine_with(
        mx_store_mem::MemStore::new(),
        registry_enrolling(&keys),
        config,
    );
    let mut seen = Seen::default();
    let first = op("/t1/c42/state/set-track/0001", CAPTURED, 60, &[], &add("z"));
    seen.put(&mut engine, &first, CAPTURED);
    let (pile, _) = informed(&mut engine, &mut seen, 0);
    let r = op(SET, HONEST, 950, &[pile.valid_id()], &remove("e"));

    seen.put(&mut engine, &r, HONEST);

    assert_eq!(seen.value, elements(&["k"]));
}

#[test]
fn a_blocked_add_that_arrives_after_a_later_removal_is_reported_and_not_redone() {
    let mut engine = node();
    let mut seen = Seen::default();
    let pile = Pile::set(13);
    pile.deliver(&mut seen, &mut engine);
    seen.revoke(&mut engine);
    let r = op(SET, HONEST, 901, &[pile.valid_id()], &remove("e"));
    seen.put(&mut engine, &r, HONEST);
    let x = op(SET, HONEST, 900, &[pile.top()], &add("e"));

    let x = seen.put(&mut engine, &x, HONEST);

    assert_eq!(seen.value, elements(&["k"]));
    assert_eq!(seen.blocked, vec![x]);
    let own = crate::support::stored_ops(engine.store())
        .iter()
        .filter(|held| held.op().author() == key(NODE_SEED))
        .count();
    assert_eq!(own, 0);
}

#[test]
fn the_latest_of_two_removals_decides_whatever_their_order_of_arrival() {
    let pile = Pile::set(13);
    let x = op(SET, HONEST, 900, &[pile.top()], &add("e"));
    let early = op(SET, HONEST, 890, &[pile.valid_id()], &remove("e"));
    let late = op(SET, NODE_SEED, 901, &[pile.valid_id()], &remove("e"));
    for pair in [
        [(&early, HONEST), (&late, NODE_SEED)],
        [(&late, NODE_SEED), (&early, HONEST)],
    ] {
        let mut engine = node();
        let mut seen = Seen::default();
        pile.deliver(&mut seen, &mut engine);
        seen.put(&mut engine, &x, HONEST);
        for (half, seed) in pair {
            seen.put(&mut engine, half, seed);
        }

        seen.revoke(&mut engine);

        assert_eq!(seen.value, elements(&["k"]));
    }
}

/// La liste des bloquées pleine ne porte pas l'ajout qui arrive : le journal répond.
#[test]
fn a_blocked_add_that_the_blocked_list_cannot_hold_is_still_erased() {
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    let keys = [key(NODE_SEED), key(HONEST), key(CAPTURED)];
    let mut engine = engine_with(
        mx_store_mem::MemStore::new(),
        registry_enrolling(&keys),
        config,
    );
    let mut seen = Seen::default();
    let (pile, x) = informed(&mut engine, &mut seen, 17);
    let r = op(SET, HONEST, 990, &[pile.valid_id()], &remove("e"));
    seen.put(&mut engine, &r, HONEST);
    let late = op(SET, HONEST, 980, &[x], &add("e"));

    seen.put(&mut engine, &late, HONEST);

    assert_eq!(seen.value, elements(&["k"]));
}

/// Listes d'historique que demande la réception d'une suppression de `e` datée `offset`, l'ajout
/// bloqué étant daté 900.
fn lists_of_a_received_removal(offset: u64) -> usize {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    let mut seen = Seen::default();
    let (pile, _) = informed(&mut engine, &mut seen, 0);
    let r = op(SET, HONEST, offset, &[pile.valid_id()], &remove("e"));
    reads.reset();

    seen.put(&mut engine, &r, HONEST);

    reads.totals().2
}

#[test]
fn a_removal_that_is_not_dated_after_the_blocked_add_reads_no_more_history() {
    let without = lists_of_a_received_removal(899);

    assert_eq!(
        (
            lists_of_a_received_removal(900) - without,
            lists_of_a_received_removal(901) - without,
        ),
        (0, 1)
    );
}

#[test]
fn a_received_blocked_add_reads_the_history_once() {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    let mut seen = Seen::default();
    let (_, x) = informed(&mut engine, &mut seen, 0);
    let late = op(SET, HONEST, 980, &[x], &add("f"));
    reads.reset();

    seen.put(&mut engine, &late, HONEST);

    assert_eq!(reads.totals().2, 1);
}

/// La liste des bloquées est commune à toutes les entités : incomplète à cause d'une seule, elle
/// fait relire un ensemble qui n'a rien de bloqué.
#[test]
fn an_incomplete_blocked_list_makes_an_add_to_another_set_read_its_history_again() {
    const OTHER: &str = "/t1/c42/state/set-track/0002";
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(2);
    let keys = [key(NODE_SEED), key(HONEST), key(CAPTURED)];
    let mut engine = engine_with(store, registry_enrolling(&keys), config);
    let mut seen = Seen::default();
    // 41 écritures bloquées pour 32 places.
    informed(&mut engine, &mut seen, 40);
    let first = seen.put(&mut engine, &op(OTHER, HONEST, 40, &[], &add("z")), HONEST);
    let next = op(OTHER, HONEST, 990, &[first], &add("y"));
    reads.reset();

    seen.put(&mut engine, &next, HONEST);

    assert_eq!(reads.totals().2, 1);
}

/// L'historique est posé au journal avant le nœud : l'entité n'est pas retenue.
#[test]
fn a_fork_received_without_any_revocation_reads_no_extra_history() {
    let root = op(SET, HONEST, 1, &[], &add("e"));
    let root_id = op_id(&root, HONEST);
    let first = op(SET, HONEST, 2, &[root_id], &add("f"));
    let second = op(SET, HONEST, 3, &[root_id], &add("g"));
    let mut store = CountingStore::default();
    for held in [&root, &first] {
        store.insert(verified(held, HONEST)).expect("insertion");
    }
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    let mut seen = Seen::default();
    reads.reset();

    seen.put(&mut engine, &second, HONEST);

    assert_eq!(seen.alerts, 1);
    assert_eq!(reads.totals().2, 3);
}

/// Listes d'historique que demande `mutation`, écrite par un nœud informé qui tient un ajout
/// bloqué.
fn lists_of_a_local_write(mutation: &Mutation) -> usize {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    informed(&mut engine, &mut Seen::default(), 0);
    reads.reset();

    local(&mut engine, mutation);

    reads.totals().2
}

/// L'état retenu répond à l'écriture ; seule la suppression qui efface relit l'entité.
#[test]
fn only_a_removal_that_erases_a_blocked_add_reads_the_history_and_it_reads_it_once() {
    assert_eq!(
        (
            lists_of_a_local_write(&add("f")),
            lists_of_a_local_write(&remove("k")),
            lists_of_a_local_write(&remove("e")),
        ),
        (0, 0, 1)
    );
}

/// L'événement en erreur ne publie rien ; l'écriture suivante de l'entité part du journal.
#[test]
fn a_failed_reading_leaves_no_stale_state_behind() {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    let mut seen = Seen::default();
    informed(&mut engine, &mut seen, 0);
    assert_eq!(engine.cached_states(), 1);

    reads.lists_left.set(Some(0));
    let failed = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: name(SET),
            priority: Priority::Routine,
            payload: remove("e").encode().expect("encodable"),
        },
        now: host(NOW),
    });
    reads.lists_left.set(None);

    assert!(failed.is_err());
    assert_eq!(engine.cached_states(), 0);
    seen.take(&local(&mut engine, &add("f")));
    assert_eq!(seen.value, elements(&["f", "k"]));
}

/// `W` sur `V`, `X` sur la pile et sur `W`, et `Y` sur `W` seule : `X` et `Y`, du même auteur,
/// partagent le parent `W`. Rend les alertes, `X` arrivant avant ou après `Y`.
fn alerts(cut: u64, x_first: bool) -> usize {
    let pile = Pile::new(REGISTER, &set_to("v"), &set_to("p"), cut);
    let w = op(REGISTER, NODE_SEED, 500, &[pile.valid_id()], &set_to("w"));
    let parents = [pile.top(), op_id(&w, NODE_SEED)];
    let x = op(REGISTER, HONEST, 900, &parents, &set_to("x"));
    let y = op(REGISTER, HONEST, 950, &[op_id(&w, NODE_SEED)], &set_to("y"));
    let mut engine = node();
    let mut seen = Seen::default();
    pile.deliver(&mut seen, &mut engine);
    seen.put(&mut engine, &w, NODE_SEED);
    revoke(&mut engine);
    let pair = if x_first { [&x, &y] } else { [&y, &x] };
    for half in pair {
        seen.put(&mut engine, half, HONEST);
    }
    seen.alerts
}

fn set_to(value: &str) -> Mutation {
    Mutation::Set(value.into())
}

#[test]
fn a_blocked_write_already_held_is_no_half_of_an_alert() {
    assert_eq!(alerts(13, true), 0);
}

#[test]
fn a_blocked_write_that_arrives_is_no_half_of_an_alert() {
    assert_eq!(alerts(13, false), 0);
}

#[test]
fn a_write_over_twelve_cut_writes_is_still_a_half_of_an_alert() {
    assert_eq!((alerts(12, true), alerts(12, false)), (1, 1));
}

/// Une écriture retirée qui descend d'une bloquée est bloquée elle aussi.
#[test]
fn a_cut_write_under_a_blocked_one_is_no_half_of_an_alert() {
    let pile = Pile::new(REGISTER, &set_to("v"), &set_to("p"), 13);
    let w = op(REGISTER, NODE_SEED, 20, &[pile.valid_id()], &set_to("w"));
    let x = op(REGISTER, HONEST, 900, &[pile.top()], &set_to("x"));
    let parents = [op_id(&x, HONEST), op_id(&w, NODE_SEED)];
    let cut = op(REGISTER, CAPTURED, 950, &parents, &set_to("c"));
    let antedated = op(
        REGISTER,
        CAPTURED,
        30,
        &[op_id(&w, NODE_SEED)],
        &set_to("a"),
    );
    let mut engine = node();
    let mut seen = Seen::default();
    pile.deliver(&mut seen, &mut engine);
    seen.put(&mut engine, &w, NODE_SEED);
    seen.put(&mut engine, &x, HONEST);
    seen.put(&mut engine, &cut, CAPTURED);
    revoke(&mut engine);

    let output = receive(&mut engine, &antedated, CAPTURED);
    inserted(&output);
    seen.take(&output);

    assert_eq!(seen.alerts, 0);
}

/// `X`, refusée pour son nombre de têtes et donc hors du journal, n'accuse pas non plus.
#[test]
fn a_blocked_write_refused_for_its_heads_is_no_half_of_an_alert() {
    let mut config = EngineConfig::default();
    config.max_heads_per_author = mx_engine::MaxHeadsPerAuthor::try_new(1).expect("au moins une");
    let keys = [key(NODE_SEED), key(HONEST), key(CAPTURED)];
    let mut engine = engine_with(
        mx_store_mem::MemStore::new(),
        registry_enrolling(&keys),
        config,
    );
    let pile = Pile::new(REGISTER, &set_to("v"), &set_to("p"), 13);
    let w = op(REGISTER, NODE_SEED, 500, &[pile.valid_id()], &set_to("w"));
    let y = op(REGISTER, HONEST, 950, &[op_id(&w, NODE_SEED)], &set_to("y"));
    let parents = [pile.top(), op_id(&w, NODE_SEED)];
    let x = op(REGISTER, HONEST, 900, &parents, &set_to("x"));
    let mut seen = Seen::default();
    pile.deliver(&mut seen, &mut engine);
    seen.put(&mut engine, &w, NODE_SEED);
    seen.put(&mut engine, &y, HONEST);
    revoke(&mut engine);

    let output = receive(&mut engine, &x, HONEST);
    seen.take(&output);

    assert!(matches!(
        output.ingestions.as_slice(),
        [mx_engine::Ingestion::Refused(
            mx_engine::Refusal::TooManyHeads { .. }
        )]
    ));
    assert_eq!(seen.alerts, 0);
}

/// La révocation, par le second administrateur, de celui qui a signé [`revocation`] : ses écritures
/// datées après `horizon` ne comptent plus. [`revocation`] est datée 2 000.
fn signer_revocation(horizon: u64) -> Operation {
    revocation_op_by(OTHER_ADMIN, &key(ADMIN_SEED), horizon, 2_100, Vec::new())
}

fn two_admins() -> TestEngine {
    engine_with(
        mx_store_mem::MemStore::new(),
        base_registry(),
        EngineConfig::default(),
    )
}

/// [`restarted`] avec les deux administrateurs et leurs deux révocations.
fn restarted_with_the_signer_revoked(held: &mx_store_mem::MemStore) -> TestEngine {
    let mut store = mx_store_mem::MemStore::new();
    for op in crate::support::stored_ops(held) {
        store.insert(op).expect("insertion");
    }
    let mut registry = base_registry();
    for (op, seed) in [
        (revocation(), ADMIN_SEED),
        (signer_revocation(1_999), OTHER_ADMIN),
    ] {
        registry
            .admit(&verified(&op, seed))
            .expect("révocation valide");
    }
    engine_with(store, registry, EngineConfig::default())
}

/// La suppression efface l'ajout bloqué, puis le signataire du retrait est révoqué à `horizon` ;
/// rend le nœud, la valeur avant et la valeur après.
fn erased_then_signer_revoked(horizon: u64) -> (TestEngine, Option<Vec<u8>>, Option<Vec<u8>>) {
    let pile = Pile::set(13);
    let x = op(SET, HONEST, 900, &[pile.top()], &add("e"));
    let r = op(SET, HONEST, 901, &[pile.valid_id()], &remove("e"));
    let mut engine = two_admins();
    let mut seen = Seen::default();
    pile.deliver(&mut seen, &mut engine);
    seen.put(&mut engine, &x, HONEST);
    seen.put(&mut engine, &r, HONEST);
    seen.revoke(&mut engine);
    let before = seen.value.clone();

    seen.put(&mut engine, &signer_revocation(horizon), OTHER_ADMIN);

    (engine, before, seen.value)
}

#[test]
fn revoking_the_signer_from_before_the_revocation_brings_back_an_erased_add() {
    let (engine, before, after) = erased_then_signer_revoked(1_999);
    assert_eq!(before, elements(&["k"]));
    // La clé capturée n'est plus révoquée : son élément `p` revient lui aussi.
    assert_eq!(after, elements(&["e", "k", "p"]));

    let mut restarted = restarted_with_the_signer_revoked(engine.store());
    let mut seen = Seen::default();
    seen.put(&mut restarted, &Pile::set(13).valid, HONEST);
    let next = op(SET, HONEST, 990, &[Pile::set(13).valid_id()], &add("f"));
    seen.put(&mut restarted, &next, HONEST);
    assert_eq!(seen.value, elements(&["e", "f", "k", "p"]));
}

#[test]
fn revoking_the_signer_from_the_date_of_the_revocation_leaves_the_add_erased() {
    let (_, before, after) = erased_then_signer_revoked(2_000);
    assert_eq!((before, after), (elements(&["k"]), elements(&["k"])));
}

/// `X` et `Y`, comme dans [`alerts`] : la contradiction que `X`, bloquée, tait.
#[test]
fn a_contradiction_kept_silent_is_not_reported_when_the_write_is_no_longer_blocked() {
    let pile = Pile::new(REGISTER, &set_to("v"), &set_to("p"), 13);
    let w = op(REGISTER, NODE_SEED, 500, &[pile.valid_id()], &set_to("w"));
    let parents = [pile.top(), op_id(&w, NODE_SEED)];
    let x = op(REGISTER, HONEST, 900, &parents, &set_to("x"));
    let y = op(REGISTER, HONEST, 950, &[op_id(&w, NODE_SEED)], &set_to("y"));
    let mut engine = two_admins();
    let mut seen = Seen::default();
    pile.deliver(&mut seen, &mut engine);
    seen.put(&mut engine, &w, NODE_SEED);
    seen.revoke(&mut engine);
    seen.put(&mut engine, &x, HONEST);
    seen.put(&mut engine, &y, HONEST);
    assert_eq!(seen.alerts, 0);

    seen.put(&mut engine, &signer_revocation(1_999), OTHER_ADMIN);
    seen.take(&tick(&mut engine));
    seen.put(&mut engine, &x, HONEST);
    seen.put(&mut engine, &y, HONEST);
    let mut restarted = restarted_with_the_signer_revoked(engine.store());
    seen.take(&tick(&mut restarted));
    seen.put(&mut restarted, &x, HONEST);
    seen.put(&mut restarted, &y, HONEST);

    assert_eq!(seen.alerts, 0);
    assert_eq!(engine.equivocations(&key(HONEST)), 0);
    assert_eq!(restarted.equivocations(&key(HONEST)), 0);

    // La même paire, arrivée une fois le signataire révoqué, est bien signalée.
    let mut late = two_admins();
    let mut seen = Seen::default();
    pile.deliver(&mut seen, &mut late);
    seen.put(&mut late, &w, NODE_SEED);
    seen.revoke(&mut late);
    seen.put(&mut late, &signer_revocation(1_999), OTHER_ADMIN);
    seen.put(&mut late, &x, HONEST);
    seen.put(&mut late, &y, HONEST);
    assert_eq!(seen.alerts, 1);
}
