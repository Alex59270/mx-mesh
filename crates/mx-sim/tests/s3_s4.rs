//! Scénarios S3 (compromission puis révocation à horizon) et S4 (perte définitive d'un nœud).

mod common;

use std::collections::BTreeSet;

use common::each_seed;
use mx_core::{EntityName, OpId, PublicKey};
use mx_engine::Ingestion;
use mx_ports::Store;
use mx_sim::scenario::{Run, Scenario, ScenarioError};
use mx_sim::{Simulation, TraceEntry, START};

const S4: &str = include_str!("../scenarios/S4-perte-noeud-garde.toml");

/// Indice de `t`, le nœud perdu, dans S4.
const LOST: usize = 4;
const SURVIVORS: [usize; 4] = [0, 1, 2, 3];

fn read(text: &str) -> Scenario {
    Scenario::parse(text).expect("lu")
}

fn entity(text: &str) -> EntityName {
    text.parse().expect("nom conforme")
}

/// Identifiants des opérations de `author` au journal de `node` sur l'entité `name`.
fn written(sim: &Simulation, node: usize, author: PublicKey, name: &str) -> BTreeSet<OpId> {
    let store = sim.engine(node).expect("nœud").store();
    let wanted = entity(name);
    store
        .sync_keys(None, usize::MAX)
        .expect("journal")
        .into_iter()
        .filter(|key| {
            store
                .get(&key.id)
                .expect("journal")
                .is_some_and(|op| op.op().author() == author && *op.op().id() == wanted)
        })
        .map(|key| key.id)
        .collect()
}

fn holds(sim: &Simulation, node: usize, op: &OpId) -> bool {
    let store = sim.engine(node).expect("nœud").store();
    store.get(op).expect("journal").is_some()
}

/// Opérations que la trace annonce sécurisées sur `node`.
fn announced(sim: &Simulation, node: usize) -> BTreeSet<OpId> {
    sim.trace()
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Secured { node: at, op, .. } if *at == node => Some(*op),
            _ => None,
        })
        .collect()
}

/// Ce que `t` a écrit, rangé par entité : `r1` bien avant la coupure, `r3` juste avant, `r2`
/// après.
struct Writes {
    early: BTreeSet<OpId>,
    last_second: BTreeSet<OpId>,
    stranded: BTreeSet<OpId>,
}

fn writes_of_the_lost_node(run: &Run) -> Writes {
    let sim = &run.simulation;
    let key = sim.key(LOST).expect("t");
    let of = |name| written(sim, LOST, key, name);
    Writes {
        early: of("/t1/c42/state/track/r1"),
        last_second: of("/t1/c42/state/track/r3"),
        stranded: of("/t1/c42/state/track/r2"),
    }
}

fn check_s4(seed: u64, run: &Run) {
    let sim = &run.simulation;
    let writes = writes_of_the_lost_node(run);
    assert_eq!(
        (
            writes.early.len(),
            writes.last_second.len(),
            writes.stranded.len()
        ),
        (20, 1, 5),
        "graine {seed}"
    );
    let engine = sim.engine(LOST).expect("t");
    let secured = announced(sim, LOST);
    for op in writes
        .early
        .iter()
        .chain(&writes.last_second)
        .chain(&writes.stranded)
    {
        assert_eq!(engine.is_secured(op), secured.contains(op), "graine {seed}");
    }

    assert!(writes.early.is_subset(&secured), "graine {seed} : r1");
    for op in &secured {
        for node in SURVIVORS {
            assert!(
                holds(sim, node, op),
                "graine {seed} : {op:?} sécurisée, absente du nœud {node}"
            );
        }
    }

    // Ne pas avoir été annoncée sécurisée ne prouve pas la perte : `r3` est partie à temps.
    for op in &writes.last_second {
        assert!(!secured.contains(op), "graine {seed} : {op:?}");
        assert!(
            SURVIVORS.iter().all(|&node| holds(sim, node, op)),
            "graine {seed} : {op:?}"
        );
    }

    for op in &writes.stranded {
        assert!(!secured.contains(op), "graine {seed} : {op:?}");
        for node in SURVIVORS {
            assert!(!holds(sim, node, op), "graine {seed} : nœud {node}");
        }
    }

    for node in SURVIVORS {
        assert_eq!(
            sim.published_state(node, &entity("/t1/c42/state/track/r1")),
            Some(&[19; 16][..]),
            "graine {seed}, nœud {node}"
        );
        assert_eq!(
            sim.published_state(node, &entity("/t1/c42/state/track/r2")),
            None,
            "graine {seed}, nœud {node}"
        );
    }
    for node in SURVIVORS {
        assert!(
            announced(sim, node).is_disjoint(&writes.stranded),
            "graine {seed} : nœud {node}"
        );
        let survivor = sim.engine(node).expect("nœud");
        assert!(!survivor.is_k_unreachable(), "graine {seed}");
    }
    assert!(
        !sim.trace()
            .iter()
            .any(|entry| matches!(entry, TraceEntry::Unsecured { .. })),
        "graine {seed}"
    );
    assert!(run.outcome.converged(), "graine {seed} : {:?}", run.outcome);
    assert!(run.outcome.t_converge.is_some(), "graine {seed}");
}

