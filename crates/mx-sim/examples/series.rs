//! Rejoue un scénario TOML sur toutes ses graines, avec le plafond `sync_messages_per_tick` du
//! fichier puis avec un plafond non limitant, et affiche par graine puis en résumé : graines
//! convergées, `t_converge` (médiane et maximum parmi les convergées), octets émis, trames
//! perdues et refusées, compteurs d'énergie sommés sur les nœuds.
//!
//! `cargo run --release -p mx-sim --example series -- crates/mx-sim/scenarios/S1-partition-10m-1kbps.toml`

use std::num::NonZeroUsize;
use std::process::ExitCode;

use mx_sim::scenario::Scenario;

const UNLIMITED: usize = 100_000;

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
    let unlimited =
        NonZeroUsize::new(UNLIMITED).map(|cap| scenario.clone().with_sync_messages_per_tick(cap));
    for (label, series) in [
        ("plafond du fichier", Some(scenario.clone())),
        ("plafond 100000", unlimited),
    ] {
        let Some(series) = series else { continue };
        println!("== {} : {label}", series.name());
        if let Err(error) = report(&series) {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

fn report(scenario: &Scenario) -> Result<(), mx_sim::scenario::RunError> {
    let mut times = Vec::new();
    let mut converged = 0_usize;
    let mut emitted = Vec::new();
    for &seed in scenario.seeds() {
        let run = scenario.run(seed)?;
        let outcome = &run.outcome;
        let bytes: u64 = outcome.nodes.iter().map(|n| n.counts.emitted.bytes).sum();
        let lost: u64 = outcome.nodes.iter().map(|n| n.counts.lost.frames).sum();
        let dropped: u64 = outcome.nodes.iter().map(|n| n.counts.dropped.frames).sum();
        let (mut tx, mut frames, mut verify, mut signs) = (0, 0, 0, 0);
        for node in 0..outcome.nodes.len() {
            if let Some(energy) = run.simulation.energy(node) {
                tx += energy.bytes_tx;
                frames += energy.frames_tx;
                verify += energy.verify_strict;
                signs += energy.ed25519_signs;
            }
        }
        let t = outcome.t_converge.map(|t| t.0);
        println!(
            "seed {seed} convergée {} t_converge_ms {t:?} octets_émis {bytes} perdues {lost} refusées {dropped} \
             énergie bytes_tx {tx} frames_tx {frames} verify_strict {verify} signs {signs}",
            outcome.converged()
        );
        converged += usize::from(outcome.converged());
        times.extend(t);
        emitted.push(bytes);
    }
    times.sort_unstable();
    emitted.sort_unstable();
    let median = |values: &[u64]| values.get(values.len() / 2).copied();
    println!(
        "résumé : convergées {converged}/{} t_converge_ms médiane {:?} max {:?} octets_émis médiane {:?}",
        scenario.seeds().len(),
        median(&times),
        times.last(),
        median(&emitted)
    );
    Ok(())
}
