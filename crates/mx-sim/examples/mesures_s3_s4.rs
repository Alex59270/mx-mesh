//! S3 (compromission puis révocation) et S4 (perte définitive d'un nœud) sur les graines 1 à
//! 30 : convergence, octets émis et opérations perdues.
//!
//! `cargo run --release -p mx-sim --example mesures_s3_s4`

#[path = "util/graines.rs"]
mod graines;
#[path = "util/quantiles.rs"]
mod quantiles;

use std::collections::BTreeSet;

use mx_core::{OpId, PublicKey};
use mx_ports::Store;
use mx_sim::scenario::{Run, Scenario};
use mx_sim::{Simulation, TraceEntry, START};
use quantiles::{quantiles, tail};

const S3: &str = include_str!("../scenarios/S3-compromission-revocation.toml");
const S4: &str = include_str!("../scenarios/S4-perte-noeud-garde.toml");

const SEEDS: u64 = 30;
/// L'écriture honnête de S3 posée sur une écriture que la révocation retire.
const WRITE_ON_TOP: &str = r#"[[events]]
kind = "write"
at_ms = 130_000
node = "a"
entity = "/t1/c42/state/track/shared"
priority = "routine"
payload_o = 16
"#;
/// Une observation de `c` datée d'avant l'horizon, à ajouter à S3.
const OLDER_OBSERVATION: &str = r#"
[[events]]
kind = "write"
at_ms = 40_000
node = "c"
entity = "/t1/c42/obs/track/o1"
priority = "routine"
payload_o = 12
"#;
const REVOKED_AT_MS: u64 = 200_000;

struct Measure {
    t_converge: Option<u64>,
    bytes: u64,
    /// Opérations perdues ou gardées, dans l'ordre des intitulés du scénario.
    operations: Vec<u64>,
    /// Temps entre la révocation et le dernier retrait publié.
    withdrawal: Option<u64>,
}

fn held(sim: &Simulation, node: usize, op: &OpId) -> bool {
    let store = sim.engine(node).expect("nœud").store();
    store.get(op).expect("journal").is_some()
}

fn authored(sim: &Simulation, node: usize, author: PublicKey) -> BTreeSet<OpId> {
    let store = sim.engine(node).expect("nœud").store();
    store
        .sync_keys(None, usize::MAX)
        .expect("journal")
        .into_iter()
        .map(|key| key.id)
        .filter(|id| {
            let op = store.get(id).expect("journal").expect("détenue");
            op.op().author() == author
        })
        .collect()
}

fn count(ops: &BTreeSet<OpId>, keep: impl Fn(&OpId) -> bool) -> u64 {
    u64::try_from(ops.iter().filter(|op| keep(op)).count()).expect("compte")
}

fn common(run: &Run, operations: Vec<u64>, withdrawal: Option<u64>) -> Measure {
    Measure {
        t_converge: run.outcome.t_converge.map(|t| t.0),
        bytes: run
            .outcome
            .nodes
            .iter()
            .map(|node| node.counts.emitted.bytes)
            .sum(),
        operations,
        withdrawal,
    }
}

/// Écritures honnêtes de `a` : faites, et absentes d'au moins un nœud honnête.
fn s3(run: &Run) -> Measure {
    let sim = &run.simulation;
    let ours = authored(sim, 2, sim.key(2).expect("a"));
    let missing = count(&ours, |op| !(0..4).all(|node| held(sim, node, op)));
    let withdrawal = sim
        .trace()
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Retracted { at, node, .. } if *node < 4 => Some(at.0 - START.0),
            _ => None,
        })
        .max()
        .map(|at| at - REVOKED_AT_MS);
    let made = count(&ours, |_| true);
    common(run, vec![made, missing], withdrawal)
}

/// Écritures de `t`, perdu : sécurisées, sécurisées et perdues, non sécurisées et perdues, non
/// sécurisées et gardées par un survivant.
fn s4(run: &Run) -> Measure {
    let sim = &run.simulation;
    let ours = authored(sim, 4, sim.key(4).expect("t"));
    let engine = sim.engine(4).expect("t");
    let kept = |op: &OpId| (0..4).any(|node| held(sim, node, op));
    let operations = vec![
        count(&ours, |op| engine.is_secured(op)),
        count(&ours, |op| engine.is_secured(op) && !kept(op)),
        count(&ours, |op| !engine.is_secured(op) && !kept(op)),
        count(&ours, |op| !engine.is_secured(op) && kept(op)),
    ];
    common(run, operations, None)
}

fn report(name: &str, text: &str, labels: &[&str], measure: fn(&Run) -> Measure) {
    let scenario = Scenario::parse(text).expect("lu");
    let runs = graines::map(SEEDS, |seed| {
        measure(&scenario.run(seed).expect("exécution"))
    });
    let failed: Vec<usize> = (1..)
        .zip(&runs)
        .filter(|(_, run)| run.t_converge.is_none())
        .map(|(seed, _)| seed)
        .collect();
    let tail = tail(runs.len(), runs.len() - failed.len());
    println!("== {name}");
    println!("graines sans accord : {failed:?}");
    let (median, p99) = quantiles(runs.iter().map(|run| run.t_converge).collect());
    println!("t_converge (ms) : mediane {median}, p99 {p99} {tail}");
    let (median, p99) = quantiles(runs.iter().map(|run| Some(run.bytes)).collect());
    println!("octets emis : mediane {median}, p99 {p99}");
    for (index, label) in labels.iter().enumerate() {
        let values: Vec<u64> = runs.iter().map(|run| run.operations[index]).collect();
        let total: u64 = values.iter().sum();
        let (median, p99) = quantiles(values.into_iter().map(Some).collect());
        println!("{label} : mediane {median}, p99 {p99}, total {total}");
    }
    let withdrawals: Vec<Option<u64>> = runs.iter().map(|run| run.withdrawal).collect();
    if withdrawals.iter().any(Option::is_some) {
        let (median, p99) = quantiles(withdrawals);
        println!("dernier retrait apres la revocation (ms) : mediane {median}, p99 {p99}");
    }
}

fn main() {
    assert!(S3.contains(WRITE_ON_TOP) && S4.contains("[custody]"));
    let s3_labels = [
        "ecritures honnetes de a",
        "dont absentes d'un noeud honnete",
    ];
    report("S3", S3, &s3_labels, s3);
    report(
        "S3 sans l'ecriture posee sur une ecriture retiree",
        &S3.replace(WRITE_ON_TOP, ""),
        &s3_labels,
        s3,
    );
    report(
        "S3 sans cette ecriture, avec une observation d'avant l'horizon",
        &format!("{}{OLDER_OBSERVATION}", S3.replace(WRITE_ON_TOP, "")),
        &s3_labels,
        s3,
    );
    let s4_labels = [
        "securisees a la perte",
        "securisees et perdues",
        "non securisees et perdues",
        "non securisees et gardees",
    ];
    report("S4, k = 2", S4, &s4_labels, s4);
    let (head, rest) = S4.split_once("[custody]").expect("garde");
    let (_, nodes) = rest.split_once("[[nodes]]").expect("noeuds");
    report(
        "S4 sans garde",
        &format!("{head}[[nodes]]{nodes}"),
        &s4_labels,
        s4,
    );
}