#[test]
fn s4_keeps_every_secured_state_of_the_lost_node_on_30_seeds() {
    let scenario = read(S4);
    let seeds: Vec<u64> = (1..=30).collect();
    assert_eq!(scenario.seeds(), seeds);
    each_seed(&seeds, |seed| {
        check_s4(seed, &scenario.run(seed).expect("exécution"));
    });
}

const S3: &str = include_str!("../scenarios/S3-compromission-revocation.toml");

/// Indices de S3. Le nœud compromis est le 4 ; la coupure tient `b` à l'écart.
const HONEST: [usize; 4] = [0, 1, 2, 3];
const A: usize = 2;
const B: usize = 3;

/// Horizon de la révocation de S3, en millisecondes de simulation.
const HORIZON_MS: u64 = 60_000;
/// Longueur des contenus que `c` écrit après l'horizon, qu'aucune autre écriture n'a.
const BEYOND: usize = 20;

const H1: &str = "/t1/c42/state/track/h1";
const C1: &str = "/t1/c42/state/track/c1";
const SHARED: &str = "/t1/c42/state/track/shared";
const ONLY_AFTER: [&str; 3] = [
    "/t1/c42/state/track/c2",
    "/t1/c42/state/track/c3",
    "/t1/c42/obs/track/o1",
];

/// L'écriture de `a` sur `shared`, seule de S3 à pouvoir descendre d'une écriture retirée.
const WRITE_ON_TOP: &str = r#"[[events]]
kind = "write"
at_ms = 130_000
node = "a"
entity = "/t1/c42/state/track/shared"
priority = "routine"
payload_o = 16
"#;

fn without_the_write_on_top() -> String {
    assert!(S3.contains(WRITE_ON_TOP));
    S3.replace(WRITE_ON_TOP, "")
}

fn published(sim: &Simulation, node: usize, name: &str) -> Option<Vec<u8>> {
    sim.published_state(node, &entity(name)).map(<[u8]>::to_vec)
}

/// Ce que tout nœud honnête publie, avec ou sans convergence : rien d'écrit après l'horizon, et
/// les valeurs valides.
fn check_withdrawal(seed: u64, run: &Run) {
    let sim = &run.simulation;
    for node in [0, 1, A] {
        assert!(
            sim.published(node)
                .iter()
                .any(|update| update.value.len() == BEYOND),
            "graine {seed}, nœud {node} : rien à retirer"
        );
    }
    for node in HONEST {
        for name in [H1, C1, SHARED].into_iter().chain(ONLY_AFTER) {
            assert_ne!(
                published(sim, node, name).map(|value| value.len()),
                Some(BEYOND),
                "graine {seed}, nœud {node}, {name}"
            );
        }
        assert_eq!(
            published(sim, node, H1),
            Some(vec![9; 16]),
            "graine {seed}, nœud {node}"
        );
        assert_eq!(
            published(sim, node, C1),
            Some(vec![4; 12]),
            "graine {seed}, nœud {node}"
        );
        for name in ONLY_AFTER {
            assert_eq!(
                published(sim, node, name),
                None,
                "graine {seed}, nœud {node}, {name}"
            );
        }
    }
}

fn check_converged(seed: u64, run: &Run) {
    assert!(run.outcome.converged(), "graine {seed} : {:?}", run.outcome);
    assert!(run.outcome.t_converge.is_some(), "graine {seed}");
}

/// L'écriture de `a` sur `shared`, et si son parent est une écriture de `c` après l'horizon :
/// cela dépend de ce que `a` avait reçu à 130 s.
fn write_on_top(sim: &Simulation) -> (OpId, bool) {
    let ours = written(sim, A, sim.key(A).expect("a"), SHARED);
    assert_eq!(ours.len(), 1);
    let id = *ours.first().expect("écriture de a");
    let store = sim.engine(A).expect("a").store();
    let held = |id: &OpId| store.get(id).expect("journal").expect("détenue");
    let horizon = ((START.0 + HORIZON_MS) << 16) | 0xffff;
    let beyond = held(&id)
        .op()
        .parents()
        .iter()
        .any(|parent| held(parent).op().hlc().to_raw() > horizon);
    (id, beyond)
}

