use std::collections::{BTreeMap, BTreeSet};

use mx_core::{EntityName, OpId};
use mx_crdt::{EntityState, Entry, Mutation, Snapshot};
use proptest::prelude::*;

use crate::support::{author, name, MemDag, MAP, MAPSET, OBS, SET, STATE};

const CASES: u32 = 4_096;
const MAX_OPS: usize = 10;

#[derive(Debug, Clone)]
struct Node {
    id: OpId,
    parents: Vec<usize>,
    hlc: u64,
    by: u8,
    payload: Vec<u8>,
}

/// Une histoire : des opérations dans un ordre topologique d'écriture (les parents d'un nœud
/// ont un indice plus petit), des HLC et des auteurs qui se répètent pour forcer les égalités.
#[derive(Debug, Clone)]
struct History {
    entity: EntityName,
    nodes: Vec<Node>,
}

impl History {
    fn dag(&self) -> MemDag {
        let mut dag = MemDag::new();
        for node in &self.nodes {
            dag.record(node.id, &self.parent_ids(node));
        }
        dag
    }

    fn parent_ids(&self, node: &Node) -> Vec<OpId> {
        node.parents
            .iter()
            .filter_map(|&p| self.nodes.get(p))
            .map(|parent| parent.id)
            .collect()
    }

    fn state_of(&self, order: &[usize]) -> EntityState {
        let dag = self.dag();
        let mut state = EntityState::new(&self.entity).expect("classe");
        for &index in order {
            let node = &self.nodes[index];
            let parents = self.parent_ids(node);
            state
                .apply(
                    &Entry {
                        id: node.id,
                        parents: &parents,
                        hlc: mx_core::Hlc::from_raw(node.hlc),
                        author: author(node.by),
                        payload: &node.payload,
                    },
                    &dag,
                )
                .expect("mutation valide");
        }
        state
    }

    fn rebuilt(&self, members: &[usize]) -> EntityState {
        let dag = self.dag();
        let parents: Vec<Vec<OpId>> = members
            .iter()
            .map(|&i| self.parent_ids(&self.nodes[i]))
            .collect();
        let entries = members.iter().zip(&parents).map(|(&i, parents)| {
            let node = &self.nodes[i];
            Entry {
                id: node.id,
                parents,
                hlc: mx_core::Hlc::from_raw(node.hlc),
                author: author(node.by),
                payload: &node.payload,
            }
        });
        EntityState::rebuild(&self.entity, entries, &dag).expect("mutations valides")
    }

    /// Ordre causal valide : à chaque pas, parmi les opérations dont les parents sont déjà
    /// pris, celle de plus petite clé.
    fn causal_order(&self, members: &BTreeSet<usize>, keys: &[u32]) -> Vec<usize> {
        let mut done: BTreeSet<usize> = BTreeSet::new();
        let mut order = Vec::new();
        while done.len() < members.len() {
            let next = members
                .iter()
                .filter(|i| !done.contains(i))
                .filter(|&&i| self.nodes[i].parents.iter().all(|p| done.contains(p)))
                .min_by_key(|&&i| keys.get(i).copied().unwrap_or(0));
            let Some(&next) = next else { break };
            done.insert(next);
            order.push(next);
        }
        order
    }

    /// Plus petit ensemble clos par ancêtres qui contient `seed`.
    fn closure(&self, seed: &BTreeSet<usize>) -> BTreeSet<usize> {
        let mut closed = BTreeSet::new();
        let mut pending: Vec<usize> = seed.iter().copied().collect();
        while let Some(i) = pending.pop() {
            if i < self.nodes.len() && closed.insert(i) {
                pending.extend(self.nodes[i].parents.iter().copied());
            }
        }
        closed
    }

    fn replica(&self, seed: &BTreeSet<usize>, keys: &[u32]) -> EntityState {
        let members = self.closure(seed);
        self.state_of(&self.causal_order(&members, keys))
    }

