//! Chiffre clé n° 2, grille sur `Reconciler` pur : `Range` contre
//! `NaiveHeads` et `NaiveIds`, deux journaux en mémoire, sans réseau simulé.
//!
//! `cargo bench -p mx-sync --bench grille` (voir `scripts/mesures-grille.sh`). Un banc et non un
//! exemple : `VerifiedOp::assume_verified` n'est permis que dans le code de test (`check-deps`).
//! Variables : `MX_SIZES` (10000,100000,1000000), `MX_PCTS` en pour mille (1,10,100),
//! `MX_PROFILES` (recents,eparpilles ; `uncote` : un seul pair a écrit), `MX_SHAPES` (moyenne), `MX_BUDGETS` (200), `MX_SEEDS` (5),
//! `MX_FIRST_SEED` (1 : première graine, pour découper une campagne),
//! `MX_OP_BYTES` (160), `MX_CAP_SECS` (900 : durée maximale d'une session), `MX_METHODS`
//! (les trois), `MX_LIST_CAP` (plafond de liste de `Range`, celui par défaut sinon).
//! 160 o par opération transférée : l'enveloppe compressée d'une `obs` de 64 o (161 o, `docs/RESULTATS.md`).
//!
//! Chaque cellule rejoue les trois méthodes sur le même journal, le même budget et la même
//! graine, puis contrôle que la session se termine et que les deux ensembles de différences sont
//! exactement ceux que le générateur a posés. Une cellule qui échoue est publiée « non
//! convergé », jamais omise.

use std::collections::HashSet;
use std::time::Instant;

use mx_core::{
    Attestation, EntityName, Hlc, NodeId, OpId, Operation, Priority, PublicKey, Signature,
    VerifiedOp,
};
use mx_ports::{Reconciler, Store, SyncMessage};
use mx_store_mem::MemStore;
use mx_sync::{NaiveHeads, NaiveIds, RangeConfig, RangeReconciler};

const NODE_A: NodeId = NodeId([0xa1; 32]);
const NODE_B: NodeId = NodeId([0xb2; 32]);
const AUTHOR: PublicKey = PublicKey([9; 32]);
const BASE_HLC: u64 = 1_700_000_000_000;

/// Une demande d'opérations : 16 o d'en-tête (comme `ASK_OVERHEAD` de `NaiveHeads`), 8 références
/// de 32 o au plus par message.
const REQ_OVERHEAD: usize = 16;
const REQ_REFS: usize = 8;
const REF_BYTES: usize = 32;

const METHODS: [&str; 3] = ["Range", "NaiveHeads", "NaiveIds"];

/// Méthodes à rejouer (`MX_METHODS`, toutes par défaut) et plafond de liste de `Range`
/// (`MX_LIST_CAP`, celui de `RangeConfig::default()` par défaut).
fn chosen_methods() -> Vec<&'static str> {
    let wanted: Vec<String> = env_list("MX_METHODS", "Range,NaiveHeads,NaiveIds");
    METHODS
        .into_iter()
        .filter(|method| wanted.iter().any(|name| name == method))
        .collect()
}

fn range_reconciler() -> RangeReconciler {
    let config = env_list("MX_LIST_CAP", "")
        .first()
        .map_or_else(RangeConfig::new, |&cap| {
            RangeConfig::new().with_max_listed_ids(cap)
        });
    RangeReconciler::new(config)
}

struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound.max(1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
    Recent,
    Scattered,
    /// Un seul pair a écrit pendant la coupure : les `d x N` opérations les plus récentes, contiguës,
    /// sont toutes à A ; B n'a rien de propre.
    OneSide,
}

impl Profile {
    fn name(self) -> &'static str {
        match self {
            Self::Recent => "recents",
            Self::Scattered => "eparpilles",
            Self::OneSide => "uncote",
        }
    }
}

/// Forme du DAG : opérations par entité `state` et part d'entités `obs` (une opération chacune).
#[derive(Clone, Copy)]
struct Shape {
    name: &'static str,
    chain: usize,
    obs_percent: usize,
}

