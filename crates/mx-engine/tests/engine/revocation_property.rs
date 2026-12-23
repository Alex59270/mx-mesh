use mx_ports::AllowAll;
use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::num::NonZeroUsize;

use mx_core::{EntityName, Hlc, OpId, Operation, Priority, PublicKey, UnixMillis, VerifiedOp};
use mx_crdt::{Causality, EntityState, Entry, Mutation};
use mx_crypto::open;
use mx_engine::{encode_envelope_frame, Action, Engine, EngineConfig, Event, LinkId};
use mx_ports::Signer;
use mx_store_mem::MemStore;
use proptest::prelude::*;

use crate::support::{
    name, registry_enrolling, revocation_op, sealed, signer, ADMIN_SEED, REFERENCE_HLC,
    REFERENCE_SEED,
};

const REGISTER: &str = "/t1/c42/state/track/7f3a";
const SET: &str = "/t1/c42/state/set-tags/7f3a";
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const BASE: u64 = REFERENCE_HLC;
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const FROM: LinkId = LinkId(7);

#[derive(Debug, Clone)]
struct OpSpec {
    revoked_author: bool,
    in_set: bool,
    parent_picks: Vec<usize>,
    element: u8,
    removing: bool,
}

fn op_spec() -> impl Strategy<Value = OpSpec> {
    (
        any::<bool>(),
        any::<bool>(),
        prop::collection::vec(any::<usize>(), 0..=2),
        0u8..2,
        any::<bool>(),
    )
        .prop_map(
            |(revoked_author, in_set, parent_picks, element, removing)| OpSpec {
                revoked_author,
                in_set,
                parent_picks,
                element,
                removing,
            },
        )
}

fn horizon() -> impl Strategy<Value = u64> {
    prop_oneof![Just(0), (0u64..100).prop_map(|offset| BASE + offset)]
}

#[derive(Debug, Clone)]
struct Scenario {
    ops: Vec<OpSpec>,
    horizons: Vec<u64>,
    arrival: Vec<usize>,
    ticks: Vec<usize>,
}

fn scenario() -> impl Strategy<Value = Scenario> {
    (
        prop::collection::vec(op_spec(), 1..=8),
        prop::collection::vec(horizon(), 1..=2),
        prop::collection::vec(any::<usize>(), 16),
        prop::collection::vec(0usize..3, 16),
    )
        .prop_map(|(ops, horizons, arrival, ticks)| Scenario {
            ops,
            horizons,
            arrival,
            ticks,
        })
}

fn seed_of(revoked_author: bool) -> [u8; 32] {
    if revoked_author {
        REFERENCE_SEED
    } else {
        OTHER_SEED
    }
}

fn build_ops(spec: &[OpSpec]) -> Vec<VerifiedOp> {
    let mut built: Vec<VerifiedOp> = Vec::new();
    for (index, item) in spec.iter().enumerate() {
        let entity = if item.in_set { SET } else { REGISTER };
        let mut parents: Vec<OpId> = Vec::new();
        for pick in &item.parent_picks {
            let candidates: Vec<usize> = (0..index)
                .filter(|&earlier| {
                    spec[earlier].in_set == item.in_set
                        && (item.revoked_author || !spec[earlier].revoked_author)
                })
                .collect();
            if candidates.is_empty() {
                continue;
            }
            let id = built[candidates[pick % candidates.len()]].id();
            if !parents.contains(&id) {
                parents.push(id);
            }
        }
        let element = vec![b'a' + item.element];
        let mutation = match (item.in_set, item.removing) {
            (false, _) => Mutation::Set(vec![u8::try_from(index).expect("petit")]),
            (true, false) => Mutation::Add(element),
            (true, true) => Mutation::Remove(element),
        };
        let author = signer(seed_of(item.revoked_author)).public_key();
        let op = Operation::new(
            name(entity),
            parents,
            Hlc::from_raw(BASE + 10 * (u64::try_from(index).expect("petit") + 1)),
            author,
            Priority::Routine,
            mutation.encode().expect("encodable"),
        )
        .expect("au plus 3 parents");
        let envelope = sealed(&op, seed_of(item.revoked_author));
        built.push(open(envelope).expect("signature valide"));
    }
    built
}

#[derive(Clone, Copy)]
enum Item {
    Op(usize),
    Revocation(usize),
}

fn arrival_order(scenario: &Scenario, ops: &[VerifiedOp]) -> Vec<Item> {
    let mut pending: Vec<Item> = (0..ops.len()).map(Item::Op).collect();
    pending.extend((0..scenario.horizons.len()).map(Item::Revocation));
    let mut delivered: Vec<OpId> = Vec::new();
    let mut order = Vec::new();
    let mut choices = scenario.arrival.iter().cycle();
    while !pending.is_empty() {
        let ready: Vec<usize> = (0..pending.len())
            .filter(|&at| match pending[at] {
                Item::Op(index) => ops[index]
                    .op()
                    .parents()
                    .iter()
                    .all(|parent| delivered.contains(parent)),
                Item::Revocation(_) => true,
            })
            .collect();
        let chosen = ready[choices.next().copied().unwrap_or(0) % ready.len()];
        let item = pending.remove(chosen);
        if let Item::Op(index) = item {
            delivered.push(ops[index].id());
        }
        order.push(item);
    }
    order
}

struct Journal(HashMap<OpId, Vec<OpId>>);

impl Causality for Journal {
    type Error = Infallible;

