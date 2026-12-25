use mx_sim::scenario::Scenario;

const BREAK_5: &str = include_str!("../scenarios/revue-externe/5-fast-tick-host.toml");

#[test]
fn break_5_fast_tick_host_converges_on_1kbps_link() {
    let scenario = Scenario::parse(BREAK_5).expect("chargement break-5");
    let run = scenario.run(1).expect("exécution break-5");
    assert!(
        run.outcome.t_converge.is_some()
            && run.outcome.identical_journals
            && run.outcome.identical_states,
        "break-5 doit converger (graine 1) : {:?}",
        run.outcome
    );
}