const SHAPES: [Shape; 5] = [
    Shape {
        name: "moyenne",
        chain: 16,
        obs_percent: 20,
    },
    Shape {
        name: "courte",
        chain: 2,
        obs_percent: 20,
    },
    Shape {
        name: "longue",
        chain: 256,
        obs_percent: 20,
    },
    Shape {
        name: "obs",
        chain: 16,
        obs_percent: 80,
    },
    Shape {
        name: "etat",
        chain: 16,
        obs_percent: 0,
    },
];

struct Rec {
    entity: usize,
    obs: bool,
    hlc: u64,
    id: [u8; 32],
    parent: Option<[u8; 32]>,
    priority: Priority,
}

struct Universe {
    recs: Vec<Rec>,
    /// Indice des opérations de chaque entité, dans l'ordre de la chaîne.
    chains: Vec<Vec<usize>>,
}

fn id_of(seed: u64, index: usize) -> [u8; 32] {
    let mut rng = SplitMix(seed ^ (index as u64).wrapping_mul(0xd6e8_feb8_6659_fd93));
    let mut id = [0_u8; 32];
    for chunk in id.chunks_mut(8) {
        chunk.copy_from_slice(&rng.next().to_be_bytes());
    }
    id
}

fn pick_priority(rng: &mut SplitMix) -> Priority {
    match rng.below(100) {
        0..=1 => Priority::Flash,
        2..=19 => Priority::Immediate,
        _ => Priority::Routine,
    }
}

/// `total` opérations : entités `obs` d'une opération, chaînes `state` de `shape.chain`
/// opérations, chaque opération citant la précédente de sa chaîne. Chaque entité a un seul
/// niveau de priorité, une fenêtre d'activité d'un cinquantième de la durée totale placée au
/// hasard.
fn universe(total: usize, shape: Shape, seed: u64) -> Universe {
    let mut rng = SplitMix(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) ^ 0x6d78_7379);
    let horizon = (total as u64).saturating_mul(10).max(1_000);
    let window = (horizon / 50).max(1);
    let obs_count = total * shape.obs_percent / 100;
    let state_count = total - obs_count;
    let mut recs: Vec<Rec> = Vec::with_capacity(total);
    let mut chains: Vec<Vec<usize>> = Vec::new();
    for _ in 0..obs_count {
        let entity = chains.len();
        chains.push(vec![recs.len()]);
        recs.push(Rec {
            entity,
            obs: true,
            hlc: BASE_HLC + rng.below(horizon),
            id: id_of(seed, recs.len()),
            parent: None,
            priority: pick_priority(&mut rng),
        });
    }
    let mut left = state_count;
    while left > 0 {
        let len = left.min(shape.chain);
        left -= len;
        let entity = chains.len();
        let start = rng.below(horizon);
        let step = (window / len as u64).max(1);
        let priority = pick_priority(&mut rng);
        let mut chain = Vec::with_capacity(len);
        let mut parent = None;
        for k in 0..len {
            let index = recs.len();
            let id = id_of(seed, index);
            let hlc = BASE_HLC + start + (k as u64) * step + rng.below(step);
            chain.push(index);
            recs.push(Rec {
                entity,
                obs: false,
                hlc,
                id,
                parent,
                priority,
            });
            parent = Some(id);
        }
        chains.push(chain);
    }
    Universe { recs, chains }
}

/// Opérations propres à chaque pair : ensembles clos par descendance (une opération propre à A
/// n'a que des descendants propres à A).
struct Gaps {
    a: Vec<usize>,
    b: Vec<usize>,
}