    fn merged(&self, left: &EntityState, right: &EntityState) -> EntityState {
        let mut merged = left.clone();
        merged.merge(right, &self.dag()).expect("même type");
        merged
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flavor {
    Obs,
    Register,
    Set,
    Map,
    MapSet,
}

fn payload(flavor: Flavor, kind: u8, value: u8) -> Vec<u8> {
    let mutation = match (flavor, kind % 4) {
        (_, 0) => return Vec::new(),
        (Flavor::Set, 1) => Mutation::Remove(vec![value % ELEMENTS]),
        (Flavor::Set, _) => Mutation::Add(vec![value % ELEMENTS]),
        (Flavor::Map | Flavor::MapSet, 1) => Mutation::RemoveKey {
            key: vec![value % KEYS],
        },
        (Flavor::Map, _) => Mutation::Put {
            key: vec![value % KEYS],
            value: vec![value / KEYS],
        },
        (Flavor::MapSet, 2) => Mutation::DropFrom {
            key: vec![value % KEYS],
            element: vec![value / KEYS % ELEMENTS],
        },
        (Flavor::MapSet, _) => Mutation::AddTo {
            key: vec![value % KEYS],
            element: vec![value / KEYS % ELEMENTS],
        },
        _ => Mutation::Set(vec![value]),
    };
    mutation.encode().expect("encodable")
}

const ELEMENTS: u8 = 3;
const KEYS: u8 = 2;

fn node_strategy(index: usize, flavor: Flavor) -> impl Strategy<Value = Node> {
    (
        prop::collection::vec(0..MAX_OPS, 0..=3),
        0..6_u64,
        0..3_u8,
        any::<u8>(),
        any::<u8>(),
        any::<u8>(),
    )
        .prop_map(move |(raw_parents, hlc, by, salt, kind, value)| {
            let parents: BTreeSet<usize> = if flavor == Flavor::Obs || index == 0 {
                BTreeSet::new()
            } else {
                raw_parents.into_iter().map(|p| p % index).collect()
            };
            let mut raw = [salt; 32];
            raw[1] = u8::try_from(index).unwrap_or(u8::MAX);
            Node {
                id: OpId(raw),
                parents: parents.into_iter().collect(),
                hlc,
                by,
                payload: if flavor == Flavor::Obs {
                    vec![value]
                } else {
                    payload(flavor, kind, value)
                },
            }
        })
}

fn history(flavor: Flavor) -> impl Strategy<Value = History> {
    (1..=MAX_OPS)
        .prop_flat_map(move |len| {
            (0..len)
                .map(|index| node_strategy(index, flavor))
                .collect::<Vec<_>>()
        })
        .prop_map(move |nodes| History {
            entity: name(match flavor {
                Flavor::Obs => OBS,
                Flavor::Register => STATE,
                Flavor::Set => SET,
                Flavor::Map => MAP,
                Flavor::MapSet => MAPSET,
            }),
            nodes,
        })
}

fn keys() -> impl Strategy<Value = Vec<u32>> {
    prop::collection::vec(any::<u32>(), MAX_OPS)
}

fn subset() -> impl Strategy<Value = BTreeSet<usize>> {
    prop::collection::btree_set(0..MAX_OPS, 0..=MAX_OPS)
}

fn everything(history: &History) -> BTreeSet<usize> {
    (0..history.nodes.len()).collect()
}

fn kinds() -> impl Strategy<Value = History> {
    prop_oneof![
        history(Flavor::Obs),
        history(Flavor::Register),
        history(Flavor::Set),
        history(Flavor::Map),
        history(Flavor::MapSet)
    ]
}

impl History {
    fn is_ancestor(&self, ancestor: usize, of: usize) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending: Vec<usize> = self.nodes[of].parents.clone();
        while let Some(i) = pending.pop() {
            if i == ancestor {
                return true;
            }
            if seen.insert(i) {
                pending.extend(self.nodes[i].parents.iter().copied());
            }
        }
        false
    }

    /// Définition de l'ajout gagnant, lue sans passer par l'état : un élément est vivant si l'un
    /// de ses ajouts n'est ancêtre d'aucune suppression de cet élément.
    fn live_elements(&self, members: &BTreeSet<usize>) -> Vec<u8> {
        let mutation = |i: usize| Mutation::decode(&self.nodes[i].payload).expect("mutation");
        let live: BTreeSet<Vec<u8>> = members
            .iter()
            .filter_map(|&a| match mutation(a) {
                Mutation::Add(element) => Some((a, element)),
                _ => None,
            })
            .filter(|(a, element)| {
                !members.iter().any(|&r| {
                    matches!(mutation(r), Mutation::Remove(e) if &e == element)
                        && self.is_ancestor(*a, r)
                })
            })
            .map(|(_, element)| element)
            .collect();
        let items = live.into_iter().map(mx_core::Value::Bytes).collect();
        mx_core::Value::Array(items).encode().expect("encodable")
    }
}

impl History {
    fn mutations(&self, members: &BTreeSet<usize>) -> Vec<(usize, Mutation)> {
        members
            .iter()
            .map(|&i| {
                (
                    i,
                    Mutation::decode(&self.nodes[i].payload).expect("mutation"),
                )
            })
            .collect()
    }

