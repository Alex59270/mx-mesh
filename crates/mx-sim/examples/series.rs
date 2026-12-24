//! Rejoue un scénario TOML sur toutes ses graines, pour chaque réconciliation de `MX_METHODS`
//! (`Range,NaiveHeads` par défaut), avec le plafond `sync_messages_per_tick` du fichier puis avec
//! un plafond non limitant. Une ligne par graine, puis une ligne par grandeur et par série
//! (`<série> <grandeur> : médiane x p99 y`) : graines convergées, `t_converge` (non convergée =
//! `inf`), octets émis, trames perdues et refusées, les 4 compteurs d'énergie sommés sur les
//! nœuds, en fin d'exécution (bruts) et au premier accord (`conv_`).
//!
//! Avec moins de 100 graines, p99 est le maximum. La médiane est le rang `n / 2` des valeurs
//! triées (exacte pour `n` impair, le rang supérieur pour `n` pair).
//!
//! `cargo run --release -p mx-sim --example series -- crates/mx-sim/scenarios/S1-partition-10m-1kbps.toml`

use std::num::NonZeroUsize;
use std::process::ExitCode;

use mx_sim::scenario::{RunError, Scenario};
use mx_sim::ReconcilerKind;

const UNLIMITED: usize = 100_000;

struct Row {
    converged: bool,
    t_ms: Option<u64>,
    emitted: u64,
    lost: u64,
    dropped: u64,
    energy: [u64; 4],
    at_convergence: Option<[u64; 4]>,
}

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage : series <scénario.toml>");
        return ExitCode::FAILURE;
    };
    let scenario = match std::fs::read_to_string(&path)
        .map_err(|error| error.to_string())
        .and_then(|text| Scenario::parse(&text).map_err(|error| error.to_string()))
    {
        Ok(scenario) => scenario,
        Err(error) => {
            eprintln!("{path} : {error}");
            return ExitCode::FAILURE;
        }
    };
    let methods = std::env::var("MX_METHODS").unwrap_or_else(|_| "Range,NaiveHeads".to_owned());
    let unlimited =
        NonZeroUsize::new(UNLIMITED).map(|cap| scenario.clone().with_sync_messages_per_tick(cap));
    for name in methods.split(',') {
        let kind = match name {
            "Range" => ReconcilerKind::Range,
            "NaiveHeads" => ReconcilerKind::NaiveHeads,
            "NaiveIds" => ReconcilerKind::NaiveIds,
            _ => {
                eprintln!("MX_METHODS : {name}");
                return ExitCode::FAILURE;
            }
        };
        for (label, series) in [
            ("plafond du fichier", Some(scenario.clone())),
            ("plafond 100000", unlimited.clone()),
        ] {
            let Some(series) = series else { continue };
            let series = series.with_reconciler(kind);
            let head = format!("{} {name} {label}", series.name());
            if let Err(error) = report(&series, &head) {
                eprintln!("{head} : {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}

fn run_one(scenario: &Scenario, seed: u64) -> Result<Row, RunError> {
    let run = scenario.run(seed)?;
    let outcome = &run.outcome;
    let mut energy = [0_u64; 4];
    for node in 0..outcome.nodes.len() {
        if let Some(e) = run.simulation.energy(node) {
            energy[0] += e.bytes_tx;
            energy[1] += e.frames_tx;
            energy[2] += e.verify_strict;
            energy[3] += e.ed25519_signs;
        }
    }
    let at_convergence = outcome.at_convergence.as_ref().map(|at| {
        let mut sum = [0_u64; 4];
        for e in &at.energy {
            sum[0] += e.bytes_tx;
            sum[1] += e.frames_tx;
            sum[2] += e.verify_strict;
            sum[3] += e.ed25519_signs;
        }
        sum
    });
    Ok(Row {
        converged: outcome.converged(),
        t_ms: outcome.t_converge.map(|t| t.0),
        emitted: outcome.nodes.iter().map(|n| n.counts.emitted.bytes).sum(),
        lost: outcome.nodes.iter().map(|n| n.counts.lost.frames).sum(),
        dropped: outcome.nodes.iter().map(|n| n.counts.dropped.frames).sum(),
        energy,
        at_convergence,
    })
}

fn quantiles(mut values: Vec<Option<u64>>) -> (String, String) {
    values.sort_by_key(|v| v.unwrap_or(u64::MAX));
    let n = values.len();
    let show = |v: Option<u64>| v.map_or_else(|| "inf".to_owned(), |v| v.to_string());
    let med = values.get(n / 2).copied().flatten();
    let rank = (n * 99)
        .div_ceil(100)
        .saturating_sub(1)
        .min(n.saturating_sub(1));
    (show(med), show(values.get(rank).copied().flatten()))
}

fn report(scenario: &Scenario, head: &str) -> Result<(), RunError> {
    let mut rows = Vec::new();
    for &seed in scenario.seeds() {
        let row = run_one(scenario, seed)?;
        println!(
            "{head} graine {seed} convergee {} t_converge_ms {:?} octets_emis {} perdues {} refusees {} energie bytes_tx {} frames_tx {} verify_strict {} signs {}",
            row.converged, row.t_ms, row.emitted, row.lost, row.dropped,
            row.energy[0], row.energy[1], row.energy[2], row.energy[3]
        );
        rows.push(row);
    }
    let converged = rows.iter().filter(|r| r.converged).count();
    let tail = format!(
        "(graines {}, convergees {converged}, p99 = maximum)",
        rows.len()
    );
    let (m, p) = quantiles(
        rows.iter()
            .map(|r| if r.converged { r.t_ms } else { None })
            .collect(),
    );
    println!("{head} t_converge_ms : médiane {m} p99 {p} {tail}");
    let simple: [(&str, Vec<Option<u64>>); 7] = [
        (
            "octets_emis",
            rows.iter().map(|r| Some(r.emitted)).collect(),
        ),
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
    ];
    for (label, values) in simple {
        let (m, p) = quantiles(values);
        println!("{head} {label} : médiane {m} p99 {p} {tail}");
    }
    for (index, label) in [
        "conv_bytes_tx",
        "conv_frames_tx",
        "conv_verify_strict",
        "conv_signs",
    ]
    .into_iter()
    .enumerate()
    {
        let values: Vec<Option<u64>> = rows
            .iter()
            .filter_map(|r| r.at_convergence.map(|e| e.get(index).copied()))
            .collect();
        let (m, p) = quantiles(values);
        println!("{head} {label} : médiane {m} p99 {p} {tail}");
    }
    Ok(())
}