fn gaps(universe: &Universe, profile: Profile, per_side: usize, seed: u64) -> Gaps {
    let mut gaps = Gaps {
        a: Vec::new(),
        b: Vec::new(),
    };
    let mut side_of: Vec<Option<bool>> = vec![None; universe.chains.len()];
    let push = |gaps: &mut Gaps, side_of: &mut [Option<bool>], entity: usize, index: usize| {
        let to_a = *side_of
            .get(entity)
            .copied()
            .flatten()
            .get_or_insert(gaps.a.len() <= gaps.b.len());
        if let Some(slot) = side_of.get_mut(entity) {
            *slot = Some(to_a);
        }
        if to_a {
            gaps.a.push(index);
        } else {
            gaps.b.push(index);
        }
    };
    match profile {
        Profile::Recent => {
            let mut order: Vec<usize> = (0..universe.recs.len()).collect();
            order.sort_by_key(|&index| std::cmp::Reverse(universe.recs.get(index).map(|r| r.hlc)));
            for index in order.into_iter().take(2 * per_side) {
                if let Some(rec) = universe.recs.get(index) {
                    push(&mut gaps, &mut side_of, rec.entity, index);
                }
            }
        }
        Profile::OneSide => {
            let mut order: Vec<usize> = (0..universe.recs.len()).collect();
            order.sort_by_key(|&index| std::cmp::Reverse(universe.recs.get(index).map(|r| r.hlc)));
            gaps.a = order.into_iter().take(per_side).collect();
        }
        Profile::Scattered => {
            let mut rng = SplitMix(seed ^ 0x5ca7_7e12);
            let mut entities: Vec<usize> = (0..universe.chains.len()).collect();
            for at in (1..entities.len()).rev() {
                let other = usize::try_from(rng.below(at as u64 + 1)).unwrap_or(0);
                entities.swap(at, other);
            }
            for entity in entities {
                let taken = gaps.a.len() + gaps.b.len();
                if taken >= 2 * per_side {
                    break;
                }
                let Some(chain) = universe.chains.get(entity) else {
                    continue;
                };
                let wanted = 1 + usize::try_from(rng.below(3)).unwrap_or(0);
                let tail = wanted.min(chain.len()).min(2 * per_side - taken);
                let from = chain.len() - tail;
                for &index in chain.get(from..).unwrap_or(&[]) {
                    push(&mut gaps, &mut side_of, entity, index);
                }
            }
        }
    }
    gaps
}

fn verified(universe: &Universe, index: usize) -> Option<VerifiedOp> {
    let rec = universe.recs.get(index)?;
    let class = if rec.obs { "obs" } else { "state" };
    let entity: EntityName = format!("/t1/c1/{class}/track/e{}", rec.entity)
        .parse()
        .ok()?;
    let parents: Vec<OpId> = rec.parent.map(OpId).into_iter().collect();
    let op = Operation::new(
        entity,
        parents,
        Hlc::from_raw(rec.hlc),
        AUTHOR,
        rec.priority,
        vec![],
    )
    .ok()?;
    Some(VerifiedOp::assume_verified(
        OpId(rec.id),
        op,
        Attestation::Unit(Signature([0; 64])),
    ))
}

fn build(universe: &Universe, other: &HashSet<usize>) -> MemStore {
    let mut store = MemStore::new();
    for index in 0..universe.recs.len() {
        if other.contains(&index) {
            continue;
        }
        if let Some(op) = verified(universe, index) {
            store.insert(op).expect("insertion");
        }
    }
    store
}

#[derive(Default, Clone)]
struct Outcome {
    converged: bool,
    reason: String,
    recon_a_to_b: usize,
    recon_b_to_a: usize,
    rounds: usize,
    send_a: usize,
    send_b: usize,
    request_a: usize,
    request_b: usize,
    overlap: usize,
    union: usize,
    micros: u64,
}

struct Truth<'a> {
    a_only: &'a HashSet<OpId>,
    b_only: &'a HashSet<OpId>,
}