    fn killed_by(&self, add: usize, removers: &[usize]) -> bool {
        removers.iter().any(|&r| self.is_ancestor(add, r))
    }

    /// Valeur d'une map à valeurs registres, lue sans passer par l'état : par clé, parmi les
    /// poses qu'aucune pose ni aucun retrait de la clé ne descend, celle de plus grand
    /// `(hlc, auteur, OpId)`.
    fn live_register_map(&self, members: &BTreeSet<usize>) -> Vec<u8> {
        let all = self.mutations(members);
        let mut winners: BTreeMap<Vec<u8>, (u64, u8, OpId, Vec<u8>)> = BTreeMap::new();
        for (a, put) in &all {
            let Mutation::Put { key, value } = put else {
                continue;
            };
            let killers: Vec<usize> = all
                .iter()
                .filter(|(_, m)| match m {
                    Mutation::Put { key: k, .. } | Mutation::RemoveKey { key: k } => k == key,
                    _ => false,
                })
                .map(|(i, _)| *i)
                .collect();
            if self.killed_by(*a, &killers) {
                continue;
            }
            let node = &self.nodes[*a];
            let candidate = (node.hlc, node.by, node.id, value.clone());
            let best = winners
                .entry(key.clone())
                .or_insert_with(|| candidate.clone());
            if (candidate.0, candidate.1, candidate.2) > (best.0, best.1, best.2) {
                *best = candidate;
            }
        }
        let entries = winners
            .into_iter()
            .map(|(key, (.., value))| {
                mx_core::Value::Array(vec![
                    mx_core::Value::Bytes(key),
                    mx_core::Value::Bytes(value),
                ])
            })
            .collect();
        mx_core::Value::Array(entries).encode().expect("encodable")
    }