fn thirty_runs<T: Send>(text: &str, check: impl Fn(u64, Run) -> T + Sync) -> Vec<T> {
    let scenario = read(text);
    let seeds: Vec<u64> = (1..=30).collect();
    assert_eq!(scenario.seeds(), seeds);
    each_seed(&seeds, |seed| {
        check(seed, scenario.run(seed).expect("exécution"))
    })
}

#[test]
fn s3_withdraws_every_write_beyond_the_horizon_on_30_seeds() {
    thirty_runs(S3, |seed, run| check_withdrawal(seed, &run));
}

/// Comportement actuel, pas celui attendu : `b` n'a pas l'écriture retirée qui sert de parent, et
/// sans elle n'obtient jamais l'écriture honnête faite par-dessus (#521).
#[test]
fn s3_a_cut_off_node_never_gets_an_honest_write_made_on_top_of_a_withdrawn_one() {
    let on_top = thirty_runs(S3, |seed, run| {
        let sim = &run.simulation;
        let (id, beyond) = write_on_top(sim);
        for node in [0, 1, A] {
            assert!(holds(sim, node, &id), "graine {seed}, nœud {node}");
            assert_eq!(published(sim, node, SHARED), Some(vec![0; 16]));
        }
        assert_eq!(holds(sim, B, &id), !beyond, "graine {seed}");
        let kept = if beyond { 12 } else { 16 };
        assert_eq!(
            published(sim, B, SHARED),
            Some(vec![0; kept]),
            "graine {seed}"
        );
        assert_eq!(run.outcome.converged(), !beyond, "graine {seed}");
        let waited = sim.trace().iter().any(|entry| {
            matches!(entry, TraceEntry::Ingested {
                node,
                ingestion: Ingestion::AwaitingReferences { .. },
                ..
            } if *node == B)
        });
        assert!(!beyond || waited, "graine {seed}");
        beyond
    });
    assert!(on_top.contains(&true), "aucune graine ne montre le cas");
    assert!(on_top.contains(&false), "toutes les graines le montrent");
}

/// Défaut connu, suivi par #521. La liste est exacte : tout changement, dans un sens ou dans
/// l'autre, rend ce test rouge. Elle dépend des instants de réveil du moteur, qui décident de ce
/// que `a` a reçu quand il écrit : les graines en échec sont celles où il écrit sur une écriture
/// retirée.
#[test]
fn s3_converges_on_only_11_of_30_seeds_until_521() {
    let failing: Vec<u64> = thirty_runs(S3, |seed, run| (!run.outcome.converged()).then_some(seed))
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(
        failing,
        [1, 2, 3, 4, 5, 6, 7, 11, 12, 13, 15, 17, 20, 24, 25, 26, 28, 29, 30],
        "graines de S3 sans convergence changées (#521). Défaut corrigé : exiger `check_converged` \
         sur les 30 graines, puis mettre à jour L-32 et docs/RESULTATS.md. Sinon : expliquer \
         l'écart avant de toucher à la liste."
    );
}

#[test]
fn s3_converges_on_30_seeds_without_the_honest_write_on_top() {
    thirty_runs(&without_the_write_on_top(), |seed, run| {
        check_withdrawal(seed, &run);
        check_converged(seed, &run);
    });
}

/// `c` écrit en plus une observation avant l'horizon, puis d'autres après, que la révocation
/// retire. Si un nœud honnête a encore celle d'avant, tous finissent par la publier. Aux graines
/// où plus aucun ne l'a, `b` ne l'avait pas reçue avant sa coupure et les autres l'ont supplantée
/// par une plus récente : personne ne peut la rendre. La liste est exacte.
#[test]
fn s3_an_older_valid_observation_reaches_every_honest_node_while_one_still_holds_it() {
    let text = format!(
        "{}\n[[events]]\nkind = \"write\"\nat_ms = 40_000\nnode = \"c\"\n\
         entity = \"/t1/c42/obs/track/o1\"\npriority = \"routine\"\npayload_o = 12\n",
        without_the_write_on_top()
    );
    let name = "/t1/c42/obs/track/o1";
    let lost: Vec<u64> = thirty_runs(&text, |seed, run| {
        let sim = &run.simulation;
        let held = HONEST.iter().any(|&node| {
            let store = sim.engine(node).expect("nœud").store();
            let kept = store.latest_obs(&entity(name)).expect("journal");
            kept.is_some_and(|op| op.op().payload().len() == 12)
        });
        for node in HONEST {
            assert_eq!(
                published(sim, node, name),
                held.then(|| vec![0; 12]),
                "graine {seed}, nœud {node}"
            );
        }
        (!held).then_some(seed)
    })
    .into_iter()
    .flatten()
    .collect();
    assert_eq!(lost, [1, 6, 8, 14, 15, 17, 20, 21, 24, 25, 26, 30]);
}

