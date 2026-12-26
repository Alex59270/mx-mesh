use std::collections::BTreeSet;

use mx_core::{Hlc, OpId};
use mx_ports::{Store, SyncKey};
use mx_sim::preload::{forge, Forged, Gaps, Plan};
use mx_sim::scenario::Scenario;
use mx_sim::{ReconcilerKind, SimError, START};

const SCENARIO: &str = r#"
format_version = 1
name = "preload"
seeds = [1, 2, 3]
duration_ms = 3_600_000
probe_ms = 10_000

[engine]
reconcile = true
sync_period_ms = 30_000

[[nodes]]
name = "relais"
[[nodes]]
name = "a"
[[nodes]]
name = "c"

[[links]]
name = "a-relais"
a = "a"
b = "relais"
latency_ms = 50
forward = { rate_bps = 9_600, queue_o = 4_096 }
backward = { rate_bps = 9_600, queue_o = 4_096 }

[[links]]
name = "relais-c"
a = "relais"
b = "c"
latency_ms = 50
forward = { rate_bps = 9_600, queue_o = 4_096 }
backward = { rate_bps = 9_600, queue_o = 4_096 }
"#;

fn ids(forged: &Forged, node: usize) -> BTreeSet<OpId> {
    forged
        .ops
        .get(node)
        .map(|ops| ops.iter().map(mx_core::VerifiedOp::id).collect())
        .unwrap_or_default()
}

