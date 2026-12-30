//! Scénarios TOML : lecture refusée avec le champ fautif nommé, mesures de l'exécuteur et
//! référence à 3 nœuds.

use mx_core::Millis;
use mx_sim::scenario::{RunError, Scenario, ScenarioError};
use mx_sim::SimError;

const REFERENCE: &str = include_str!("../scenarios/reference-3-noeuds.toml");

const MINIMAL: &str = r#"
format_version = 1
name = "minimal"
seeds = [1]
duration_ms = 60000

[[nodes]]
name = "a"

[[nodes]]
name = "b"

[[nodes]]
name = "c"

[[links]]
name = "bc"
a = "b"
b = "c"
latency_ms = 10
"#;

const WRITE: &str = r#"
[[events]]
kind = "write"
at_ms = 1000
node = "b"
entity = "/t1/c42/state/track/r1"
priority = "flash"
payload_o = 8
"#;

fn with_engine(fields: &str) -> String {
    MINIMAL.replace(
        "
[[nodes]]
name = \"a\"",
        &format!(
            "
[engine]
{fields}

[[nodes]]
name = \"a\""
        ),
    )
}

fn long_minimal() -> String {
    MINIMAL.replace("duration_ms = 60000", "duration_ms = 200000")
}

fn parse_err(text: &str) -> ScenarioError {
    Scenario::parse(text).expect_err("refusé")
}

#[test]
fn a_minimal_scenario_is_read() {
    let scenario = Scenario::parse(MINIMAL).expect("lu");
    assert_eq!(scenario.node_count(), 3);
    assert_eq!(scenario.seeds(), &[1]);
    assert_eq!(scenario.name(), "minimal");
    assert_eq!(scenario.duration(), Millis(60_000));
}

#[test]
fn an_unknown_field_is_refused_by_name() {
    let text = MINIMAL.replace("latency_ms = 10", "latency_ms = 10\nlatence = 3");
    assert!(matches!(
        Scenario::parse(&text),
        Err(ScenarioError::Syntax(_))
    ));
    assert!(parse_err(&text).to_string().contains("latence"));
}

#[test]
fn an_unknown_event_field_is_refused_by_name() {
    let text = format!("{MINIMAL}{WRITE}extra = 1\n");
    assert!(parse_err(&text).to_string().contains("extra"));
}

