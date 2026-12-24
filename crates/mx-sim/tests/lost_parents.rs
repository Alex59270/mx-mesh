use mx_core::{Millis, OpId, Priority};
use mx_engine::{EngineConfig, RetryLimit};
use mx_ports::{LocalWrite, Store};
use mx_sim::{Simulation, TraceEntry};
use mx_transport_sim::{LinkParams, Permille};

const ENTITY: &str = "/t1/c42/state/track/7f3a";
const SEEDS: u64 = 20;
const CHAIN: u8 = 12;
const LOSS: u16 = 300;

struct Outcome {
    missing: Vec<usize>,
    recovered: usize,
}

fn chain_ids(sim: &Simulation, node: usize) -> Vec<OpId> {
    sim.engine(node)
        .expect("nœud")
        .store()
        .sync_keys(None, usize::MAX)
        .expect("lecture")
        .iter()
        .map(|key| key.id)
        .collect()
}

fn run(seed: u64, config: EngineConfig) -> Outcome {
    let mut sim = Simulation::with_config(seed, 2, config).expect("simulation");
    if config.reconcile {
        sim = sim.with_periodic_reconciliation();
    }
    let link = LinkParams {
        latency: Millis(5),
        loss: Permille::try_from(LOSS).expect("au plus 1000"),
    };
    sim.connect(0, 1, link).expect("lien");
    sim.run_until_idle().expect("échange des empreintes");
    let start = sim.trace().len();
    for payload in 0..CHAIN {
        let write = LocalWrite {
            entity: ENTITY.parse().expect("nom conforme"),
            priority: Priority::Routine,
            payload: mx_crdt::Mutation::Set(vec![payload])
                .encode()
                .expect("encodable"),
        };
        sim.write(0, write).expect("écriture");
    }
    sim.run_until_idle().expect("exécution");

    let arrived: Vec<bool> = sim
        .trace()
        .get(start..)
        .expect("trace")
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Sent { node: 0, .. } => Some(true),
            TraceEntry::Lost { node: 0, .. } => Some(false),
            _ => None,
        })
        .take(usize::from(CHAIN))
        .collect();
    assert_eq!(arrived.len(), usize::from(CHAIN), "une trame par écriture");
    let last_arrived = arrived.iter().rposition(|&arrived| arrived);

    let written = chain_ids(&sim, 0);
    let received = chain_ids(&sim, 1);
    let required = last_arrived.map_or(0, |last| last + 1);
    let missing = written
        .iter()
        .enumerate()
        .take(required)
        .filter(|(_, id)| !received.contains(id))
        .map(|(index, _)| index)
        .collect();
    let recovered = arrived
        .iter()
        .take(required)
        .filter(|&&arrived| !arrived)
        .count();
    Outcome { missing, recovered }
}

#[test]
fn every_op_with_a_received_descendant_ends_up_received_at_30_percent_loss_by_default() {
    let mut recovered = 0;
    for seed in 1..=SEEDS {
        let outcome = run(seed, EngineConfig::default());
        assert!(
            outcome.missing.is_empty(),
            "graine {seed} : opérations jamais reçues {:?}",
            outcome.missing
        );
        recovered += outcome.recovered;
    }
    assert!(
        recovered > 0,
        "aucune perte à réparer : le scénario est vide"
    );
}

#[test]
fn without_retries_some_op_with_a_received_descendant_stays_missing() {
    let mut config = EngineConfig::default();
    config.parents_retry_limit = RetryLimit(0);
    config.reconcile = false;
    let violated = (1..=SEEDS).any(|seed| !run(seed, config).missing.is_empty());
    assert!(violated, "le scénario ne détecte pas l'absence de relance");
}
