//! Trace d'observation NDJSON, relue comme le fera la console.

use std::collections::BTreeSet;
use std::path::Path;

use mx_ports::Store;
use mx_sim::preload::{Gaps, Plan};
use mx_sim::scenario::Scenario;
use mx_sim::TraceEntry;
use serde_json::{json, Value};

const S1: &str = include_str!("../scenarios/S1-partition-10m-1kbps.toml");

fn traced(text: &str, seed: u64) -> (Vec<u8>, mx_sim::scenario::Run) {
    let mut bytes = Vec::new();
    let run = Scenario::parse(text)
        .expect("lu")
        .run_traced(seed, &mut bytes)
        .expect("trace");
    (bytes, run)
}

fn lines(bytes: &[u8]) -> Vec<Value> {
    std::str::from_utf8(bytes)
        .expect("UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("une valeur JSON par ligne"))
        .collect()
}

#[test]
fn the_first_line_describes_the_run_and_the_last_one_gives_the_result() {
    let (bytes, run) = traced(S1, 3);
    let lines = lines(&bytes);
    assert_eq!(
        lines.first().expect("en-tête"),
        &json!({
            "type": "header",
            "format_version": 1,
            "mode": "détaillé",
            "scenario": "S1-partition-10m-1kbps",
            "seed": 3,
            "duration_ms": 3_600_000,
            "nodes": ["relais", "a", "c"],
            "links": [
                {"name": "a-relais", "a": 1, "b": 0, "latency_ms": 50,
                 "forward_rate_bps": 1000, "backward_rate_bps": 1000},
                {"name": "relais-c", "a": 0, "b": 2, "latency_ms": 50,
                 "forward_rate_bps": 1000, "backward_rate_bps": 1000},
            ],
        })
    );
    assert_eq!(
        lines.last().expect("résultat"),
        &json!({
            "type": "result",
            "reunion_ms": 610_000,
            "t_converge_ms": run.outcome.t_converge.expect("convergé").0,
            "identical_journals": true,
            "identical_states": true,
        })
    );
}

fn of_type<'a>(lines: &'a [Value], kind: &'a str) -> impl Iterator<Item = &'a Value> {
    lines.iter().filter(move |line| line["type"] == kind)
}

fn number(line: &Value, field: &str) -> u64 {
    line[field]
        .as_u64()
        .unwrap_or_else(|| panic!("{field} : {line}"))
}

/// `(t_ms, held, missing)` du nœud, dans l'ordre de la trace.
fn journal_of(lines: &[Value], node: u64) -> Vec<(u64, u64, u64)> {
    of_type(lines, "journal")
        .filter(|line| number(line, "node") == node)
        .map(|line| {
            (
                number(line, "t_ms"),
                number(line, "held"),
                number(line, "missing"),
            )
        })
        .collect()
}

#[test]
fn the_cut_the_restore_and_the_writes_of_s1_are_in_the_trace() {
    let lines = lines(&traced(S1, 1).0);
    let cuts: Vec<&Value> = of_type(&lines, "cut").collect();
    assert_eq!(cuts, [&json!({"type": "cut", "t_ms": 10_000, "link": 1})]);
    let restores: Vec<&Value> = of_type(&lines, "restore").collect();
    assert_eq!(
        restores,
        [&json!({"type": "restore", "t_ms": 610_000, "link": 1})]
    );
    assert_eq!(
        of_type(&lines, "write").next().expect("écriture"),
        &json!({"type": "write", "t_ms": 20_000, "node": 1,
                "entity": "/t1/c42/state/track/r1", "priority": "flash"})
    );
    assert_eq!(of_type(&lines, "write").count(), 2 + 40 * 2 + 100 * 4);
    let times: Vec<u64> = lines[1..lines.len() - 1]
        .iter()
        .map(|line| number(line, "t_ms"))
        .collect();
    assert!(times.is_sorted(), "dans l'ordre du temps");
}

#[test]
fn the_missing_operations_of_c_grow_during_the_cut_and_return_to_zero() {
    let lines = lines(&traced(S1, 1).0);
    let c = journal_of(&lines, 2);
    assert_eq!(c.first(), Some(&(0, 0, 0)), "état initial");
    let missing_at = |t: u64| c.iter().rev().find(|(at, ..)| *at <= t).expect("état").2;
    assert_eq!(missing_at(9_999), 0);
    assert!(missing_at(30_000) >= 1);
    assert!(missing_at(600_000) > missing_at(30_000));
    assert_eq!(c.last().expect("état").2, 0);
    assert!(
        c.windows(2)
            .all(|pair| (pair[0].1, pair[0].2) != (pair[1].1, pair[1].2)),
        "une ligne par changement, pas par pas"
    );
}

/// Le scénario arrêté à `end` : les mêmes événements jusque-là, donc le même état des journaux à
/// cet instant que dans l'exécution complète.
fn until(text: &str, end: u64) -> String {
    let value = |block: &str, key: &str| {
        block.lines().find_map(|line| {
            let digits = line.strip_prefix(key)?.strip_prefix(" = ")?;
            digits.replace('_', "").parse::<u64>().ok()
        })
    };
    let mut blocks = text.split("[[events]]");
    let mut out = blocks.next().expect("en-tête").to_owned();
    let duration = out
        .lines()
        .find(|line| line.starts_with("duration_ms"))
        .expect("durée")
        .to_owned();
    out = out.replace(&duration, &format!("duration_ms = {end}"));
    for block in blocks {
        let at = value(block, "at_ms").expect("at_ms");
        if at > end {
            continue;
        }
        out.push_str("[[events]]");
        match value(block, "count") {
            Some(count) => {
                let fits = (end - at) / value(block, "every_ms").expect("every_ms") + 1;
                out.push_str(&block.replace(
                    &format!("count = {count}"),
                    &format!("count = {}", count.min(fits)),
                ));
            }
            None => out.push_str(block),
        }
    }
    out
}

fn recomputed(run: &mx_sim::scenario::Run, nodes: usize) -> Vec<(u64, u64)> {
    let journals: Vec<BTreeSet<_>> = (0..nodes)
        .map(|node| {
            let engine = run.simulation.engine(node).expect("nœud");
            let keys = engine.store().sync_keys(None, usize::MAX).expect("journal");
            keys.into_iter().map(|key| key.id).collect()
        })
        .collect();
    let union: BTreeSet<_> = journals.iter().flatten().collect();
    journals
        .iter()
        .map(|journal| {
            let held = journal.len() as u64;
            (held, union.len() as u64 - held)
        })
        .collect()
}

fn check_journals_at(text: &str, instants: &[u64]) {
    let lines = lines(&traced(text, 1).0);
    let mut saw_missing = false;
    for &end in instants {
        let run = Scenario::parse(&until(text, end))
            .expect("lu")
            .run(1)
            .expect("exécution");
        for (node, expected) in recomputed(&run, 3).into_iter().enumerate() {
            let traced = journal_of(&lines, node as u64);
            let (_, held, missing) = *traced
                .iter()
                .rev()
                .find(|(at, ..)| *at <= end)
                .expect("état");
            assert_eq!((held, missing), expected, "nœud {node} à {end} ms");
            saw_missing |= missing > 0;
        }
    }
    assert!(saw_missing);
}

#[test]
fn the_missing_operations_match_a_recount_from_the_journals_on_s1() {
    check_journals_at(S1, &[9_999, 25_000, 333_333, 610_000, 615_000, 3_600_000]);
}

#[test]
fn the_missing_operations_match_a_recount_from_the_journals_under_burst_loss() {
    check_journals_at(
        include_str!("../scenarios/S2-perte-30pct-burst.toml"),
        &[60_000, 320_500, 650_000, 705_000],
    );
}

const S2: &str = include_str!("../scenarios/S2-perte-30pct-burst.toml");
const GUARD: &str = include_str!("../scenarios/S2-garde-k2-9k6-burst.toml");
const CLOCKS: &str = include_str!("../scenarios/revue-externe/4-clock-jump-and-sleep.toml");

#[test]
fn the_same_scenario_and_seed_give_the_same_bytes() {
    assert_eq!(traced(S2, 1).0, traced(S2, 1).0);
}

#[test]
fn two_seeds_of_s2_give_different_events() {
    let events = |seed| {
        let mut lines = lines(&traced(S2, seed).0);
        lines.remove(0);
        lines
    };
    assert_ne!(events(1), events(2));
}

#[test]
fn tracing_does_not_change_the_execution() {
    for text in [S1, S2, GUARD, CLOCKS] {
        let scenario = Scenario::parse(text).expect("lu");
        let plain = scenario.run(1).expect("exécution");
        let (_, traced) = traced(text, 1);
        assert_eq!(traced.outcome, plain.outcome, "{}", scenario.name());
        assert_eq!(
            traced.simulation.trace(),
            plain.simulation.trace(),
            "{}",
            scenario.name()
        );
    }
}

fn is_readable(text: &str) {
    let scenario = Scenario::parse(text).expect("lu");
    let lines = lines(&traced(text, scenario.seeds()[0]).0);
    assert_eq!(lines.first().expect("en-tête")["type"], "header");
    assert_eq!(lines.last().expect("résultat")["type"], "result");
    assert!(lines.iter().all(|line| line["type"].is_string()));
    assert_eq!(of_type(&lines, "header").count(), 1);
    assert_eq!(of_type(&lines, "result").count(), 1);
}

macro_rules! readable {
    ($($name:ident => $file:literal),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                is_readable(include_str!(concat!("../scenarios/", $file)));
            }
        )*

        #[test]
        fn every_scenario_file_has_its_readability_test() {
            let listed: BTreeSet<&str> = [$($file),*].into();
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios");
            for dir in ["", "revue-externe/"] {
                for entry in std::fs::read_dir(root.join(dir)).expect("dossier") {
                    let entry = entry.expect("entrée");
                    let name = format!("{dir}{}", entry.file_name().to_str().expect("nom"));
                    if entry.path().is_file() {
                        assert!(listed.contains(name.as_str()), "{name}");
                    }
                }
            }
        }
    };
}

