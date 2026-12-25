//! Diagnostic de `NaiveHeads` et `Range` : une exécution du 10k, écarts récents de `N / 100`
//! opérations par nœud, perte de Bernoulli, et compteurs de trafic de chaque nœud à la fin
//! (la classe `Sync` est la quatrième des tableaux `bytes` et `items`). Sert à compter les
//! messages de réconciliation d'une session complète (sans perte) et ce que la perte en
//! coûte en sessions recommencées.
//!
//! `cargo run --release -p mx-sim --example diag_session -- <N> <perte en pour mille> <durée en s> <H|R>`

use mx_core::Millis;
use mx_sim::preload::{Gaps, Plan};
use mx_sim::scenario::Scenario;
use mx_sim::ReconcilerKind;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, n, loss, duration, method] = args.as_slice() else {
        return Err("usage : diag_session <N> <perte ‰> <durée s> <H|R>".to_owned());
    };
    let n: usize = n.parse().map_err(|_| "N".to_owned())?;
    let loss: u16 = loss.parse().map_err(|_| "perte".to_owned())?;
    let duration: u64 = duration.parse().map_err(|_| "durée".to_owned())?;
    let kind = match method.as_str() {
        "H" => ReconcilerKind::NaiveHeads,
        "R" => ReconcilerKind::Range,
        other => return Err(format!("méthode inconnue : {other} (H ou R)")),
    };
    let dir = "{ rate_bps = 9_600, queue_o = 4_096 }";
    let link = |name: &str, a: &str, b: &str| {
        format!("[[links]]\nname = \"{name}\"\na = \"{a}\"\nb = \"{b}\"\nlatency_ms = 50\nloss_permille = {loss}\nforward = {dir}\nbackward = {dir}\n")
    };
    let text = format!(
        "format_version = 1\nname = \"diag\"\nseeds = [1]\nduration_ms = {}\nprobe_ms = 5000\n[engine]\nreconcile = true\nsync_period_ms = 30_000\n[[nodes]]\nname = \"relais\"\n[[nodes]]\nname = \"a\"\n[[nodes]]\nname = \"c\"\n{}\n{}",
        duration * 1000,
        link("a-relais", "a", "relais"),
        link("relais-c", "relais", "c")
    );
    let scenario = Scenario::parse(&text)
        .map_err(|e| e.to_string())?
        .with_reconciler(kind)
        .with_preload(Plan::new(n, n / 100, Gaps::Recent, 1, 2))
        .with_tail(Millis(0));
    let run = scenario.run(1).map_err(|e| e.to_string())?;
    println!(
        "diag N={n} perte={loss}permille {method} t_converge {:?}",
        run.outcome.t_converge
    );
    for (node, outcome) in run.outcome.nodes.iter().enumerate() {
        let metrics = run.simulation.metrics(node).ok_or("nœud")?;
        println!(
            "  nœud {node} ops {} trafic {:?}",
            outcome.operations,
            metrics.node()
        );
    }
    Ok(())
}
