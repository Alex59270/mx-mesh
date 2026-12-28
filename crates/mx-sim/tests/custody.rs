//! Garde de bout en bout sur plusieurs nœuds : écritures `state` pendant des coupures, accusés de
//! garde, réémissions, reconnexion et révocation d'un gardien, sur 30 graines.
//!
//! Topologie : 5 nœuds (un administrateur, un auteur, trois gardiens `G1`, `G2`, `G3`), facteur
//! `k = 2`.
//! 1. `AUTHOR` est relié à `G1` et `G2` (`G3` est encore isolé). `AUTHOR` écrit des opérations
//!    `state` (registre LWW et ensemble OR) : certaines alors que `G2` est coupé, puis `G2` se
//!    reconnecte. Les réémissions et accusés de `G1` et `G2` sécurisent toutes les opérations.
//! 2. `G3` se connecte au réseau et `ADMIN` révoque `G1` (coupure totale). Chaque opération
//!    concernée passe par `Unsecured`, est réémise vers `G3`, reçoit son accusé et redevient
//!    `Secured`.
//! 3. `AUTHOR`, `G2` et `G3` convergent vers le même état fusionné.
//!
//! Variantes : sans perte ; avec perte de 10 à 30 %.
//! Rejouer une graine : `SEED=<n> cargo test -p mx-sim --test custody`.

use std::collections::BTreeMap;

use mx_core::{EntityName, Hlc, Millis, OpId, Priority, UnixMillis, Value};
use mx_crdt::Mutation;
use mx_custody::{GuardFactor, RetransmitConfig, RetransmitSeed};
use mx_engine::{EngineConfig, Ingestion};
use mx_ports::LocalWrite;
use mx_sim::{Simulation, TraceEntry};
use mx_transport_sim::{LinkParams, Permille};

const REGISTER: &str = "/t1/c42/state/track/r1";
const SET: &str = "/t1/c42/state/set-crew/s1";
const SEEDS: u64 = 30;
const LATENCY: Millis = Millis(5);
const TICK_STEP: Millis = Millis(100);
const GUARD_FACTOR: GuardFactor = GuardFactor::DEFAULT;

const ADMIN: usize = 0;
const AUTHOR: usize = 1;
const G1: usize = 2;
const G2: usize = 3;
const G3: usize = 4;
const NODES: usize = 5;
const GUARDIANS: [usize; 3] = [G1, G2, G3];

fn name(text: &str) -> EntityName {
    text.parse().expect("nom conforme")
}