#[test]
fn an_invalid_scenario_is_refused_with_the_faulty_field() {
    let cut = |at: &str, link: &str| {
        format!("\n[[events]]\nkind = \"cut\"\nat_ms = {at}\nlink = \"{link}\"\n")
    };
    let restore = "\n[[events]]\nkind = \"restore\"\nat_ms = 5\nlink = \"bc\"\n";
    let write = |extra: &str| format!("{WRITE}{extra}");
    let cases: Vec<(String, &str, &str)> = vec![
        (MINIMAL.replace("format_version = 1", "format_version = 2"), "UnsupportedVersion", "format_version"),
        (MINIMAL.replace("seeds = [1]", "seeds = []"), "Empty", "seeds"),
        (MINIMAL.replace("duration_ms = 60000", "duration_ms = 0"), "Zero", "duration_ms"),
        (MINIMAL.replace("duration_ms = 60000", "duration_ms = 60000\nprobe_ms = 0"), "Zero", "probe_ms"),
        (MINIMAL.replace("name = \"b\"\n\n[[nodes]]\nname = \"c\"", "name = \"a\"\n\n[[nodes]]\nname = \"c\""), "Duplicate", "nodes[1].name"),
        (MINIMAL.replace("seeds = [1]", "seeds = [1]\nadministrators = 4"), "TooManyAdministrators", "administrators"),
        (MINIMAL.replace("seeds = [1]", "seeds = [1]\nadministrators = 0"), "Zero", "administrators"),
        (MINIMAL.replace("b = \"c\"", "b = \"zz\""), "UnknownNode", "links[0].b"),
        (MINIMAL.replace("b = \"c\"", "b = \"b\""), "SelfLink", "links[0].b"),
        (MINIMAL.replace("latency_ms = 10", "latency_ms = 10\nloss_permille = 1001"), "Permille", "links[0].loss_permille"),
        (MINIMAL.replace("latency_ms = 10", "latency_ms = 10\nforward = { rate_bps = 0 }"), "Zero", "links[0].forward.rate_bps"),
        (MINIMAL.replace("latency_ms = 10", "latency_ms = 10\nbackward = { windows = [{ start_ms = 5, end_ms = 5 }] }"), "Profile", "links[0].backward.windows"),
        (MINIMAL.replace("latency_ms = 10", "latency_ms = 10\nforward = { windows = [{ start_ms = 0, end_ms = 9 }, { start_ms = 8, end_ms = 20 }] }"), "Profile", "links[0].forward.windows"),
        (MINIMAL.replace("latency_ms = 10", "latency_ms = 10\nforward = { cross_traffic = { bytes_o = 5, period_ms = 0 } }"), "Zero", "links[0].forward.cross_traffic"),
        (MINIMAL.replace("latency_ms = 10", "latency_ms = 10\nforward = { burst = { mean_good_ms = 0, mean_bad_ms = 5, loss_good_permille = 0, loss_bad_permille = 5 } }"), "Zero", "links[0].forward.burst"),
        (MINIMAL.replace("latency_ms = 10", "latency_ms = 10\nforward = { burst = { mean_good_ms = 1, mean_bad_ms = 5, loss_good_permille = 0, loss_bad_permille = 1001 } }"), "Permille", "links[0].forward.burst"),
        (MINIMAL.replace("name = \"a\"", "name = \"a\"\nclock = { drift_ppm = -1000000 }"), "Clock", "nodes[0].clock.drift_ppm"),
        (MINIMAL.replace("name = \"a\"", "name = \"a\"\nclock = { sleeps = [{ start_ms = 9, end_ms = 9 }] }"), "Clock", "nodes[0].clock.sleeps"),
        (MINIMAL.replace("name = \"a\"", "name = \"a\"\nclock = { jumps = [{ at_ms = 60001, delta_ms = 1 }] }"), "AfterEnd", "nodes[0].clock.jumps"),
        (with_engine("sync_period_ms = 0"), "Zero", "engine.sync_period_ms"),
        (with_engine("frame_budget_o = 0"), "Zero", "engine.frame_budget_o"),
        (with_engine("sync_period_ms = 10000
sync_period_max_ms = 5000"), "PeriodMaxBelowPeriod", "engine.sync_period_max_ms"),
        (with_engine("sync_period_ms = 10000").replace("name = \"a\"", "name = \"a\"
engine = { sync_period_max_ms = 5000 }"), "PeriodMaxBelowPeriod", "nodes[0].engine.sync_period_max_ms"),
        (with_engine("sync_period_ms = 3000
sync_period_max_ms = 5000").replace("name = \"a\"", "name = \"a\"
engine = { sync_period_ms = 10000 }"), "PeriodMaxBelowPeriod", "nodes[0].engine.sync_period_ms"),
        (MINIMAL.replace("name = \"a\"", "name = \"a\"
engine = { sync_messages_per_tick = 0 }"), "Zero", "nodes[0].engine.sync_messages_per_tick"),
        (MINIMAL.replace("seeds = [1]", "seeds = [1, 2, 1]"), "Duplicate", "seeds[2]"),
        (MINIMAL.replace("latency_ms = 10", "latency_ms = 60001"), "AfterEnd", "links[0].latency_ms"),
        (MINIMAL.replace("duration_ms = 60000", "duration_ms = 100001000"), "TooLarge", "probe_ms"),
        (MINIMAL.replace("latency_ms = 10", "latency_ms = 10
forward = { cross_traffic = { bytes_o = 1000001, period_ms = 1000 } }"), "TooLarge", "links[0].forward.cross_traffic"),
        (MINIMAL.replace("duration_ms = 60000", "duration_ms = 200000").replace("latency_ms = 10", "latency_ms = 10
forward = { cross_traffic = { bytes_o = 10, period_ms = 1 } }"), "TooLarge", "links[0].forward.cross_traffic"),
        (format!("{MINIMAL}{}", write("payload_o = 237
").replace("payload_o = 8
", "")), "TooLarge", "events[0].payload_o"),
        (format!("{}{WRITE}count = 100001
every_ms = 1
", long_minimal()), "TooLarge", "events[0].count"),
        (format!("{}{WRITE}count = 50001
every_ms = 1
{WRITE}count = 50000
every_ms = 1
", long_minimal()), "TooLarge", "events[1].count"),
        (format!("{MINIMAL}{}", cut("5", "zz")), "UnknownLink", "events[0].link"),
        (format!("{MINIMAL}{}{}", cut("5", "bc"), cut("6", "bc")), "AlreadyCut", "events[1].at_ms"),
        (format!("{MINIMAL}{restore}"), "NotCut", "events[0].at_ms"),
        (format!("{MINIMAL}{}", cut("60001", "bc")), "AfterEnd", "events[0].at_ms"),
        (format!("{MINIMAL}{}", write("").replace("\"b\"", "\"zz\"")), "UnknownNode", "events[0].node"),
        (format!("{MINIMAL}{}", write("").replace("node = \"b\"", "node = \"a\"")), "AnchorWrite", "events[0].node"),
        (format!("{MINIMAL}{}", write("").replace("state/track/r1", "order/track/r1")), "OrderClass", "events[0].entity"),
        (format!("{MINIMAL}{}", write("").replace("/t1/c42/state/track/r1", "state")), "Entity", "events[0].entity"),
        (format!("{MINIMAL}{}", write("count = 0\n")), "Zero", "events[0].count"),
        (format!("{MINIMAL}{}", write("count = 2\n")), "Zero", "events[0].every_ms"),
        (format!("{MINIMAL}{}", write("count = 3\nevery_ms = 30000\n")), "AfterEnd", "events[0].count"),
    ];
    for (text, variant, field) in cases {
        let error = parse_err(&text);
        assert!(
            format!("{error:?}").starts_with(variant),
            "{field} : {error:?} au lieu de {variant}"
        );
        assert!(error.to_string().contains(field), "{field} : {error}");
    }
}

#[test]
fn a_count_that_ends_exactly_at_the_duration_is_read() {
    let text = format!("{MINIMAL}{WRITE}count = 3\nevery_ms = 29500\n");
    Scenario::parse(&text).expect("1 000 + 2 x 29 500 = 60 000");
}

#[test]
fn a_rich_scenario_is_read() {
    let text = MINIMAL.replace(
        "latency_ms = 10",
        "latency_ms = 10\nloss_permille = 100\nforward = { rate_bps = 1000, queue_o = 4096, \
         windows = [{ start_ms = 0, end_ms = 9 }, { start_ms = 9, end_ms = 20 }], \
         cross_traffic = { bytes_o = 100, period_ms = 500 } }\n\
         backward = { burst = { mean_good_ms = 100, mean_bad_ms = 20, loss_good_permille = 10, loss_bad_permille = 900 } }",
    );
    let text = text.replace(
        "name = \"a\"",
        "name = \"a\"\nengine = { sync_period_ms = 10000, frame_budget_o = 120 }\n\
         clock = { offset_ms = -5, drift_ppm = 20, jumps = [{ at_ms = 100, delta_ms = 7 }], \
         sleeps = [{ start_ms = 10, end_ms = 20 }, { start_ms = 30, end_ms = 40 }] }",
    );
    Scenario::parse(&text).expect("lu");
}

fn reference_run(seed: u64) -> mx_sim::scenario::Run {
    Scenario::parse(REFERENCE)
        .expect("lu")
        .run(seed)
        .expect("exécution")
}

#[test]
fn the_reference_converges_on_every_seed_of_the_file() {
    let scenario = Scenario::parse(REFERENCE).expect("lu");
    assert!(scenario.seeds().len() >= 10);
    for &seed in scenario.seeds() {
        let outcome = scenario.run(seed).expect("exécution").outcome;
        assert!(outcome.identical_journals, "journaux, graine {seed}");
        assert!(outcome.identical_states, "états, graine {seed}");
        assert!(outcome.converged(), "graine {seed}");
        let operations: Vec<usize> = outcome.nodes.iter().map(|node| node.operations).collect();
        assert_eq!(
            operations,
            [4, 4, 4],
            "2 états et la dernière obs de chaque entité"
        );
    }
}

#[test]
fn the_convergence_time_counts_from_the_reunion_and_stays_within_a_sync_period() {
    let outcome = reference_run(1).outcome;
    assert_eq!(outcome.reunion, Millis(610_000));
    let t = outcome.t_converge.expect("convergé");
    assert!(t.0 > 0 && t.0 <= 30_000, "{t:?}");
    assert_eq!(t.0 % 1_000, 0, "un multiple du pas de mesure");
}

#[test]
fn without_the_reunion_the_outcome_reports_the_gap_and_does_not_judge() {
    let text = REFERENCE.replace(
        "[[events]]
kind = \"restore\"\nat_ms = 610_000\nlink = \"relais-c\"",
        "",
    );
    let outcome = Scenario::parse(&text)
        .expect("lu")
        .run(1)
        .expect("exécution ok malgré l'écart")
        .outcome;
    assert!(!outcome.identical_journals);
    assert!(!outcome.identical_states);
    assert!(!outcome.converged());
    assert_eq!(outcome.t_converge, None);
    assert_eq!(outcome.reunion, Millis(45_000 + 19 * 10_000));
}

#[test]
fn the_same_seed_gives_the_same_trace_and_another_seed_another_one() {
    let lossy = REFERENCE.replace("latency_ms = 20", "latency_ms = 20\nloss_permille = 200");
    let scenario = Scenario::parse(&lossy).expect("lu");
    let first = scenario.run(3).expect("exécution");
    let again = scenario.run(3).expect("exécution");
    assert_eq!(first.simulation.trace(), again.simulation.trace());
    assert_eq!(first.outcome, again.outcome);
    let other = scenario.run(4).expect("exécution");
    assert_ne!(first.simulation.trace(), other.simulation.trace());
}

#[test]
fn bernoulli_loss_shows_in_the_counters_of_the_sender() {
    let lossy = REFERENCE.replace("latency_ms = 20", "latency_ms = 20\nloss_permille = 300");
    let outcome = Scenario::parse(&lossy)
        .expect("lu")
        .run(5)
        .expect("exécution")
        .outcome;
    let lost: u64 = outcome
        .nodes
        .iter()
        .map(|node| node.counts.lost.frames)
        .sum();
    let sent: u64 = outcome
        .nodes
        .iter()
        .map(|node| node.counts.queued.bytes)
        .sum();
    let delivered: u64 = outcome
        .nodes
        .iter()
        .map(|node| node.counts.delivered.bytes)
        .sum();
    assert!(lost >= 2, "{lost}");
    assert!(sent > delivered, "des octets émis n'arrivent pas");
    assert!(outcome
        .nodes
        .iter()
        .all(|node| node.counts.dropped.frames == 0));
}

fn profiled(profile: &str) -> mx_sim::scenario::Outcome {
    let text = REFERENCE.replace(
        "name = \"a-relais\"\na = \"a\"\nb = \"relais\"\nlatency_ms = 20",
        &format!("name = \"a-relais\"\na = \"a\"\nb = \"relais\"\nlatency_ms = 20\n{profile}"),
    );
    Scenario::parse(&text)
        .expect("lu")
        .run(1)
        .expect("exécution")
        .outcome
}

#[test]
fn a_zero_queue_refuses_every_frame_of_that_direction() {
    let outcome = profiled("forward = { rate_bps = 1000, queue_o = 0 }");
    let a = outcome
        .nodes
        .iter()
        .find(|node| node.name.as_str() == "a")
        .expect("a");
    assert!(a.counts.dropped.frames >= 2, "{:?}", a.counts);
    assert_eq!(a.counts.queued.bytes, 0);
    assert!(!outcome.converged());
}

#[test]
fn a_burst_channel_stuck_in_its_bad_state_loses_that_direction() {
    let outcome = profiled(
        "forward = { burst = { mean_good_ms = 1, mean_bad_ms = 1000000000, loss_good_permille = 0, loss_bad_permille = 1000 } }",
    );
    let a = outcome
        .nodes
        .iter()
        .find(|node| node.name.as_str() == "a")
        .expect("a");
    assert!(a.counts.lost.frames >= 2, "{:?}", a.counts);
    assert!(!outcome.converged());
}

#[test]
fn a_window_that_closes_loses_the_frames_sent_after_it() {
    let outcome = profiled("forward = { windows = [{ start_ms = 0, end_ms = 15000 }] }");
    let a = outcome
        .nodes
        .iter()
        .find(|node| node.name.as_str() == "a")
        .expect("a");
    assert!(a.counts.lost.frames >= 1, "{:?}", a.counts);
    assert!(!outcome.converged());
}

#[test]
fn a_write_by_a_sleeping_node_is_refused_by_the_simulator() {
    let text = REFERENCE.replace(
        "name = \"a\"",
        "name = \"a\"\nclock = { sleeps = [{ start_ms = 15000, end_ms = 25000 }] }",
    );
    let error = Scenario::parse(&text)
        .expect("lu")
        .run(1)
        .expect_err("a dort à 20 s");
    assert!(
        matches!(error, RunError::Sim(SimError::Asleep(1))),
        "{error:?}"
    );
}

#[test]
fn the_limits_themselves_are_accepted() {
    let longest = MINIMAL.replace("duration_ms = 60000", "duration_ms = 86400000");
    Scenario::parse(&longest).expect("24 h à 1 s de sonde");
    let payload = format!(
        "{MINIMAL}{}",
        WRITE.replace("payload_o = 8", "payload_o = 236")
    );
    Scenario::parse(&payload).expect("charge utile maximale");
    let writes = format!(
        "{}{WRITE}count = 50000
every_ms = 1
{WRITE}count = 50000
every_ms = 1
",
        long_minimal()
    );
    Scenario::parse(&writes).expect("100 000 écritures");
    let cross = long_minimal().replace(
        "latency_ms = 10",
        "latency_ms = 10
forward = { cross_traffic = { bytes_o = 1000000, period_ms = 2 } }",
    );
    Scenario::parse(&cross).expect("100 000 trames concurrentes");
    let equal = with_engine(
        "sync_period_ms = 5000
sync_period_max_ms = 5000",
    );
    Scenario::parse(&equal).expect("plafond égal à la période");
    Scenario::parse(&MINIMAL.replace("latency_ms = 10", "latency_ms = 60000"))
        .expect("latence égale à la durée");
}

/// Trames émises sur S2, graine 1, avec `settings` ajoutés à la section `[engine]`.
fn frames_of_s2(settings: &str) -> u64 {
    let text = include_str!("../scenarios/S2-perte-30pct-burst.toml");
    assert!(text.contains("[engine]\n"));
    let text = text.replace("[engine]\n", &format!("[engine]\n{settings}"));
    let run = Scenario::parse(&text)
        .expect("lu")
        .run(1)
        .expect("exécution");
    run.outcome
        .nodes
        .iter()
        .map(|node| node.counts.emitted.frames)
        .sum()
}

#[test]
fn each_resend_setting_of_a_scenario_changes_what_is_sent() {
    let default = frames_of_s2("");
    assert_eq!(
        frames_of_s2("sync_resend_min_ms = 500\nsync_resend_max_backoff = 4\n"),
        default,
        "les défauts écrits"
    );
    assert_ne!(frames_of_s2("sync_resend_min_ms = 60000\n"), default);
    assert_ne!(frames_of_s2("sync_resend_max_backoff = 1\n"), default);
}

#[test]
fn a_null_resend_setting_of_a_scenario_is_refused_with_its_field() {
    for field in ["sync_resend_min_ms", "sync_resend_max_backoff"] {
        let error = parse_err(&with_engine(&format!("{field} = 0")));
        assert!(format!("{error:?}").starts_with("Zero"), "{error:?}");
        assert!(
            error.to_string().contains(&format!("engine.{field}")),
            "{error}"
        );
    }
}