    /// Valeur d'une map à valeurs OR-set : par clé, les éléments dont un ajout n'est ancêtre
    /// d'aucun retrait de cet élément ni d'aucun retrait de la clé ; une clé sans élément vivant
    /// est absente.
    fn live_set_map(&self, members: &BTreeSet<usize>) -> Vec<u8> {
        let all = self.mutations(members);
        let mut live: BTreeMap<Vec<u8>, BTreeSet<Vec<u8>>> = BTreeMap::new();
        for (a, add) in &all {
            let Mutation::AddTo { key, element } = add else {
                continue;
            };
            let killers: Vec<usize> = all
                .iter()
                .filter(|(_, m)| match m {
                    Mutation::DropFrom { key: k, element: e } => k == key && e == element,
                    Mutation::RemoveKey { key: k } => k == key,
                    _ => false,
                })
                .map(|(i, _)| *i)
                .collect();
            if !self.killed_by(*a, &killers) {
                live.entry(key.clone()).or_default().insert(element.clone());
            }
        }
        let entries = live
            .into_iter()
            .map(|(key, elements)| {
                mx_core::Value::Array(vec![
                    mx_core::Value::Bytes(key),
                    mx_core::Value::Array(
                        elements.into_iter().map(mx_core::Value::Bytes).collect(),
                    ),
                ])
            })
            .collect();
        mx_core::Value::Array(entries).encode().expect("encodable")
    }
}

/// Vrai si `later`, qui descend `earlier`, efface sa trace.
fn erases(later: &Mutation, earlier: &Mutation) -> bool {
    use Mutation::{Add, AddTo, DropFrom, Put, Remove, RemoveKey, Set};
    match (earlier, later) {
        (Set(_), Set(_)) => true,
        (Add(e), Add(f) | Remove(f)) | (Remove(e), Remove(f)) => e == f,
        (Put { key, .. }, Put { key: k, .. } | RemoveKey { key: k })
        | (AddTo { key, .. } | RemoveKey { key }, RemoveKey { key: k }) => key == k,
        (
            AddTo { key, element },
            AddTo { key: k, element: f } | DropFrom { key: k, element: f },
        )
        | (DropFrom { key, element }, DropFrom { key: k, element: f }) => key == k && element == f,
        _ => false,
    }
}

impl History {
    /// Les écritures qu'aucune écriture de la même chose ne descend : ce qu'un état retient.
    fn traces(&self, members: &BTreeSet<usize>) -> Vec<(usize, Mutation)> {
        let all = self.mutations(members);
        all.iter()
            .filter(|(earlier, held)| {
                *held != Mutation::NoOp
                    && !all
                        .iter()
                        .any(|(i, later)| erases(later, held) && self.is_ancestor(*earlier, *i))
            })
            .cloned()
            .collect()
    }