fn session<R: Reconciler>(
    mut a: R,
    mut b: R,
    store_a: &dyn Store,
    store_b: &dyn Store,
    budget: usize,
    truth: &Truth<'_>,
    cap_secs: u64,
) -> Outcome {
    let mut out = Outcome::default();
    let started = Instant::now();
    let (mut send_a, mut send_b): (HashSet<OpId>, HashSet<OpId>) = (HashSet::new(), HashSet::new());
    let (mut req_a, mut req_b): (HashSet<OpId>, HashSet<OpId>) = (HashSet::new(), HashSet::new());
    let finish = |mut out: Outcome, ok: bool, reason: &str| {
        out.micros = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        out.converged = ok;
        reason.clone_into(&mut out.reason);
        out
    };
    let Ok(mut message) = a.initiate(store_a, &NODE_B, budget) else {
        return finish(out, false, "ouverture refusée");
    };
    let mut previous: Option<(Vec<u8>, Vec<u8>)> = None;
    loop {
        out.rounds += 1;
        if started.elapsed().as_secs() > cap_secs {
            return finish(out, false, "délai dépassé");
        }
        if message.bytes.len() > budget {
            return finish(out, false, "message au-dessus du budget");
        }
        out.recon_a_to_b += message.bytes.len();
        let Ok(step) = b.handle(store_b, &NODE_A, &message, budget) else {
            return finish(out, false, "le répondeur n'a pas lu le message");
        };
        send_b.extend(step.to_send.iter().copied());
        req_b.extend(step.to_request.iter().copied());
        let Some(reply) = step.reply else {
            return finish(out, false, "le répondeur n'a pas répondu");
        };
        if reply.bytes.len() > budget {
            return finish(out, false, "réponse au-dessus du budget");
        }
        out.recon_b_to_a += reply.bytes.len();
        let turn = (message.bytes.clone(), reply.bytes.clone());
        if previous.as_ref() == Some(&turn) {
            return finish(out, false, "tour répété");
        }
        previous = Some(turn);
        let Ok(step) = a.handle(store_a, &NODE_B, &reply, budget) else {
            return finish(out, false, "l'initiateur n'a pas lu la réponse");
        };
        send_a.extend(step.to_send.iter().copied());
        req_a.extend(step.to_request.iter().copied());
        match step.reply {
            Some(SyncMessage { bytes }) => message = SyncMessage { bytes },
            None => break,
        }
    }
    let a_only: HashSet<OpId> = send_a.union(&req_b).copied().collect();
    let b_only: HashSet<OpId> = send_b.union(&req_a).copied().collect();
    out.send_a = send_a.len();
    out.send_b = send_b.len();
    out.request_a = req_a.len();
    out.request_b = req_b.len();
    out.union = a_only.len() + b_only.len();
    out.overlap = send_a.intersection(&req_b).count() + send_b.intersection(&req_a).count();
    if &a_only != truth.a_only || &b_only != truth.b_only {
        let missing =
            truth.a_only.difference(&a_only).count() + truth.b_only.difference(&b_only).count();
        let extra =
            a_only.difference(truth.a_only).count() + b_only.difference(truth.b_only).count();
        let reason = format!("ensembles différents ({missing} manquantes, {extra} en trop)");
        return finish(out, false, &reason);
    }
    finish(out, true, "")
}

fn requests(count: usize) -> (usize, usize) {
    let messages = count.div_ceil(REQ_REFS);
    (messages, messages * REQ_OVERHEAD + count * REF_BYTES)
}

/// Mesures d'une session, une fois le coût des demandes et des opérations ajouté.
struct Costs {
    recon: usize,
    asks: usize,
    ops: usize,
    total: usize,
    rtt_recon: usize,
    rtt_total: usize,
}

fn costs(out: &Outcome, op_bytes: usize) -> Costs {
    let recon = out.recon_a_to_b + out.recon_b_to_a;
    let asks = requests(out.request_a).1 + requests(out.request_b).1;
    let transferred = out.union;
    let ops = transferred * op_bytes;
    Costs {
        recon,
        asks,
        ops,
        total: recon + asks + ops,
        rtt_recon: out.rounds,
        rtt_total: out.rounds + usize::from(transferred > 0),
    }
}

/// Rang le plus proche : `ceil(len × numérateur / dénominateur)`, donc le maximum pour le p99
/// quand il y a moins de 100 graines.
fn percentile(values: &mut [u64], numerator: usize, denominator: usize) -> u64 {
    values.sort_unstable();
    if values.is_empty() {
        return 0;
    }
    let rank = (values.len() * numerator).div_ceil(denominator);
    values
        .get(rank.saturating_sub(1).min(values.len() - 1))
        .copied()
        .unwrap_or(0)
}

