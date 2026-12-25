//! Chiffre clé n° 2 sous perte, dans le moteur réel : `Range` contre `NaiveHeads` (et `NaiveIds`),
//! deux nœuds a et c reliés par un lien à 9,6 kbit/s, journaux préchargés de `N` opérations
//! indépendantes communes, plus `d x N` opérations propres à chaque nœud (récentes ou
//! éparpillées), puis un lien qui perd des trames. Une ligne par exécution (`cle2 ...`), puis une
//! ligne par cellule et par grandeur (`<cellule> <méthode> <grandeur> : médiane x p99 y`).
//!
//! Variables : `MX_N` (10000), `MX_SEEDS` (nombre de graines, 1..=n ; 25), `MX_METHODS`
//! (`Range,NaiveHeads`), `MX_GAPS` (`recents,eparpilles` ; `uncote` : un seul nœud a écrit, écart récent contigu), `MX_PERMILLES` (écarts en pour mille :
//! `1,10,100`), `MX_LOSSES` (`burst30,bernoulli10`), `MX_DURATION_S` (21600), `MX_PROBE_MS`
//! (5000), `MX_THREADS` (6 graines en parallèle), `MX_CAP` (`defaut` ou `libre` : plafond `sync_messages_per_tick` du moteur, 100000
//! pour `libre`).
//!
//! `cargo run --release -p mx-sim --example cle2_perte`

use std::num::NonZeroUsize;
use std::process::ExitCode;

use mx_core::Millis;
use mx_sim::preload::{Gaps, Plan};
use mx_sim::scenario::{RunError, Scenario};
use mx_sim::ReconcilerKind;

const UNLIMITED: usize = 100_000;

fn var(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

fn number(name: &str, default: u64) -> u64 {
    var(name, &default.to_string()).parse().unwrap_or(default)
}

fn direction(loss: &str) -> Option<&'static str> {
    match loss {
        "burst30" => Some(
            "{ rate_bps = 9_600, queue_o = 4_096, burst = { mean_good_ms = 6_000, mean_bad_ms = 2_000, loss_good_permille = 100, loss_bad_permille = 900 } }",
        ),
        "bernoulli10" | "aucune" => Some("{ rate_bps = 9_600, queue_o = 4_096 }"),
        _ => None,
    }
}

fn scenario_text(loss: &str, seeds: u64, duration_s: u64, probe_ms: u64) -> Option<String> {
    let dir = direction(loss)?;
    let permille = if loss == "bernoulli10" { 100 } else { 0 };
    let seed_list: Vec<String> = (1..=seeds).map(|s| s.to_string()).collect();
    let link = |name: &str, a: &str, b: &str| {
        format!(
            "[[links]]\nname = \"{name}\"\na = \"{a}\"\nb = \"{b}\"\nlatency_ms = 50\nloss_permille = {permille}\nforward = {dir}\nbackward = {dir}\n"
        )
    };
    Some(format!(
        "format_version = 1\nname = \"cle2-{loss}\"\nseeds = [{}]\nduration_ms = {}\nprobe_ms = {probe_ms}\n\n[engine]\nreconcile = true\nsync_period_ms = 30_000\n\n[[nodes]]\nname = \"relais\"\n[[nodes]]\nname = \"a\"\n[[nodes]]\nname = \"c\"\n\n{}\n{}",
        seed_list.join(", "),
        duration_s * 1000,
        link("a-relais", "a", "relais"),
        link("relais-c", "relais", "c"),
    ))
}

