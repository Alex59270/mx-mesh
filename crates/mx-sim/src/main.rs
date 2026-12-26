//! `mx-sim <scénario.toml> [--seed <n>] [--trace <fichier.ndjson>]`.
#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::PathBuf;

use mx_sim::scenario::{Outcome, Scenario};

const USAGE: &str = "usage : mx-sim <scénario.toml> [--seed <n>] [--trace <fichier.ndjson>]";

/// Message d'échec : rendu tel quel par `main`, qui sort alors avec le code 1.
struct Failure(String);

impl fmt::Debug for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

struct Args {
    scenario: PathBuf,
    seed: Option<u64>,
    trace: Option<PathBuf>,
}

fn args(mut raw: impl Iterator<Item = OsString>) -> Result<Args, Failure> {
    let mut scenario = None;
    let mut seed = None;
    let mut trace = None;
    while let Some(arg) = raw.next() {
        let mut value = |name: &str| {
            raw.next()
                .ok_or_else(|| Failure(format!("{name} : valeur attendue")))
        };
        match arg.to_str() {
            Some("--seed") => {
                let text = value("--seed")?;
                let parsed = text.to_str().and_then(|text| text.parse().ok());
                seed = Some(parsed.ok_or_else(|| {
                    Failure(format!("graine illisible : {}", text.to_string_lossy()))
                })?);
            }
            Some("--trace") => trace = Some(PathBuf::from(value("--trace")?)),
            Some(text) if text.starts_with("--") => {
                return Err(Failure(format!("argument inconnu : {text}")));
            }
            _ if scenario.is_none() => scenario = Some(PathBuf::from(arg)),
            _ => {
                return Err(Failure(format!(
                    "argument inconnu : {}",
                    arg.to_string_lossy()
                )));
            }
        }
    }
    Ok(Args {
        scenario: scenario.ok_or_else(|| Failure(USAGE.to_owned()))?,
        seed,
        trace,
    })
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "oui"
    } else {
        "non"
    }
}

fn summary(out: &mut impl Write, scenario: &Scenario, outcome: &Outcome) -> io::Result<()> {
    writeln!(out, "{}, graine {}", scenario.name(), outcome.seed)?;
    match outcome.t_converge {
        Some(t) => writeln!(out, "t_converge : {} ms", t.0)?,
        None => writeln!(out, "t_converge : aucun accord")?,
    }
    writeln!(
        out,
        "journaux identiques : {}",
        yes_no(outcome.identical_journals)
    )?;
    writeln!(
        out,
        "états identiques : {}",
        yes_no(outcome.identical_states)
    )
}

fn main() -> Result<(), Failure> {
    let args = args(std::env::args_os().skip(1))?;
    let path = args.scenario.display();
    let text = fs::read_to_string(&args.scenario)
        .map_err(|error| Failure(format!("lecture de {path} : {error}")))?;
    let scenario = Scenario::parse(&text).map_err(|error| Failure(format!("{path} : {error}")))?;
    let seed = args
        .seed
        .or_else(|| scenario.seeds().first().copied())
        .ok_or_else(|| Failure(format!("{path} : aucune graine")))?;
    let run = match &args.trace {
        Some(trace) => {
            let failed = |error: &dyn fmt::Display| {
                Failure(format!("{path}, trace {} : {error}", trace.display()))
            };
            let file = File::create(trace).map_err(|error| failed(&error))?;
            scenario
                .run_traced(seed, file)
                .map_err(|error| failed(&error))?
        }
        None => scenario
            .run(seed)
            .map_err(|error| Failure(format!("{path} : {error}")))?,
    };
    summary(&mut io::stdout().lock(), &scenario, &run.outcome)
        .map_err(|error| Failure(format!("sortie : {error}")))
}