fn hlcs(forged: &Forged, node: usize, only: &BTreeSet<OpId>) -> Vec<Hlc> {
    forged
        .ops
        .get(node)
        .map(|ops| {
            ops.iter()
                .filter(|op| only.contains(&op.id()))
                .map(|op| op.op().hlc())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_forged_journals_hold_the_common_operations_and_each_nodes_own() {
    let plan = Plan::new(20, 3, Gaps::Recent, 1, 2);
    let forged = forge(7, 3, 1, &plan).expect("forge");
    let (relay, a, c) = (ids(&forged, 0), ids(&forged, 1), ids(&forged, 2));
    assert_eq!(relay.len(), 20);
    assert_eq!(a.len(), 23);
    assert_eq!(c.len(), 23);
    let common: BTreeSet<OpId> = a.intersection(&c).copied().collect();
    assert_eq!(common, relay);
    assert_eq!(a.difference(&c).count(), 3);
    assert_eq!(c.difference(&a).count(), 3);
    assert_eq!(forged.span, mx_core::Millis(26));
}

#[test]
fn recent_gaps_are_the_latest_operations_and_scattered_gaps_are_not() {
    for (gaps, all_after) in [(Gaps::Recent, true), (Gaps::Scattered, false)] {
        let plan = Plan::new(200, 10, gaps, 1, 2);
        let forged = forge(3, 3, 1, &plan).expect("forge");
        let (relay, a, c) = (ids(&forged, 0), ids(&forged, 1), ids(&forged, 2));
        let own: BTreeSet<OpId> = a.symmetric_difference(&c).copied().collect();
        assert_eq!(own.len(), 20);
        let latest_common = hlcs(&forged, 0, &relay).into_iter().max().expect("commun");
        let own_hlcs: Vec<Hlc> = [1, 2]
            .into_iter()
            .flat_map(|node| hlcs(&forged, node, &own))
            .collect();
        assert_eq!(
            own_hlcs.iter().all(|hlc| *hlc > latest_common),
            all_after,
            "{gaps:?}"
        );
    }
}

#[test]
fn the_same_seed_forges_the_same_journals_and_another_seed_does_not() {
    let plan = Plan::new(30, 4, Gaps::Scattered, 1, 2);
    let first = forge(5, 3, 1, &plan).expect("forge");
    let again = forge(5, 3, 1, &plan).expect("forge");
    let other = forge(6, 3, 1, &plan).expect("forge");
    assert_eq!(ids(&first, 1), ids(&again, 1));
    assert_eq!(ids(&first, 2), ids(&again, 2));
    assert_ne!(ids(&first, 1), ids(&other, 1));
}

#[test]
fn a_plan_with_the_same_node_twice_or_a_missing_node_is_refused() {
    assert_eq!(
        forge(1, 3, 1, &Plan::new(5, 1, Gaps::Recent, 1, 1)).err(),
        Some(SimError::PreloadSameNode(1))
    );
    assert_eq!(
        forge(1, 3, 1, &Plan::new(5, 1, Gaps::Recent, 1, 3)).err(),
        Some(SimError::NoSuchNode(3))
    );
    assert_eq!(
        forge(1, 3, 1, &Plan::new(5, 1, Gaps::Recent, 3, 1)).err(),
        Some(SimError::NoSuchNode(3))
    );
}

fn converges_preloaded_journals_without_signing(kind: ReconcilerKind) {
    let scenario = Scenario::parse(SCENARIO)
        .expect("scénario")
        .with_reconciler(kind)
        .with_preload(Plan::new(40, 5, Gaps::Scattered, 1, 2));
    let run = scenario.run(2).expect("exécution");
    let outcome = &run.outcome;
    assert!(outcome.converged(), "{kind:?}");
    assert!(outcome.t_converge.is_some(), "{kind:?}");
    let operations: Vec<usize> = outcome.nodes.iter().map(|node| node.operations).collect();
    assert_eq!(operations, [50, 50, 50], "{kind:?}");
    let at = outcome.at_convergence.as_ref().expect("accord");
    assert_eq!(at.counts.len(), 3);
    let signs: u64 = at.energy.iter().map(|energy| energy.ed25519_signs).sum();
    assert_eq!(signs, 0, "{kind:?}");
    let verified: u64 = at.energy.iter().map(|energy| energy.verify_strict).sum();
    assert!(verified >= 10, "{kind:?} : {verified}");
}

#[test]
fn the_reunion_is_after_the_last_preloaded_write() {
    let scenario = Scenario::parse(SCENARIO)
        .expect("scénario")
        .with_preload(Plan::new(40, 5, Gaps::Recent, 1, 2));
    let run = scenario.run(1).expect("exécution");
    assert_eq!(run.outcome.reunion.0, 51);
}

#[test]
fn a_tail_stops_the_run_shortly_after_the_agreement() {
    let tail = mx_core::Millis(120_000);
    let scenario = Scenario::parse(SCENARIO)
        .expect("scénario")
        .with_preload(Plan::new(40, 5, Gaps::Recent, 1, 2));
    let full = scenario.run(1).expect("exécution");
    let cut = scenario.with_tail(tail).run(1).expect("exécution");
    let converged = full.outcome.t_converge.expect("accord").0;
    assert_eq!(cut.outcome.t_converge, full.outcome.t_converge);
    assert_eq!(
        cut.simulation.now().0,
        START.0 + 51 + converged + tail.0,
        "arrêt à l'accord plus la queue"
    );
    assert!(full.simulation.now().0 > cut.simulation.now().0);
}

#[test]
fn a_run_without_agreement_goes_to_the_end_of_its_duration_and_has_no_snapshot() {
    let scenario =
        Scenario::parse(&SCENARIO.replace("duration_ms = 3_600_000", "duration_ms = 100"))
            .expect("scénario")
            .with_preload(Plan::new(40, 5, Gaps::Recent, 1, 2))
            .with_tail(mx_core::Millis(1));
    let run = scenario.run(1).expect("exécution");
    assert!(run.outcome.t_converge.is_none());
    assert!(run.outcome.at_convergence.is_none());
    assert!(!run.outcome.converged());
}

#[test]
fn a_one_sided_gap_is_the_latest_contiguous_operations_held_by_the_first_node_only() {
    let plan = Plan::new(100, 15, Gaps::RecentOneSide, 1, 2);
    let forged = forge(4, 3, 1, &plan).expect("forge");
    let (relay, a, c) = (ids(&forged, 0), ids(&forged, 1), ids(&forged, 2));
    assert_eq!(relay.len(), 100);
    assert_eq!(a.len(), 115);
    assert_eq!(c, relay);
    assert_eq!(forged.span, mx_core::Millis(115));
    let own: BTreeSet<OpId> = a.difference(&c).copied().collect();
    let latest_common = hlcs(&forged, 0, &relay).into_iter().max().expect("commun");
    let own_hlcs = hlcs(&forged, 1, &own);
    assert_eq!(own_hlcs.len(), 15);
    assert!(own_hlcs.iter().all(|hlc| *hlc > latest_common));
}

#[test]
fn the_range_reconciler_converges_preloaded_journals_without_signing() {
    converges_preloaded_journals_without_signing(ReconcilerKind::Range);
}

#[test]
fn the_heads_reconciler_converges_preloaded_journals_without_signing() {
    converges_preloaded_journals_without_signing(ReconcilerKind::NaiveHeads);
}

#[test]
fn the_ids_reconciler_converges_preloaded_journals_without_signing() {
    converges_preloaded_journals_without_signing(ReconcilerKind::NaiveIds);
}

#[test]
fn the_range_reconciler_converges_a_one_sided_gap() {
    converges_a_one_sided_gap(ReconcilerKind::Range);
}

#[test]
fn the_heads_reconciler_converges_a_one_sided_gap() {
    converges_a_one_sided_gap(ReconcilerKind::NaiveHeads);
}

fn converges_a_one_sided_gap(kind: ReconcilerKind) {
    let scenario = Scenario::parse(SCENARIO)
        .expect("scénario")
        .with_reconciler(kind)
        .with_preload(Plan::new(40, 12, Gaps::RecentOneSide, 1, 2));
    let run = scenario.run(3).expect("exécution");
    let operations: Vec<usize> = run.outcome.nodes.iter().map(|n| n.operations).collect();
    assert_eq!(operations, [52, 52, 52], "{kind:?}");
    assert!(run.outcome.converged(), "{kind:?}");
}

#[test]
fn each_reconciler_kind_drives_its_own_traffic() {
    let mut emitted = Vec::new();
    for kind in [
        ReconcilerKind::Range,
        ReconcilerKind::NaiveHeads,
        ReconcilerKind::NaiveIds,
    ] {
        let scenario = Scenario::parse(SCENARIO)
            .expect("scénario")
            .with_reconciler(kind)
            .with_preload(Plan::new(60, 3, Gaps::Scattered, 1, 2));
        let run = scenario.run(5).expect("exécution");
        let at = run.outcome.at_convergence.expect("accord");
        let bytes: u64 = at.counts.iter().map(|counts| counts.emitted.bytes).sum();
        emitted.push(bytes);
    }
    let [range, heads, ids] = emitted.as_slice() else {
        panic!("trois mesures");
    };
    assert!(range < heads, "{range} {heads}");
    assert!(range < ids, "{range} {ids}");
    assert_ne!(heads, ids);
}

#[test]
fn every_reconciler_starts_from_the_same_preloaded_journals() {
    let mut starts = Vec::new();
    for kind in [
        ReconcilerKind::Range,
        ReconcilerKind::NaiveHeads,
        ReconcilerKind::NaiveIds,
    ] {
        let scenario =
            Scenario::parse(&SCENARIO.replace("duration_ms = 3_600_000", "duration_ms = 51"))
                .expect("scénario")
                .with_reconciler(kind)
                .with_preload(Plan::new(40, 5, Gaps::Scattered, 1, 2));
        let run = scenario.run(4).expect("exécution");
        assert!(
            !run.outcome.converged(),
            "{kind:?} : rien n'a encore circulé"
        );
        let journals: Vec<Vec<SyncKey>> = (0..3)
            .map(|node| {
                run.simulation
                    .engine(node)
                    .expect("nœud")
                    .store()
                    .sync_keys(None, usize::MAX)
                    .expect("journal")
            })
            .collect();
        starts.push(journals);
    }
    let lengths: Vec<usize> = starts[0].iter().map(Vec::len).collect();
    assert_eq!(lengths, [40, 45, 45]);
    assert_eq!(starts[0], starts[1]);
    assert_eq!(starts[0], starts[2]);
}