    fn parents(&self, id: &OpId) -> Result<Option<Vec<OpId>>, Infallible> {
        Ok(self.0.get(id).cloned())
    }
}

fn host_view(
    engine: &mut Engine<MemStore, mx_crypto::Ed25519Signer, AllowAll>,
    scenario: &Scenario,
    ops: &[VerifiedOp],
    bound: Option<usize>,
    budget: Option<usize>,
) -> BTreeMap<EntityName, (Hlc, Vec<u8>)> {
    let target = signer(REFERENCE_SEED).public_key();
    let mut view = BTreeMap::new();
    let mut ticks = scenario.ticks.iter().cycle();
    for item in arrival_order(scenario, ops) {
        let (op, seed): (Operation, [u8; 32]) = match item {
            Item::Op(index) => (
                ops[index].op().clone(),
                author_seed(ops[index].op().author()),
            ),
            Item::Revocation(slot) => (
                revocation_op(
                    &target,
                    scenario.horizons[slot],
                    2_000 + u64::try_from(slot).expect("petit"),
                    Vec::new(),
                ),
                ADMIN_SEED,
            ),
        };
        let frame = encode_envelope_frame(&sealed(&op, seed), 400).expect("tient");
        let output = engine
            .handle(Event::FrameReceived {
                peer: mx_core::NodeId([0; 32]),
                from: FROM,
                frame,
                now: NOW,
            })
            .expect("réception");
        if let Some(bound) = bound {
            assert!(engine.cached_states() <= bound);
        }
        apply_to_view(&mut view, output.actions);
        if let Some(budget) = budget {
            for _ in 0..ticks.next().copied().unwrap_or(0) {
                let output = engine
                    .handle(Event::Tick {
                        now: NOW,
                        monotonic: mx_core::Millis(NOW.0),
                    })
                    .expect("tick");
                assert!(output.actions.len() <= budget);
                apply_to_view(&mut view, output.actions);
            }
        }
    }
    for _ in 0..2 {
        let output = engine
            .handle(Event::Tick {
                now: NOW,
                monotonic: mx_core::Millis(NOW.0),
            })
            .expect("tick");
        apply_to_view(&mut view, output.actions);
    }
    assert_eq!(engine.awaiting_recalc(), 0);
    view
}

fn apply_to_view(view: &mut BTreeMap<EntityName, (Hlc, Vec<u8>)>, actions: Vec<Action>) {
    for action in actions {
        match action {
            Action::Publish(update) => {
                view.insert(update.entity, (update.hlc, update.value));
            }
            Action::Retract(entity) => {
                view.remove(&entity);
            }
            _ => {}
        }
    }
}

fn author_seed(author: PublicKey) -> [u8; 32] {
    seed_of(author == signer(REFERENCE_SEED).public_key())
}

fn expected_view(scenario: &Scenario, ops: &[VerifiedOp]) -> BTreeMap<EntityName, (Hlc, Vec<u8>)> {
    let smallest = scenario
        .horizons
        .iter()
        .copied()
        .min()
        .expect("au moins une");
    let revoked = signer(REFERENCE_SEED).public_key();
    let journal = Journal(
        ops.iter()
            .map(|op| (op.id(), op.op().parents().to_vec()))
            .collect(),
    );
    let mut view = BTreeMap::new();
    for entity in [name(REGISTER), name(SET)] {
        let kept = ops.iter().filter(|op| {
            op.op().id() == &entity
                && !(op.op().author() == revoked
                    && (smallest == 0 || op.op().hlc() > Hlc::from_raw(smallest)))
        });
        let held: Vec<&VerifiedOp> = kept.collect();
        let state = EntityState::rebuild(&entity, held.iter().map(|op| Entry::of(op)), &journal)
            .expect("reconstruction");
        if let Some(snapshot) = state.snapshot() {
            view.insert(entity, (snapshot.hlc, snapshot.value));
        }
    }
    view
}

fn engine_with(
    capacity: Option<usize>,
    budget: Option<usize>,
) -> Engine<MemStore, mx_crypto::Ed25519Signer, AllowAll> {
    let mut config = EngineConfig::default();
    config.state_cache_capacity = capacity.and_then(NonZeroUsize::new);
    config.max_recalc_per_tick = budget.and_then(NonZeroUsize::new);
    Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[
            signer(REFERENCE_SEED).public_key(),
            signer(OTHER_SEED).public_key(),
        ]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn the_state_after_revocation_is_the_state_built_from_the_set_filtered_beforehand(
        scenario in scenario(),
    ) {
        let ops = build_ops(&scenario.ops);
        let mut engine = engine_with(None, None);
        let view = host_view(&mut engine, &scenario, &ops, None, None);
        prop_assert_eq!(view, expected_view(&scenario, &ops));
    }

    #[test]
    fn the_same_holds_with_a_cache_of_one_entity(scenario in scenario()) {
        let ops = build_ops(&scenario.ops);
        let mut engine = engine_with(Some(1), None);
        let view = host_view(&mut engine, &scenario, &ops, Some(1), None);
        prop_assert_eq!(view, expected_view(&scenario, &ops));
    }

    #[test]
    fn the_same_holds_with_a_budget_of_one_entity_per_tick_and_a_cache_of_one_entity(
        scenario in scenario(),
    ) {
        let ops = build_ops(&scenario.ops);
        let mut engine = engine_with(Some(1), Some(1));
        let view = host_view(&mut engine, &scenario, &ops, Some(1), Some(1));
        prop_assert_eq!(view, expected_view(&scenario, &ops));
    }
}