fn env_list<T: std::str::FromStr>(key: &str, default: &str) -> Vec<T> {
    std::env::var(key)
        .unwrap_or_else(|_| default.to_owned())
        .split(',')
        .filter_map(|part| part.trim().parse().ok())
        .collect()
}

fn label(size: usize, permille: usize, profile: Profile, shape: Shape, budget: usize) -> String {
    format!(
        "n={size} d={}.{}% {} forme={} budget={budget}",
        permille / 10,
        permille % 10,
        profile.name(),
        shape.name
    )
}

struct Cell {
    method: &'static str,
    seeds: usize,
    failures: Vec<String>,
    metrics: Vec<(&'static str, Vec<u64>)>,
}

fn emit(prefix: &str, cell: &mut Cell) {
    let method = cell.method;
    if !cell.failures.is_empty() {
        println!(
            "{prefix} {method} non convergé ({}/{} graines : {})",
            cell.failures.len(),
            cell.seeds,
            cell.failures.join(" ; ")
        );
    }
    for (name, values) in &mut cell.metrics {
        if values.is_empty() {
            continue;
        }
        let unit = if *name == "temps_ms" {
            "ms"
        } else if name.starts_with("rtt") {
            "rtt"
        } else if name.ends_with("_n") {
            "ops"
        } else {
            "o"
        };
        let median = percentile(values, 1, 2);
        let p99 = percentile(values, 99, 100);
        println!(
            "{prefix} {method} {name} : médiane {median} {unit}  p99 {p99} {unit} | graines convergées {}/{}",
            values.len(),
            cell.seeds
        );
    }
}

fn main() {
    let sizes: Vec<usize> = env_list("MX_SIZES", "10000,100000,1000000");
    let permilles: Vec<usize> = env_list("MX_PCTS", "1,10,100");
    let budgets: Vec<usize> = env_list("MX_BUDGETS", "200");
    let seeds: u64 = env_list("MX_SEEDS", "5").first().copied().unwrap_or(5);
    let op_bytes: usize = env_list("MX_OP_BYTES", "160")
        .first()
        .copied()
        .unwrap_or(160);
    let cap_secs: u64 = env_list("MX_CAP_SECS", "900")
        .first()
        .copied()
        .unwrap_or(900);
    let profile_names: Vec<String> = env_list("MX_PROFILES", "recents,eparpilles");
    let shape_names: Vec<String> = env_list("MX_SHAPES", "moyenne");
    println!(
        "# grille : tailles {sizes:?}, écarts (pour mille) {permilles:?}, budgets {budgets:?}, \
         {seeds} graines, {op_bytes} o par opération, plafond {cap_secs} s par session"
    );
    for &size in &sizes {
        for shape_name in &shape_names {
            let Some(&shape) = SHAPES.iter().find(|shape| shape.name == shape_name) else {
                println!("# forme inconnue : {shape_name}");
                continue;
            };
            for profile_name in &profile_names {
                let profile = match profile_name.as_str() {
                    "recents" => Profile::Recent,
                    "eparpilles" => Profile::Scattered,
                    "uncote" => Profile::OneSide,
                    other => {
                        println!("# profil inconnu : {other}");
                        continue;
                    }
                };
                for &permille in &permilles {
                    run_cell(
                        size, permille, profile, shape, &budgets, seeds, op_bytes, cap_secs,
                    );
                }
            }
        }
    }
    println!("fin : grille terminée");
}

#[expect(
    clippy::too_many_arguments,
    reason = "paramètres de la grille, passés tels quels"
)]
fn run_cell(
    size: usize,
    permille: usize,
    profile: Profile,
    shape: Shape,
    budgets: &[usize],
    seeds: u64,
    op_bytes: usize,
    cap_secs: u64,
) {
    let per_side = (size * permille / 1000).max(1);
    let mut cells: Vec<(usize, Vec<Cell>)> = budgets
        .iter()
        .map(|&budget| {
            let cells = chosen_methods()
                .into_iter()
                .map(|method| Cell {
                    method,
                    seeds: usize::try_from(seeds).unwrap_or(0),
                    failures: Vec::new(),
                    metrics: [
                        "octets_total",
                        "octets_reconciliation",
                        "octets_demandes",
                        "octets_operations",
                        "rtt_total",
                        "rtt_reconciliation",
                        "ops_n",
                        "chevauchement_n",
                        "temps_ms",
                    ]
                    .into_iter()
                    .map(|name| (name, Vec::new()))
                    .collect(),
                })
                .collect();
            (budget, cells)
        })
        .collect();
    let first: u64 = env_list("MX_FIRST_SEED", "1").first().copied().unwrap_or(1);
    for seed in (first..).take(usize::try_from(seeds).unwrap_or(0)) {
        let started = Instant::now();
        let world = universe(size + per_side, shape, seed);
        let gap = gaps(&world, profile, per_side, seed);
        let own_a: HashSet<usize> = gap.a.iter().copied().collect();
        let own_b: HashSet<usize> = gap.b.iter().copied().collect();
        let truth_a: HashSet<OpId> = own_a
            .iter()
            .filter_map(|&i| world.recs.get(i).map(|r| OpId(r.id)))
            .collect();
        let truth_b: HashSet<OpId> = own_b
            .iter()
            .filter_map(|&i| world.recs.get(i).map(|r| OpId(r.id)))
            .collect();
        let store_a = build(&world, &own_b);
        let store_b = build(&world, &own_a);
        eprintln!(
            "[{} graine {seed}] jeu de {} opérations construit en {:.1} s (propres : A {}, B {})",
            label(size, permille, profile, shape, 0),
            world.recs.len(),
            started.elapsed().as_secs_f64(),
            own_a.len(),
            own_b.len()
        );
        let truth = Truth {
            a_only: &truth_a,
            b_only: &truth_b,
        };
        for (budget, row) in &mut cells {
            let budget = *budget;
            for cell in row.iter_mut() {
                let outcome = match cell.method {
                    "Range" => session(
                        range_reconciler(),
                        range_reconciler(),
                        &store_a,
                        &store_b,
                        budget,
                        &truth,
                        cap_secs,
                    ),
                    "NaiveHeads" => session(
                        NaiveHeads::default(),
                        NaiveHeads::default(),
                        &store_a,
                        &store_b,
                        budget,
                        &truth,
                        cap_secs,
                    ),
                    _ => session(
                        NaiveIds::default(),
                        NaiveIds::default(),
                        &store_a,
                        &store_b,
                        budget,
                        &truth,
                        cap_secs,
                    ),
                };
                eprintln!(
                    "  {} b={budget} graine {seed} : {} en {:.1} s",
                    cell.method,
                    if outcome.converged {
                        "convergé".to_owned()
                    } else {
                        format!("NON CONVERGÉ ({})", outcome.reason)
                    },
                    f64::from(u32::try_from(outcome.micros / 1000).unwrap_or(u32::MAX)) / 1000.0
                );
                if !outcome.converged {
                    cell.failures
                        .push(format!("graine {seed} : {}", outcome.reason));
                    continue;
                }
                let costs = costs(&outcome, op_bytes);
                let values = [
                    costs.total,
                    costs.recon,
                    costs.asks,
                    costs.ops,
                    costs.rtt_total,
                    costs.rtt_recon,
                    outcome.union,
                    outcome.overlap,
                    usize::try_from(outcome.micros / 1000).unwrap_or(usize::MAX),
                ];
                for ((_, series), value) in cell.metrics.iter_mut().zip(values) {
                    series.push(value as u64);
                }
            }
        }
    }
    for (budget, row) in &mut cells {
        let prefix = label(size, permille, profile, shape, *budget);
        for cell in row.iter_mut() {
            emit(&prefix, cell);
        }
    }
}
