//! Synthèse chiffrée du scénario de gouvernance `mx-sim` sur les 30 graines (`SEEDS`), sans
//! perte puis avec les pertes `loss_for_seed` (10 à 30 %). Réutilise directement le scénario
//! de `mx_sim::governance`, sans en dupliquer la logique.

use mx_sim::governance::{loss_for_seed, run_seed, GovernanceSummary, SEEDS};

use crate::stats;

fn number(value: u64) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

fn line(label: &str, values: &[f64]) {
    let summary = stats::summarize_even(values);
    println!(
        "{label} : médiane {:.1}  p99 {:.1}",
        summary.median, summary.p99
    );
}

fn report(title: &str, summaries: &[GovernanceSummary]) {
    println!("\n## {title}\n");
    let metrics: [(&str, Vec<f64>); 9] = [
        (
            "frames_sent",
            summaries.iter().map(|s| number(s.frames_sent)).collect(),
        ),
        (
            "frames_delivered",
            summaries
                .iter()
                .map(|s| number(s.frames_delivered))
                .collect(),
        ),
        (
            "frames_lost",
            summaries.iter().map(|s| number(s.frames_lost)).collect(),
        ),
        (
            "anti_entropy_frames",
            summaries
                .iter()
                .map(|s| number(s.anti_entropy_frames))
                .collect(),
        ),
        (
            "injected_frames",
            summaries
                .iter()
                .map(|s| number(s.injected_frames))
                .collect(),
        ),
        (
            "reconnection_ticks",
            summaries
                .iter()
                .map(|s| number(s.reconnection_ticks))
                .collect(),
        ),
        (
            "total_ticks",
            summaries.iter().map(|s| number(s.total_ticks)).collect(),
        ),
        (
            "equivocation_proofs",
            summaries
                .iter()
                .map(|s| number(s.equivocation_proofs))
                .collect(),
        ),
        (
            "too_many_heads_refusals",
            summaries
                .iter()
                .map(|s| number(s.too_many_heads_refusals))
                .collect(),
        ),
    ];
    for (label, values) in &metrics {
        line(label, values);
    }
}

pub(crate) fn run() {
    let mut lossless = Vec::with_capacity(usize::try_from(SEEDS).unwrap_or(30));
    let mut lossy = Vec::with_capacity(usize::try_from(SEEDS).unwrap_or(30));
    for seed in 1..=SEEDS {
        lossless.push(run_seed(seed, 0).expect("scénario sans perte convergent"));
        let loss = loss_for_seed(seed);
        lossy.push(run_seed(seed, loss).expect("scénario avec pertes convergent"));
    }
    println!("## Synthèse du scénario mx-sim gouvernance, {SEEDS} graines\n");
    report("Sans perte", &lossless);
    report("Avec pertes (10 à 30 %)", &lossy);
}
