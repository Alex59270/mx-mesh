//! Les deux profils Meshtastic : convergence, occupation du canal et quota par nœud. Chacun est
//! suivi d'une référence : la même charge, les mêmes pertes et les mêmes réglages sur des liens
//! ordinaires à [`REFERENCE_BPS`], sans radio, avec un budget de trame de [`REFERENCE_BUDGET_O`].
//!
//! `cargo run --release -p mx-sim --example mesures_meshtastic`. Variable : `MX_SEEDS` (30).

#[path = "util/graines.rs"]
mod graines;
#[path = "util/quantiles.rs"]
mod quantiles;

use mx_sim::scenario::{Outcome, Scenario};
use mx_sim::{TraceEntry, WireCounts};
use mx_transport_sim::{RadioUsage, QUOTA_PER_HOUR};

use quantiles::{quantiles, tail};

const PROFILES: [&str; 2] = [
    include_str!("../scenarios/meshtastic-shortfast.toml"),
    include_str!("../scenarios/meshtastic-longfast.toml"),
];
const NODES: [&str; 4] = ["admin", "relais", "a", "c"];
const REFERENCE_BPS: u64 = 9_600;
const REFERENCE_BUDGET_O: usize = 1_200;

/// Le scénario privé de sa radio : un débit par sens et un budget de trame plus grand.
fn reference(text: &str) -> String {
    let start = text.find("[[channels]]").expect("canal déclaré");
    let end = text.find("[[nodes]]").expect("nœuds");
    let mut plain = format!("{}{}", &text[..start], &text[end..]);
    for (from, to) in [
        ("channel = \"radio\"\n", String::new()),
        ("queue_o", format!("rate_bps = {REFERENCE_BPS}, queue_o")),
        (
            "[engine]\n",
            format!("[engine]\nframe_budget_o = {REFERENCE_BUDGET_O}\n"),
        ),
    ] {
        assert!(plain.contains(from), "{from}");
        plain = plain.replace(from, &to);
    }
    plain
}

struct Row {
    outcome: Outcome,
    /// Vide sur la référence.
    usage: Vec<RadioUsage>,
    longest_frame: usize,
}

fn main() {
    let seeds: u64 = std::env::var("MX_SEEDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(30);
    for text in PROFILES {
        let radio = Scenario::parse(text).expect("valide");
        measure(&radio, radio.name(), seeds);
        let plain = Scenario::parse(&reference(text)).expect("référence valide");
        let name = format!(
            "{} : référence à {REFERENCE_BUDGET_O} o, liens à {REFERENCE_BPS} bit/s",
            radio.name()
        );
        measure(&plain, &name, seeds);
    }
    println!("fin : mesures_meshtastic");
}

fn total(row: &Row, of: impl Fn(&WireCounts) -> u64) -> Option<u64> {
    Some(row.outcome.nodes.iter().map(|node| of(&node.counts)).sum())
}

fn measure(scenario: &Scenario, name: &str, seeds: u64) {
    let rows = graines::map(seeds, |seed| {
        let run = scenario.run(seed).expect("exécutable");
        let usage = (0..NODES.len())
            .filter_map(|node| Some(run.simulation.radio_usage(node).first()?.1))
            .collect();
        let longest_frame = run
            .simulation
            .trace()
            .iter()
            .filter_map(|entry| match entry {
                TraceEntry::Sent { len, .. } => Some(*len),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        Row {
            outcome: run.outcome,
            usage,
            longest_frame,
        }
    });
    let converged = rows.iter().filter(|row| row.outcome.converged()).count();
    let line = |name: &str, value: &dyn Fn(&Row) -> Option<u64>| {
        let (median, p99) = quantiles(rows.iter().map(value).collect());
        println!(
            "{name} mediane={median} p99={p99} {}",
            tail(rows.len(), converged)
        );
    };
    println!("## {name}");
    line("t_converge_ms", &|row| {
        row.outcome.t_converge.map(|at| at.0)
    });
    line("trames_emises", &|row| total(row, |c| c.emitted.frames));
    line("octets_emis", &|row| total(row, |c| c.emitted.bytes));
    line("plus_longue_trame_o", &|row| {
        u64::try_from(row.longest_frame).ok()
    });
    line("trames_refusees", &|row| total(row, |c| c.dropped.frames));
    if rows.iter().all(|row| row.usage.is_empty()) {
        return;
    }
    // Antenne occupée par tous les nœuds, rapportée à la durée simulée.
    line("occupation_pour_mille", &|row| {
        let air: u64 = row.usage.iter().map(|held| held.total.0).sum();
        Some(air / scenario.duration().0)
    });
    for (node, name) in NODES.iter().enumerate() {
        line(
            &format!("quota_heure_de_pointe_pour_mille_du_permis {name}"),
            &|row| Some(row.usage.get(node)?.peak_hour.0 * 1_000 / QUOTA_PER_HOUR.0),
        );
    }
    line("paquets", &|row| {
        Some(row.usage.iter().map(|held| held.packets).sum())
    });
    line("repetitions", &|row| {
        Some(row.usage.iter().map(|held| held.repetitions).sum())
    });
}
