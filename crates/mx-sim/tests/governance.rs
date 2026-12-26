//! Scénario de gouvernance 5b : ancre de trois administrateurs (`k_admin = 2`), enrôlements
//! avec expiration et renouvellement, ACL par préfixe, gardiens sans droit d'écriture,
//! compromission d'un administrateur et récupération, retrait ACL à horizon avec recalcul
//! CRDT étalé en classe 0, équivoque et bombe de branches.
//!
//! Variantes : 30 graines sans perte et 30 graines avec 10 à 30 % de perte, partition puis
//! reconnexion. Rejouer une graine : `SEED=<n> cargo test -p mx-sim --test governance`.

mod common;

use common::each_seed;
use mx_engine::EngineConfig;
use mx_sim::governance::{loss_for_seed, run_seed, run_seed_trace, SEEDS};

#[test]
fn the_class_0_profile_carries_the_governance_limits() {
    let config = EngineConfig::class_0();
    assert_eq!(config.max_heads_per_author.get(), 8);
    assert_eq!(
        config.max_recalc_per_tick.map(|budget| budget.get()),
        Some(8)
    );
}

fn seeds() -> Vec<u64> {
    match std::env::var("SEED").ok().and_then(|s| s.parse().ok()) {
        Some(seed) => vec![seed],
        None => (1..=SEEDS).collect(),
    }
}

#[test]
fn governance_scenario_converges_without_loss_on_30_seeds() {
    each_seed(&seeds(), |seed| {
        let summary = run_seed(seed, 0)
            .unwrap_or_else(|error| panic!("graine {seed} (sans perte) : {error}"));
        assert_eq!(summary.loss_permille, 0, "graine {seed}");
        assert_eq!(
            summary.frames_lost, 0,
            "graine {seed} : aucune perte attendue sans perte configurée"
        );
        assert!(summary.frames_sent > 0, "graine {seed} : aucune trame");
        assert!(
            summary.reconnection_ticks > 0,
            "graine {seed} : aucun tick de convergence"
        );
        assert!(
            summary.total_ticks >= summary.reconnection_ticks,
            "graine {seed} : ticks totaux inférieurs aux ticks de reconnexion"
        );
        assert!(
            summary.injected_frames >= summary.anti_entropy_frames,
            "graine {seed} : injections incohérentes"
        );
        assert!(
            summary.frames_delivered > summary.anti_entropy_frames.saturating_mul(2),
            "graine {seed} : les liens doivent livrer la majorité des trames"
        );
        assert!(
            summary.equivocation_proofs >= 1,
            "graine {seed} : aucune preuve d'équivoque"
        );
        assert!(
            summary.too_many_heads_refusals >= 1,
            "graine {seed} : aucun refus TooManyHeads"
        );
    });
}

#[test]
fn governance_scenario_converges_with_10_to_30_percent_loss_on_30_seeds() {
    let lost = each_seed(&seeds(), |seed| {
        let loss = loss_for_seed(seed);
        assert!(
            (100..=300).contains(&loss),
            "graine {seed} : perte {loss} hors de 10 à 30 %"
        );
        let summary = run_seed(seed, loss)
            .unwrap_or_else(|error| panic!("graine {seed} (perte {loss} pour mille) : {error}"));
        assert_eq!(summary.loss_permille, loss, "graine {seed}");
        assert!(
            summary.reconnection_ticks > 0,
            "graine {seed} : aucun tick de convergence"
        );
        assert!(
            summary.frames_delivered > summary.anti_entropy_frames.saturating_mul(2),
            "graine {seed} : le réseau doit livrer la majorité des trames"
        );
        assert!(
            summary.equivocation_proofs >= 1,
            "graine {seed} : aucune preuve d'équivoque"
        );
        assert!(
            summary.too_many_heads_refusals >= 1,
            "graine {seed} : aucun refus TooManyHeads"
        );
        summary.frames_lost
    });
    assert!(
        lost.iter().any(|&frames| frames > 0),
        "aucune perte : le scénario est vide"
    );
}

#[test]
fn governance_scenario_is_reproducible_by_seed() {
    for loss in [0, loss_for_seed(7)] {
        let (first_summary, first_trace) =
            run_seed_trace(7, loss).expect("premier passage de la graine 7");
        let (second_summary, second_trace) =
            run_seed_trace(7, loss).expect("second passage de la graine 7");
        assert_eq!(
            first_summary, second_summary,
            "résumés différents à la graine 7 (perte {loss})"
        );
        assert_eq!(
            first_trace, second_trace,
            "traces différentes à la graine 7 (perte {loss})"
        );
    }
}
