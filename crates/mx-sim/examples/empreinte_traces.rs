//! Écrit le résultat, la trace, les compteurs et le journal de chaque
//! nœud pour chaque graine des scénarios donnés, pour comparer deux constructions octet à octet.
//!
//! `cargo run --release -p mx-sim --example empreinte_traces -- <scénario.toml>... | sha256sum`

use mx_ports::Store;
use mx_sim::scenario::Scenario;

fn main() {
    for path in std::env::args().skip(1) {
        let text = std::fs::read_to_string(&path).expect("lisible");
        let scenario = Scenario::parse(&text).expect("valide");
        for &seed in scenario.seeds() {
            let run = scenario.run(seed).expect("exécutable");
            println!("## {path} graine {seed}\n{:?}", run.outcome);
            for entry in run.simulation.trace() {
                println!("{entry:?}");
            }
            for node in 0..scenario.node_count() {
                println!("{:?}", run.simulation.energy(node));
                if let Some(engine) = run.simulation.engine(node) {
                    println!("{:?}", engine.store().sync_keys(None, usize::MAX));
                }
            }
        }
    }
}