readable! {
    l24_200_is_readable => "L24-chaine-state-200.toml",
    l24_2000_is_readable => "L24-chaine-state-2000.toml",
    s1_is_readable => "S1-partition-10m-1kbps.toml",
    s2_guard_is_readable => "S2-garde-k2-9k6-burst.toml",
    s2_guard_shared_channel_is_readable => "S2-garde-k2-9k6-burst-canal.toml",
    s2_loss_is_readable => "S2-perte-30pct-burst.toml",
    s3_is_readable => "S3-compromission-revocation.toml",
    s4_is_readable => "S4-perte-noeud-garde.toml",
    meshtastic_longfast_is_readable => "meshtastic-longfast.toml",
    meshtastic_shortfast_is_readable => "meshtastic-shortfast.toml",
    reference_is_readable => "reference-3-noeuds.toml",
    concurrent_writes_is_readable => "revue-externe/1-concurrent-writes.toml",
    flapping_is_readable => "revue-externe/2-flapping-asymmetric.toml",
    loop_star_is_readable => "revue-externe/3-loop-star-5nodes.toml",
    clock_jump_is_readable => "revue-externe/4-clock-jump-and-sleep.toml",
    fast_tick_is_readable => "revue-externe/5-fast-tick-host.toml",
}

#[test]
fn the_repetitions_of_a_radio_channel_are_in_the_trace() {
    let (bytes, run) = traced(include_str!("../scenarios/meshtastic-shortfast.toml"), 1);
    let lines = lines(&bytes);
    let repeated = run
        .simulation
        .trace()
        .iter()
        .filter(|entry| matches!(entry, TraceEntry::Repeated { .. }))
        .count();
    assert!(repeated > 0);
    assert_eq!(of_type(&lines, "repeated").count(), repeated);
}

#[test]
fn the_first_journal_lines_count_the_preloaded_operations() {
    let mut bytes = Vec::new();
    Scenario::parse(include_str!("../scenarios/reference-3-noeuds.toml"))
        .expect("lu")
        .with_preload(Plan::new(5, 2, Gaps::Recent, 1, 2))
        .run_traced(1, &mut bytes)
        .expect("trace");
    let lines = lines(&bytes);
    for (node, expected) in [(0, (0, 5, 4)), (1, (0, 7, 2)), (2, (0, 7, 2))] {
        assert_eq!(
            journal_of(&lines, node).first(),
            Some(&expected),
            "nœud {node}"
        );
    }
}
