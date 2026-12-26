//! Scénarios S1 (partition de 10 minutes à 1 kbit/s) et S2 (perte moyenne de 30 % en rafales) :
//! lecture, reproductibilité par graine, perte observée, et effet du plafond de messages de
//! réconciliation par `Tick`, convergence sur douze graines pour S1 et soixante pour S2.

mod common;

use std::num::NonZeroUsize;

use common::each_seed;
use mx_sim::scenario::{Outcome, Scenario};

const S1: &str = include_str!("../scenarios/S1-partition-10m-1kbps.toml");
const S2: &str = include_str!("../scenarios/S2-perte-30pct-burst.toml");

fn read(text: &str) -> Scenario {
    Scenario::parse(text).expect("lu")
}

fn emitted_bytes(outcome: &Outcome) -> u64 {
    outcome
        .nodes
        .iter()
        .map(|node| node.counts.emitted.bytes)
        .sum()
}

#[test]
fn both_files_are_read_and_name_at_least_ten_distinct_seeds() {
    for (text, name) in [(S1, "S1-partition-10m-1kbps"), (S2, "S2-perte-30pct-burst")] {
        let scenario = read(text);
        assert_eq!(scenario.name(), name);
        assert_eq!(scenario.node_count(), 3);
        assert!(scenario.seeds().len() >= 10, "{name}");
    }
}

#[test]
fn s1_gives_the_same_trace_for_the_same_seed() {
    let scenario = read(S1);
    let first = scenario.run(3).expect("exécution");
    let again = scenario.run(3).expect("exécution");
    assert_eq!(first.simulation.trace(), again.simulation.trace());
    assert_eq!(first.outcome, again.outcome);
}

#[test]
fn s2_gives_the_same_trace_for_the_same_seed_and_other_traces_for_other_seeds() {
    let scenario = read(S2);
    let first = scenario.run(3).expect("exécution");
    let again = scenario.run(3).expect("exécution");
    assert_eq!(first.simulation.trace(), again.simulation.trace());
    let other = scenario.run(4).expect("exécution");
    assert_ne!(first.simulation.trace(), other.simulation.trace());
    assert_ne!(emitted_bytes(&first.outcome), emitted_bytes(&other.outcome));
}

#[test]
fn the_loss_of_s2_channels_averages_thirty_percent() {
    let (head, _) = read_until_events(S2);
    let steady = format!(
        "{head}[[events]]\nkind = \"write\"\nat_ms = 1_000\nnode = \"a\"\n\
         entity = \"/t1/c42/obs/track/o1\"\npriority = \"routine\"\npayload_o = 24\n\
         count = 3_000\nevery_ms = 1_000\n"
    )
    .replace("duration_ms = 7_200_000", "duration_ms = 3_600_000");
    let scenario = read(&steady);
    let (mut lost, mut offered) = (0_u64, 0_u64);
    let seeds = scenario.seeds().get(..6).expect("six graines");
    for outcome in each_seed(seeds, |seed| scenario.run(seed).expect("exécution").outcome) {
        let sender = outcome
            .nodes
            .iter()
            .find(|node| node.name.as_str() == "a")
            .expect("a");
        lost += sender.counts.lost.frames;
        offered += sender.counts.lost.frames + sender.counts.queued.frames;
    }
    let permille = lost * 1_000 / offered;
    assert!((270..=330).contains(&permille), "{permille} pour mille");
}

fn read_until_events(text: &str) -> (&str, &str) {
    text.split_at(text.find("[[events]]").expect("des événements"))
}

#[test]
fn the_message_cap_override_reaches_every_node_of_the_run() {
    let default = read(S1).run(1).expect("exécution").outcome;
    let narrow = read(S1)
        .with_sync_messages_per_tick(NonZeroUsize::new(1).expect("non nul"))
        .run(1)
        .expect("exécution")
        .outcome;
    assert_ne!(emitted_bytes(&default), emitted_bytes(&narrow));
    let explicit = read(&S1.replace(
        "[engine]
",
        "[engine]
sync_messages_per_tick = 1
",
    ))
    .run(1)
    .expect("exécution")
    .outcome;
    assert_eq!(emitted_bytes(&narrow), emitted_bytes(&explicit));
}

fn converges_on_every_seed(
    scenario: &Scenario,
    seeds: &[u64],
    max_median_ms: u64,
    max_median_bytes: u64,
) {
    let mut times = Vec::with_capacity(seeds.len());
    let mut bytes = Vec::with_capacity(seeds.len());
    let outcomes = each_seed(seeds, |seed| {
        scenario.run(seed).expect("exécution").outcome
    });
    for (&seed, outcome) in seeds.iter().zip(outcomes) {
        assert!(outcome.converged(), "graine {seed} : {outcome:?}");
        let converged = outcome.t_converge.expect("convergé");
        let drops: u64 = outcome
            .nodes
            .iter()
            .map(|node| node.counts.dropped.frames)
            .sum();
        assert_eq!(drops, 0, "graine {seed} : 0 drop attendu, obtenu {drops}");
        times.push(converged.0);
        bytes.push(emitted_bytes(&outcome));
    }
    times.sort_unstable();
    bytes.sort_unstable();
    let median_ms = times[times.len() / 2];
    let median_bytes = bytes[bytes.len() / 2];
    assert!(
        median_ms <= max_median_ms,
        "médiane t_converge {median_ms} ms > {max_median_ms} ms"
    );
    assert!(
        median_bytes <= max_median_bytes,
        "médiane bytes_tx {median_bytes} o > {max_median_bytes} o"
    );
}

#[test]
fn s1_converges_on_all_twelve_seeds_with_the_default_configuration() {
    let scenario = read(S1);
    assert_eq!(scenario.seeds().len(), 12);
    converges_on_every_seed(&scenario, scenario.seeds(), 253_000, 176_206);
}

/// Soixante graines : la médiane de S2 sur douze graines est trop dispersée pour porter une borne.
#[test]
fn s2_converges_on_all_sixty_seeds_with_the_default_configuration() {
    let seeds: Vec<u64> = (1..=60).collect();
    converges_on_every_seed(&read(S2), &seeds, 700_000, 580_000);
}