const PAIR: &str = r#"
format_version = 1
name = "paire"
seeds = [1]
duration_ms = 60000

[[nodes]]
name = "admin"

[[nodes]]
name = "a"

[[nodes]]
name = "b"

[[links]]
name = "admin-a"
a = "admin"
b = "a"
latency_ms = 10

[[links]]
name = "a-b"
a = "a"
b = "b"
latency_ms = 10
"#;

fn lose(at: u64, node: &str) -> String {
    format!("\n[[events]]\nkind = \"lose\"\nat_ms = {at}\nnode = \"{node}\"\n")
}

fn write_by(at: u64, node: &str) -> String {
    format!(
        "\n[[events]]\nkind = \"write\"\nat_ms = {at}\nnode = \"{node}\"\n\
         entity = \"/t1/c42/state/track/r1\"\npriority = \"flash\"\npayload_o = 8\n"
    )
}

fn revoke(at: u64, writer: &str, target: &str, horizon: u64) -> String {
    format!(
        "\n[[events]]\nkind = \"revoke\"\nat_ms = {at}\nnode = \"{writer}\"\n\
         target = \"{target}\"\nhorizon_ms = {horizon}\n"
    )
}

fn link_event(kind: &str, at: u64, link: &str) -> String {
    format!("\n[[events]]\nkind = \"{kind}\"\nat_ms = {at}\nlink = \"{link}\"\n")
}

#[test]
fn a_lost_node_receives_nothing_more_and_does_not_count_for_convergence() {
    let text = format!("{PAIR}{}{}", lose(1000, "b"), write_by(2000, "a"));
    let mut trace = Vec::new();
    let run = read(&text).run_traced(1, &mut trace).expect("exécution");
    let operations: Vec<usize> = run.outcome.nodes.iter().map(|n| n.operations).collect();
    assert_eq!(operations, [1, 1, 0]);
    assert!(run.outcome.converged(), "{:?}", run.outcome);
    let trace = String::from_utf8(trace).expect("UTF-8");
    assert!(trace.contains(r#"{"type":"cut","t_ms":1000,"link":1}"#));
    assert!(!trace.contains(r#"{"type":"cut","t_ms":1000,"link":0}"#));
}

fn refused(events: &str) -> ScenarioError {
    Scenario::parse(&format!("{PAIR}{events}")).expect_err("refusé")
}

#[test]
fn a_lost_node_takes_no_further_part() {
    for (events, at) in [
        (
            format!("{}{}", lose(1000, "b"), write_by(2000, "b")),
            "events[1].node",
        ),
        (
            format!("{}{}", lose(1000, "b"), lose(2000, "b")),
            "events[1].node",
        ),
        (
            format!("{}{}", lose(1000, "admin"), revoke(2000, "admin", "a", 500)),
            "events[1].node",
        ),
        (
            format!("{}{}", lose(1000, "b"), link_event("restore", 2000, "a-b")),
            "events[1].link",
        ),
        (
            format!("{}{}", lose(1000, "a"), link_event("restore", 2000, "a-b")),
            "events[1].link",
        ),
    ] {
        match refused(&events) {
            ScenarioError::NodeLost { field, .. } => assert_eq!(field.to_string(), at),
            other => panic!("{other}"),
        }
    }
    let cut = format!("{}{}", lose(1000, "b"), link_event("cut", 2000, "a-b"));
    assert!(matches!(refused(&cut), ScenarioError::AlreadyCut { .. }));
}

#[test]
fn a_revocation_is_written_by_the_anchor_against_another_node_within_the_duration() {
    assert!(matches!(
        refused(&revoke(2000, "a", "b", 500)),
        ScenarioError::NotAdministrator { .. }
    ));
    assert!(matches!(
        refused(&revoke(2000, "admin", "admin", 500)),
        ScenarioError::AnchorTarget { .. }
    ));
    assert!(matches!(
        refused(&revoke(2000, "admin", "a", 60_001)),
        ScenarioError::AfterEnd { .. }
    ));
}

#[test]
fn the_revocation_horizon_includes_its_whole_millisecond() {
    for (horizon, kept) in [(1000, Some(&[0; 8][..])), (999, None)] {
        let text = format!(
            "{PAIR}{}{}",
            write_by(1000, "a"),
            revoke(2000, "admin", "a", horizon)
        );
        let run = read(&text).run(1).expect("exécution");
        let r1 = entity("/t1/c42/state/track/r1");
        for node in [0, 2] {
            assert_eq!(run.simulation.published_state(node, &r1), kept, "{horizon}");
        }
    }
}