    /// Valeur publiée et son HLC, lus sans passer par l'état.
    fn published(&self, members: &BTreeSet<usize>) -> Option<Snapshot> {
        let traces = self.traces(members);
        let newest = traces.iter().map(|&(i, _)| self.nodes[i].hlc).max()?;
        let (hlc, value) = match self.entity.as_str() {
            STATE => traces
                .iter()
                .filter_map(|(i, held)| match held {
                    Mutation::Set(value) => Some((&self.nodes[*i], value.clone())),
                    _ => None,
                })
                .max_by_key(|(node, _)| (node.hlc, node.by, node.id))
                .map(|(node, value)| (node.hlc, value))?,
            SET => (newest, self.live_elements(members)),
            MAP => (newest, self.live_register_map(members)),
            _ => (newest, self.live_set_map(members)),
        };
        Some(Snapshot {
            hlc: mx_core::Hlc::from_raw(hlc),
            value,
        })
    }
}

fn state_kinds() -> impl Strategy<Value = History> {
    prop_oneof![
        history(Flavor::Register),
        history(Flavor::Set),
        history(Flavor::Map),
        history(Flavor::MapSet)
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    #[test]
    fn the_published_state_is_that_of_the_surviving_writes_however_it_is_reached(
        h in state_kinds(), left in subset(), right in subset(), order in keys(), other in keys()
    ) {
        let union: BTreeSet<usize> = left.union(&right).copied().collect();
        let members = h.closure(&union);
        let expected = h.published(&members);
        prop_assert_eq!(h.replica(&union, &order).snapshot(), expected.clone());
        let reversed: Vec<usize> = h.causal_order(&members, &other).into_iter().rev().collect();
        prop_assert_eq!(h.rebuilt(&reversed).snapshot(), expected.clone());
        let merged = h.merged(&h.replica(&left, &order), &h.replica(&right, &other));
        prop_assert_eq!(merged.snapshot(), expected);
    }

    #[test]
    fn the_value_of_a_map_is_what_the_add_wins_rule_says_in_any_order(
        h in prop_oneof![history(Flavor::Map), history(Flavor::MapSet)],
        seed in subset(), order in keys(), other in keys()
    ) {
        let members = h.closure(&seed);
        let written = members.iter().any(|&i| !h.nodes[i].payload.is_empty());
        let expected = written.then(|| if h.entity.as_str() == MAP {
            h.live_register_map(&members)
        } else {
            h.live_set_map(&members)
        });
        prop_assert_eq!(h.replica(&seed, &order).snapshot().map(|s| s.value), expected.clone());
        prop_assert_eq!(h.replica(&seed, &other).snapshot().map(|s| s.value), expected);
    }

    #[test]
    fn the_members_of_a_set_are_the_adds_no_remove_descends_from(
        h in history(Flavor::Set), seed in subset(), order in keys(), other in keys()
    ) {
        let members = h.closure(&seed);
        let written = members.iter().any(|&i| !h.nodes[i].payload.is_empty());
        let expected = written.then(|| h.live_elements(&members));
        prop_assert_eq!(h.replica(&seed, &order).snapshot().map(|s| s.value), expected.clone());
        prop_assert_eq!(h.replica(&seed, &other).snapshot().map(|s| s.value), expected);
    }

    #[test]
    fn every_causal_order_of_the_same_operations_gives_the_same_state(
        h in kinds(), first in keys(), second in keys()
    ) {
        let all = everything(&h);
        let a = h.state_of(&h.causal_order(&all, &first));
        let b = h.state_of(&h.causal_order(&all, &second));
        prop_assert_eq!(&a, &b);
        prop_assert_eq!(&a, &h.rebuilt(&h.causal_order(&all, &first)));
        prop_assert_eq!(&a, &h.rebuilt(&h.causal_order(&all, &second).into_iter().rev().collect::<Vec<_>>()));
    }

    #[test]
    fn merging_a_state_with_itself_or_with_an_older_replica_changes_nothing(
        h in kinds(), order in keys(), older in subset()
    ) {
        let full = h.replica(&everything(&h), &order);
        let past = h.replica(&older, &order);
        prop_assert_eq!(&full, &h.merged(&full, &full));
        prop_assert_eq!(&full, &h.merged(&full, &past));
        prop_assert_eq!(&full, &h.merged(&past, &full));
    }

    #[test]
    fn merging_states_is_commutative(
        h in kinds(), left in subset(), right in subset(), order in keys()
    ) {
        let (a, b) = (h.replica(&left, &order), h.replica(&right, &order));
        prop_assert_eq!(h.merged(&a, &b), h.merged(&b, &a));
    }

    #[test]
    fn merging_states_is_associative(
        h in kinds(), x in subset(), y in subset(), z in subset(), order in keys()
    ) {
        let (a, b, c) = (h.replica(&x, &order), h.replica(&y, &order), h.replica(&z, &order));
        prop_assert_eq!(
            h.merged(&h.merged(&a, &b), &c),
            h.merged(&a, &h.merged(&b, &c))
        );
    }

    #[test]
    fn merging_two_replicas_gives_the_state_of_the_union_of_their_operations(
        h in kinds(), left in subset(), right in subset(), order in keys()
    ) {
        let (a, b) = (h.replica(&left, &order), h.replica(&right, &order));
        let union: BTreeSet<usize> = left.union(&right).copied().collect();
        prop_assert_eq!(h.merged(&a, &b), h.replica(&union, &order));
    }
}

impl History {
    /// Octets retenus par les seules traces, une clé ou un élément compté une fois s'il en a une.
    fn traced_bytes(&self, members: &BTreeSet<usize>) -> usize {
        const TRACE: usize = 32 + 8;
        const AUTHOR: usize = 32;
        let mut slots = BTreeMap::new();
        let mut bytes = 0;
        for (_, held) in self.traces(members) {
            let (slot, written) = match held {
                Mutation::Set(value) => ((None, None), Some(AUTHOR + value.len())),
                Mutation::Add(element) => ((None, Some(element)), None),
                Mutation::Remove(element) => ((None, Some(element)), None),
                Mutation::Put { key, value } => ((Some(key), None), Some(AUTHOR + value.len())),
                Mutation::AddTo { key, element } => ((Some(key), Some(element)), Some(AUTHOR)),
                Mutation::DropFrom { key, element } => ((Some(key), Some(element)), None),
                Mutation::RemoveKey { key } => ((Some(key), None), None),
                _ => continue,
            };
            let name = slot.0.as_ref().map_or(0, Vec::len) + slot.1.as_ref().map_or(0, Vec::len);
            slots.insert(slot, name);
            bytes += TRACE + written.unwrap_or(0);
        }
        bytes + slots.values().sum::<usize>()
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    #[test]
    fn a_state_retains_its_surviving_writes_and_no_empty_slot(
        h in state_kinds(), left in subset(), right in subset(), order in keys(), other in keys()
    ) {
        let union: BTreeSet<usize> = left.union(&right).copied().collect();
        let members = h.closure(&union);
        let expected = h.traced_bytes(&members);
        let applied = h.replica(&union, &order);
        prop_assert_eq!(applied.retained_bytes(), expected);
        let rebuilt = h.rebuilt(&h.causal_order(&members, &other));
        prop_assert_eq!(rebuilt.retained_bytes(), expected);
        let merged = h.merged(&h.replica(&left, &order), &h.replica(&right, &other));
        prop_assert_eq!(merged.retained_bytes(), expected);
        prop_assert_eq!(&applied, &rebuilt);
        prop_assert_eq!(&applied, &merged);
    }
}

/// Un parent que le journal ne détient pas.
const ABSENT: OpId = OpId([0xEE; 32]);

impl History {
    /// Intègre les opérations de `order` après avoir reconstruit l'état des `built` premières ;
    /// les nœuds de `orphans` citent en plus un parent absent du journal.
    fn rebuilt_then_applied(
        &self,
        order: &[usize],
        built: usize,
        orphans: &BTreeSet<usize>,
    ) -> (EntityState, EntityState) {
        let mut dag = MemDag::new();
        let parents: Vec<Vec<OpId>> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, node)| {
                let mut parents = self.parent_ids(node);
                if orphans.contains(&i) {
                    parents.push(ABSENT);
                }
                dag.record(node.id, &parents);
                parents
            })
            .collect();
        let entry = |i: usize| {
            let node = &self.nodes[i];
            Entry {
                id: node.id,
                parents: &parents[i],
                hlc: mx_core::Hlc::from_raw(node.hlc),
                author: author(node.by),
                payload: &node.payload,
            }
        };
        let rebuild = |members: &[usize]| {
            EntityState::rebuild(&self.entity, members.iter().map(|&i| entry(i)), &dag)
                .expect("mutations valides")
        };
        let (prefix, rest) = order.split_at(built.min(order.len()));
        let mut state = rebuild(prefix);
        for &i in rest {
            state.apply(&entry(i), &dag).expect("mutation valide");
        }
        (state, rebuild(order))
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    // `rebuild` purge par les ancêtres de chaque opération tenue, sans le parcours borné
    // d'`apply` : c'est la référence.
    #[test]
    fn applying_on_a_rebuilt_state_matches_the_rebuild_of_every_operation(
        history in state_kinds(),
        keys in keys(),
        revoked in subset(),
        orphans in subset(),
        built in 0..=MAX_OPS,
    ) {
        let mut order = history.causal_order(&everything(&history), &keys);
        order.retain(|i| !revoked.contains(i));

        let (applied, rebuilt) = history.rebuilt_then_applied(&order, built, &orphans);

        prop_assert_eq!(applied, rebuilt);
    }
}