fn kind(name: &str) -> Option<ReconcilerKind> {
    match name {
        "Range" => Some(ReconcilerKind::Range),
        "NaiveHeads" => Some(ReconcilerKind::NaiveHeads),
        "NaiveIds" => Some(ReconcilerKind::NaiveIds),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct Row {
    converged: bool,
    t_ms: Option<u64>,
    bytes: u64,
    frames: u64,
    lost: u64,
    dropped: u64,
    energy: [u64; 4],
    journals: [usize; 3],
    /// Octets émis entre la convergence et la fin de l'exécution (0 sans convergence).
    after: u64,
}

fn measure(scenario: &Scenario, seed: u64) -> Result<Row, RunError> {
    let run = scenario.run(seed)?;
    let outcome = &run.outcome;
    let mut row = Row {
        converged: outcome.t_converge.is_some(),
        t_ms: outcome.t_converge.map(|t| t.0),
        bytes: 0,
        frames: 0,
        lost: 0,
        dropped: 0,
        energy: [0; 4],
        journals: [0; 3],
        after: 0,
    };
    for (slot, node) in row.journals.iter_mut().zip(&outcome.nodes) {
        *slot = node.operations;
    }
    let end: u64 = outcome.nodes.iter().map(|n| n.counts.emitted.bytes).sum();
    match &outcome.at_convergence {
        Some(at) => {
            for counts in &at.counts {
                row.bytes += counts.emitted.bytes;
                row.frames += counts.emitted.frames;
                row.lost += counts.lost.frames;
                row.dropped += counts.dropped.frames;
            }
            for energy in &at.energy {
                row.energy[0] += energy.bytes_tx;
                row.energy[1] += energy.frames_tx;
                row.energy[2] += energy.verify_strict;
                row.energy[3] += energy.ed25519_signs;
            }
            row.after = end.saturating_sub(row.bytes);
        }
        None => {
            for node in &outcome.nodes {
                row.bytes += node.counts.emitted.bytes;
                row.frames += node.counts.emitted.frames;
                row.lost += node.counts.lost.frames;
                row.dropped += node.counts.dropped.frames;
            }
            for node in 0..outcome.nodes.len() {
                if let Some(energy) = run.simulation.energy(node) {
                    row.energy[0] += energy.bytes_tx;
                    row.energy[1] += energy.frames_tx;
                    row.energy[2] += energy.verify_strict;
                    row.energy[3] += energy.ed25519_signs;
                }
            }
        }
    }
    Ok(row)
}

/// Médiane (rang `n / 2`, exacte pour `n` impair) et p99 (rang le plus proche ; maximum sous 100
/// valeurs). `None` compte comme infini : une exécution non convergée n'est jamais écartée.
fn quantiles(mut values: Vec<Option<u64>>) -> (String, String) {
    values.sort_by_key(|v| v.unwrap_or(u64::MAX));
    let n = values.len();
    let show = |v: Option<u64>| v.map_or_else(|| "inf".to_owned(), |v| v.to_string());
    let med = values.get(n / 2).copied().flatten();
    let rank = ((n * 99).div_ceil(100))
        .saturating_sub(1)
        .min(n.saturating_sub(1));
    let p99 = values.get(rank).copied().flatten();
    (show(med), show(p99))
}

fn main() -> ExitCode {
    let n = number("MX_N", 10_000);
    let seeds = number("MX_SEEDS", 25);
    let duration = number("MX_DURATION_S", 21_600);
    let probe = number("MX_PROBE_MS", 5_000);
    let methods = var("MX_METHODS", "Range,NaiveHeads");
    let gaps = var("MX_GAPS", "recents,eparpilles");
    let permilles = var("MX_PERMILLES", "1,10,100");
    let losses = var("MX_LOSSES", "burst30,bernoulli10");
    let cap = var("MX_CAP", "defaut");
    let tail_s = number("MX_TAIL_S", 600);
    let threads = usize::try_from(number("MX_THREADS", 6)).unwrap_or(1).max(1);
    let ids: Vec<u64> = (1..=seeds).collect();
    for loss in losses.split(',') {
        for gap in gaps.split(',') {
            for permille in permilles.split(',') {
                let Ok(permille) = permille.parse::<u64>() else {
                    eprintln!("MX_PERMILLES : {permille}");
                    return ExitCode::FAILURE;
                };
                let own = usize::try_from(n * permille / 1000).unwrap_or(0);
                let plan = Plan::new(
                    usize::try_from(n).unwrap_or(0),
                    own,
                    match gap {
                        "recents" => Gaps::Recent,
                        "uncote" => Gaps::RecentOneSide,
                        _ => Gaps::Scattered,
                    },
                    1,
                    2,
                );
                let Some(text) = scenario_text(loss, seeds, duration, probe) else {
                    eprintln!("MX_LOSSES : {loss}");
                    return ExitCode::FAILURE;
                };
                let base = match Scenario::parse(&text) {
                    Ok(scenario) => scenario.with_preload(plan),
                    Err(error) => {
                        eprintln!("scénario : {error}");
                        return ExitCode::FAILURE;
                    }
                };
                let base = if cap == "libre" {
                    NonZeroUsize::new(UNLIMITED)
                        .map_or(base.clone(), |c| base.with_sync_messages_per_tick(c))
                } else {
                    base
                };
                let cell = format!(
                    "cle2 n={n} d={}% {gap} perte={loss} plafond={cap} graines={seeds}",
                    permille as f64 / 10.0
                );
                for name in methods.split(',') {
                    let Some(reconciler) = kind(name) else {
                        eprintln!("MX_METHODS : {name}");
                        return ExitCode::FAILURE;
                    };
                    let scenario = base
                        .clone()
                        .with_reconciler(reconciler)
                        .with_tail(Millis(tail_s * 1000));
                    let mut rows = Vec::new();
                    for chunk in ids.chunks(threads) {
                        let results: Vec<Result<Row, RunError>> = std::thread::scope(|scope| {
                            let handles: Vec<_> = chunk
                                .iter()
                                .map(|&seed| {
                                    let scenario = &scenario;
                                    scope.spawn(move || measure(scenario, seed))
                                })
                                .collect();
                            handles
                                .into_iter()
                                .map(|handle| {
                                    handle.join().unwrap_or(Err(RunError::Sim(
                                        mx_sim::SimError::InvalidPreload,
                                    )))
                                })
                                .collect()
                        });
                        for (&seed, result) in chunk.iter().zip(results) {
                            match result {
                                Ok(row) => {
                                    println!(
                                        "{cell} {name} graine {seed} convergee {} t_converge_ms {:?} octets {} trames {} perdues {} refusees {} energie bytes_tx {} frames_tx {} verify_strict {} signs {} journaux {} {} {} octets_apres {}",
                                        row.converged, row.t_ms, row.bytes, row.frames, row.lost, row.dropped,
                                        row.energy[0], row.energy[1], row.energy[2], row.energy[3], row.journals[0], row.journals[1], row.journals[2], row.after
                                    );
                                    rows.push(row);
                                }
                                Err(error) => {
                                    eprintln!("{cell} {name} graine {seed} : {error}");
                                    return ExitCode::FAILURE;
                                }
                            }
                        }
                    }
                    let ok = rows.iter().filter(|r| r.converged).count();
                    let tail = format!(
                        "(graines {}, convergees {ok}, p99 = maximum si graines < 100)",
                        rows.len()
                    );
                    let (m, p) = quantiles(
                        rows.iter()
                            .map(|r| if r.converged { r.t_ms } else { None })
                            .collect(),
                    );
                    println!("{cell} {name} t_converge_ms : médiane {m} p99 {p} {tail}");
                    let columns: [(&str, Vec<Option<u64>>); 9] = [
                        ("octets", rows.iter().map(|r| Some(r.bytes)).collect()),
                        ("trames", rows.iter().map(|r| Some(r.frames)).collect()),
                        ("perdues", rows.iter().map(|r| Some(r.lost)).collect()),
                        ("refusees", rows.iter().map(|r| Some(r.dropped)).collect()),
                        ("bytes_tx", rows.iter().map(|r| Some(r.energy[0])).collect()),
                        (
                            "frames_tx",
                            rows.iter().map(|r| Some(r.energy[1])).collect(),
                        ),
                        (
                            "verify_strict",
                            rows.iter().map(|r| Some(r.energy[2])).collect(),
                        ),
                        ("signs", rows.iter().map(|r| Some(r.energy[3])).collect()),
                        (
                            "octets_apres",
                            rows.iter()
                                .filter(|r| r.converged)
                                .map(|r| Some(r.after))
                                .collect(),
                        ),
                    ];
                    for (label, values) in columns {
                        let (m, p) = quantiles(values);
                        println!("{cell} {name} {label} : médiane {m} p99 {p} {tail}");
                    }
                }
            }
        }
    }
    ExitCode::SUCCESS
}