fn bytes(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

fn set_of(items: &[&str]) -> Vec<u8> {
    let values = items.iter().map(|item| Value::Bytes(bytes(item))).collect();
    Value::Array(values).encode().expect("encodable")
}

fn link(loss: u16) -> LinkParams {
    LinkParams {
        latency: LATENCY,
        loss: Permille::try_from(loss).expect("au plus 1000"),
    }
}

fn write_state(
    sim: &mut Simulation,
    node: usize,
    entity: &str,
    mutation: &Mutation,
) -> Result<OpId, String> {
    let before = sim.trace().len();
    let write = LocalWrite {
        entity: name(entity),
        priority: Priority::Routine,
        payload: mutation.encode().expect("encodable"),
    };
    sim.write(node, write).map_err(|e| e.to_string())?;
    sim.trace()[before..]
        .iter()
        .find_map(|entry| match entry {
            TraceEntry::Ingested {
                node: at,
                ingestion: Ingestion::Inserted(id),
                ..
            } if *at == node => Some(*id),
            _ => None,
        })
        .ok_or_else(|| format!("écriture non insérée sur le nœud {node}"))
}

fn pump(sim: &mut Simulation, duration_ms: u64) -> Result<(), String> {
    let target = sim.now().0.saturating_add(duration_ms);
    while sim.now().0 < target {
        let next = sim.now().0.saturating_add(TICK_STEP.0).min(target);
        sim.run_until(UnixMillis(next)).map_err(|e| e.to_string())?;
        sim.tick_all().map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn pump_until(
    sim: &mut Simulation,
    max_ms: u64,
    predicate: impl Fn(&Simulation) -> bool,
) -> Result<bool, String> {
    let deadline = sim.now().0.saturating_add(max_ms);
    while sim.now().0 < deadline {
        if predicate(sim) {
            return Ok(true);
        }
        let next = sim.now().0.saturating_add(TICK_STEP.0).min(deadline);
        sim.run_until(UnixMillis(next)).map_err(|e| e.to_string())?;
        sim.tick_all().map_err(|e| e.to_string())?;
    }
    Ok(predicate(sim))
}

fn all_secured(sim: &Simulation, node: usize, ops: &[OpId]) -> bool {
    let Some(engine) = sim.engine(node) else {
        return false;
    };
    ops.iter().all(|id| engine.is_secured(id))
}

fn last_published(sim: &Simulation, node: usize, entity: &str) -> Option<Vec<u8>> {
    let wanted = name(entity);
    sim.published(node)
        .iter()
        .rfind(|update| update.entity == wanted)
        .map(|update| update.value.clone())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CustodyEvent {
    Secured,
    Unsecured,
}

fn custody_transitions(sim: &Simulation, node: usize) -> BTreeMap<OpId, Vec<CustodyEvent>> {
    let mut history: BTreeMap<OpId, Vec<CustodyEvent>> = BTreeMap::new();
    for entry in sim.trace() {
        match entry {
            TraceEntry::Secured { node: at, op, .. } if *at == node => {
                history.entry(*op).or_default().push(CustodyEvent::Secured);
            }
            TraceEntry::Unsecured { node: at, op, .. } if *at == node => {
                history
                    .entry(*op)
                    .or_default()
                    .push(CustodyEvent::Unsecured);
            }
            _ => {}
        }
    }
    history
}

struct Outcome {
    lost: usize,
    trace_len: usize,
}

fn run(seed: u64, loss: u16) -> Result<Outcome, String> {
    let retransmit = RetransmitConfig::new(Millis(500), Millis(4_000), RetransmitSeed(seed));
    let mut sim = Simulation::with_custody(
        seed,
        NODES,
        ADMIN,
        &GUARDIANS,
        GUARD_FACTOR,
        retransmit,
        EngineConfig::default(),
    )
    .map_err(|e| e.to_string())?;
    let params = link(loss);

    // Phase 1 : réseau initial avec G1 et G2 reliés à AUTHOR (G3 isolé).
    // Le lien ADMIN-AUTHOR est sans perte ; tous les autres portent la perte configurée.
    sim.connect(ADMIN, AUTHOR, link(0))
        .map_err(|e| e.to_string())?;
    sim.connect(ADMIN, G1, params).map_err(|e| e.to_string())?;
    sim.connect(ADMIN, G2, params).map_err(|e| e.to_string())?;
    sim.connect(AUTHOR, G1, params).map_err(|e| e.to_string())?;
    sim.connect(AUTHOR, G2, params).map_err(|e| e.to_string())?;
    pump(&mut sim, 500)?;

    let mut ops = Vec::new();
    ops.push(write_state(
        &mut sim,
        AUTHOR,
        REGISTER,
        &Mutation::Set(bytes("v1")),
    )?);
    ops.push(write_state(
        &mut sim,
        AUTHOR,
        SET,
        &Mutation::Add(bytes("alpha")),
    )?);

    // Coupure de G2 : AUTHOR n'a plus qu'un seul gardien joignable (< k = 2).
    sim.disconnect(AUTHOR, G2).map_err(|e| e.to_string())?;
    sim.disconnect(ADMIN, G2).map_err(|e| e.to_string())?;

    let during_cut = [
        write_state(&mut sim, AUTHOR, REGISTER, &Mutation::Set(bytes("v2")))?,
        write_state(&mut sim, AUTHOR, SET, &Mutation::Add(bytes("beta")))?,
        write_state(&mut sim, AUTHOR, SET, &Mutation::Remove(bytes("alpha")))?,
    ];
    ops.extend_from_slice(&during_cut);

    // Pendant la coupure, les écritures faites sans G2 ne peuvent pas être sécurisées.
    pump(&mut sim, 2_000)?;
    for id in &during_cut {
        if sim.engine(AUTHOR).expect("auteur").is_secured(id) {
            return Err(format!(
                "opération {id:?} sécurisée pendant la coupure avec un seul gardien joignable"
            ));
        }
    }

    // Reconnexion de G2 : réémission de garde vers G2 puis accusés jusqu'à sécurisation.
    sim.reconnect(AUTHOR, G2, params)
        .map_err(|e| e.to_string())?;
    sim.reconnect(ADMIN, G2, params)
        .map_err(|e| e.to_string())?;

    let secured_phase1 = pump_until(&mut sim, 45_000, |s| all_secured(s, AUTHOR, &ops))?;
    if !secured_phase1 {
        return Err(
            "phase 1 : les opérations n'ont pas toutes atteint Secured après reconnexion de G2"
                .into(),
        );
    }

    // Phase 2 : l'administrateur révoque G1 (coupure totale), puis G3 rejoint le réseau. G3 doit
    // arriver après la révocation : la réconciliation lui livrerait sinon toutes les opérations
    // avant, il les accuserait avec G1 et G2, et aucune ne passerait par `Unsecured`.
    let g1_key = sim.key(G1).expect("clé de G1");
    sim.revoke(ADMIN, &g1_key, Hlc::from_raw(0))
        .map_err(|e| e.to_string())?;
    pump(&mut sim, 2_000)?;
    sim.connect(ADMIN, G3, params).map_err(|e| e.to_string())?;
    sim.connect(AUTHOR, G3, params).map_err(|e| e.to_string())?;

    // Attendre que la révocation atteigne AUTHOR (qui réémet alors vers G3) et que toutes les
    // opérations redeviennent sécurisées grâce à G2 et G3.
    let revoked_and_resecured = pump_until(&mut sim, 45_000, |s| {
        let transitions = custody_transitions(s, AUTHOR);
        let all_passed_unsecured = ops.iter().all(|id| {
            transitions.get(id).is_some_and(|events| {
                events.as_slice()
                    == [
                        CustodyEvent::Secured,
                        CustodyEvent::Unsecured,
                        CustodyEvent::Secured,
                    ]
            })
        });
        all_passed_unsecured && all_secured(s, AUTHOR, &ops)
    })?;
    if !revoked_and_resecured {
        let transitions = custody_transitions(&sim, AUTHOR);
        return Err(format!(
            "phase 2 : toutes les opérations n'ont pas fait Secured -> Unsecured -> Secured : {transitions:?}"
        ));
    }

    // Phase 3 : une nouvelle écriture après révocation de G1 doit aussi finir sécurisée par G2 et G3.
    let post_revoke = write_state(&mut sim, AUTHOR, SET, &Mutation::Add(bytes("gamma")))?;
    ops.push(post_revoke);
    let secured_phase3 = pump_until(&mut sim, 30_000, |s| all_secured(s, AUTHOR, &ops))?;
    if !secured_phase3 {
        return Err("phase 3 : l'écriture après révocation n'a pas atteint Secured".into());
    }

    // Convergence de l'état fusionné entre AUTHOR, G2 et G3.
    let expected = [(REGISTER, bytes("v2")), (SET, set_of(&["beta", "gamma"]))];
    for node in [AUTHOR, G2, G3] {
        for (entity, want) in &expected {
            let got = last_published(&sim, node, entity);
            if got.as_ref() != Some(want) {
                return Err(format!(
                    "divergence sur le nœud {node} pour {entity} : obtenu {got:?}, attendu {want:?}"
                ));
            }
        }
    }

    let lost = sim
        .trace()
        .iter()
        .filter(|entry| matches!(entry, TraceEntry::Lost { .. }))
        .count();
    Ok(Outcome {
        lost,
        trace_len: sim.trace().len(),
    })
}

fn seeds() -> Vec<u64> {
    match std::env::var("SEED").ok().and_then(|s| s.parse().ok()) {
        Some(seed) => vec![seed],
        None => (1..=SEEDS).collect(),
    }
}

fn loss_for(seed: u64) -> u16 {
    100 + 10 * u16::try_from(seed % 21).expect("petit")
}

#[test]
fn custody_secures_operations_across_cuts_and_guardian_revocation_on_30_seeds() {
    for seed in seeds() {
        if let Err(message) = run(seed, 0) {
            panic!("graine {seed} (sans perte) : {message}");
        }
    }
}

#[test]
fn custody_secures_operations_with_10_to_30_percent_loss_on_30_seeds() {
    let mut total_lost = 0;
    for seed in seeds() {
        let loss = loss_for(seed);
        match run(seed, loss) {
            Ok(outcome) => total_lost += outcome.lost,
            Err(message) => panic!("graine {seed} (perte {loss} pour mille) : {message}"),
        }
    }
    assert!(total_lost > 0, "aucune perte : le scénario est vide");
}

#[test]
fn custody_scenario_is_reproducible_by_seed() {
    let first = run(7, loss_for(7)).expect("premier passage");
    let second = run(7, loss_for(7)).expect("second passage");
    assert_eq!(first.lost, second.lost);
    assert_eq!(first.trace_len, second.trace_len);
}

#[test]
fn degraded_link_s2_with_active_custody_k2_converges_and_secures_state() {
    const S2_CUSTODY: &str = include_str!("../scenarios/S2-garde-k2-9k6-burst.toml");
    let scenario = mx_sim::scenario::Scenario::parse(S2_CUSTODY)
        .expect("scénario garde k=2 valide")
        .with_tail(Millis(10_000));
    let run = scenario.run(1).expect("exécution scénario garde k=2");
    assert!(
        run.outcome.converged(),
        "convergence attendue sur lien 9,6 kbit/s + rafales 30 %"
    );
    assert!(run.outcome.t_converge.is_some());

    let custody_ack_bytes: u64 = (0..scenario.node_count())
        .filter_map(|index| run.simulation.metrics(index))
        .map(|snap| snap.node().bytes(mx_metrics::Category::CustodyAck))
        .sum();
    assert!(
        custody_ack_bytes > 0,
        "la garde k=2 doit émettre des accusés de garde"
    );

    let secured_count = run
        .simulation
        .trace()
        .iter()
        .filter(|entry| matches!(entry, TraceEntry::Secured { .. }))
        .count();
    assert!(
        secured_count > 0,
        "des opérations state doivent atteindre Secured"
    );

    // Validation des erreurs de parsing de la section [custody].
    let bad_guardian = S2_CUSTODY.replace(
        "guardians = [\"relais\", \"a\", \"c\"]",
        "guardians = [\"relais\", \"inconnu\"]",
    );
    assert!(mx_sim::scenario::Scenario::parse(&bad_guardian).is_err());

    let dup_guardian = S2_CUSTODY.replace(
        "guardians = [\"relais\", \"a\", \"c\"]",
        "guardians = [\"relais\", \"a\", \"a\"]",
    );
    assert!(mx_sim::scenario::Scenario::parse(&dup_guardian).is_err());

    let zero_retransmit =
        S2_CUSTODY.replace("retransmit_after_ms = 5_000", "retransmit_after_ms = 0");
    assert!(mx_sim::scenario::Scenario::parse(&zero_retransmit).is_err());
}

#[test]
fn the_ack_delay_of_the_engine_section_is_applied() {
    const S2_CUSTODY: &str = include_str!("../scenarios/S2-garde-k2-9k6-burst.toml");
    let ack_frames = |delay_ms: u64| {
        let text = S2_CUSTODY.replace(
            "[engine]\n",
            &format!("[engine]\ncustody_ack_delay_ms = {delay_ms}\n"),
        );
        let scenario = mx_sim::scenario::Scenario::parse(&text)
            .expect("délai d'accusé accepté, nul compris")
            .with_tail(Millis(10_000));
        let run = scenario.run(1).expect("exécution");
        (0..scenario.node_count())
            .filter_map(|index| run.simulation.metrics(index))
            .map(|snap| snap.node().items(mx_metrics::Category::CustodyAck))
            .sum::<u64>()
    };
    assert!(
        ack_frames(0) > ack_frames(1_000),
        "sans attente, les accusés ne se regroupent pas"
    );
}

/// Délais d'attente des accusés que la mesure compare, en millisecondes.
const ACK_DELAYS: [u64; 4] = [0, 100, 500, 1_000];
/// Écritures `state` du scénario S2 : 20 + 20 avant la coupure, 1 + 1 urgentes, 10 + 10 pendant.
const S2_STATE_WRITES: usize = 62;

/// Attente entre l'écriture d'une opération et son premier `Secured` chez l'auteur, triée.
fn secured_delays(trace: &[TraceEntry]) -> Vec<u64> {
    let mut written: BTreeMap<OpId, (usize, UnixMillis)> = BTreeMap::new();
    let mut delays: BTreeMap<OpId, u64> = BTreeMap::new();
    for entry in trace {
        match entry {
            // La première insertion d'une opération est son écriture, chez son auteur.
            TraceEntry::Ingested {
                at,
                node,
                ingestion: Ingestion::Inserted(id),
            } => {
                written.entry(*id).or_insert((*node, *at));
            }
            TraceEntry::Secured { at, node, op } => {
                if let Some((author, since)) = written.get(op) {
                    if author == node {
                        delays.entry(*op).or_insert(at.0.saturating_sub(since.0));
                    }
                }
            }
            _ => {}
        }
    }
    let mut delays: Vec<u64> = delays.into_values().collect();
    delays.sort_unstable();
    delays
}

/// Médiane et pire d'une suite de valeurs ; la médiane d'un effectif pair est la moyenne des
/// deux valeurs centrales.
fn median_and_worst(mut values: Vec<u64>) -> (u64, u64) {
    values.sort_unstable();
    let len = values.len();
    assert!(len > 0, "aucune valeur");
    let median = values[(len - 1) / 2].midpoint(values[len / 2]);
    (median, values[len - 1])
}

#[test]
#[ignore = "mesure de référence pour docs/RESULTATS.md"]
fn measure_degraded_link_s2_custody_k2_vs_k0() {
    const S2_CUSTODY: &str = include_str!("../scenarios/S2-garde-k2-9k6-burst.toml");
    let s2_no_custody = S2_CUSTODY.replace(
        "[custody]\nguardians = [\"relais\", \"a\", \"c\"]\nk = 2\nretransmit_after_ms = 5_000\nretransmit_max_ms = 60_000\n",
        "",
    );
    // `MX_SEEDS=<n>` remplace les graines du scénario par 1 à n.
    let seeds = std::env::var("MX_SEEDS")
        .ok()
        .and_then(|text| text.parse::<u64>().ok());
    let parse = |text: &str, delay_ms: u64| {
        let text = match seeds {
            Some(last) => {
                let list: Vec<String> = (1..=last).map(|seed| seed.to_string()).collect();
                text.replace(
                    "seeds = [1, 2, 3, 4, 5]",
                    &format!("seeds = [{}]", list.join(", ")),
                )
            }
            None => text.to_string(),
        };
        let text = text.replace(
            "[engine]\n",
            &format!("[engine]\ncustody_ack_delay_ms = {delay_ms}\n"),
        );
        mx_sim::scenario::Scenario::parse(&text).expect("scénario")
    };

    let measure = |scenario: &mx_sim::scenario::Scenario, label: &str, secured: Option<usize>| {
        let mut columns: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
        for &seed in scenario.seeds() {
            let run = scenario.run(seed).expect("exécution");
            assert!(run.outcome.converged(), "{label} graine {seed}");
            let trace = run.simulation.trace();
            let duplicates = trace
                .iter()
                .filter(|entry| {
                    matches!(
                        entry,
                        TraceEntry::Ingested {
                            ingestion: Ingestion::AlreadyPresent(_),
                            ..
                        }
                    )
                })
                .count();
            let delays = secured_delays(trace);
            if let Some(expected) = secured {
                assert_eq!(delays.len(), expected, "{label} graine {seed}");
            }
            let mut sums = [0_u64; 5];
            for index in 0..scenario.node_count() {
                if let Some(snap) = run.simulation.metrics(index) {
                    let added = [
                        snap.energy().bytes_tx,
                        snap.node().bytes(mx_metrics::Category::CustodyAck),
                        // Un accusé émis porte une signature.
                        snap.node().items(mx_metrics::Category::CustodyAck),
                        snap.energy().ed25519_signs,
                        snap.custody_retransmits(),
                    ];
                    for (sum, value) in sums.iter_mut().zip(added) {
                        *sum = sum.saturating_add(value);
                    }
                }
            }
            let [tx_bytes, ack_bytes, ack_signs, signs, retransmits] = sums;
            let count = |n: usize| u64::try_from(n).expect("petit");
            let mut values = vec![
                ("t_converge_ms", run.outcome.t_converge.map_or(0, |m| m.0)),
                ("duplicates", count(duplicates)),
                ("tx_bytes", tx_bytes),
                ("ack_bytes", ack_bytes),
                ("ack_signs", ack_signs),
                ("signs", signs),
                ("retransmits", retransmits),
                ("secured", count(delays.len())),
            ];
            if !delays.is_empty() {
                let (median, worst) = median_and_worst(delays);
                values.push(("secured_median_ms", median));
                values.push(("secured_worst_ms", worst));
            }
            print!("{label} seed={seed}");
            for (name, value) in values {
                print!(" {name}={value}");
                columns.entry(name).or_default().push(value);
            }
            println!();
        }
        for (name, values) in columns {
            let lowest = values.iter().copied().min().expect("une graine");
            let (median, highest) = median_and_worst(values);
            println!("{label} bilan {name} mediane={median} min={lowest} max={highest}");
        }
    };
    // Deux fenêtres : jusqu'à 10 s après la convergence, puis jusqu'à l'horizon du scénario, où
    // les opérations sécurisées tard comptent aussi.
    for (window, tail) in [("converge", Some(Millis(10_000))), ("horizon", None)] {
        let cut = |scenario: mx_sim::scenario::Scenario| match tail {
            Some(tail) => scenario.with_tail(tail),
            None => scenario,
        };
        measure(
            &cut(parse(&s2_no_custody, 1_000)),
            &format!("{window} k0"),
            None,
        );
        // Jusqu'à l'horizon, toutes les écritures `state` finissent sécurisées.
        let expected = tail.is_none().then_some(S2_STATE_WRITES);
        for delay_ms in ACK_DELAYS {
            measure(
                &cut(parse(S2_CUSTODY, delay_ms)),
                &format!("{window} k2 delai_ms={delay_ms}"),
                expected,
            );
        }
    }
    println!("ecritures_state={S2_STATE_WRITES}");
}
