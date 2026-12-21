//! Mémoire du moteur en profil de classe 0 (#241) : pic de tas (`M_pic`), tas retenu
//! (`M_stable`), journal seul (`M_journal`), tas du moteur sans le journal (`M_moteur`) et surplus
//! passager (`M_transitoire` = `M_pic` - `M_stable`), du premier `FrameReceived` à la fin du
//! recalcul de révocation, `Tick` d'étalement compris ; `M_recalc` : pic de tas de la seule
//! révocation et de son recalcul, au-dessus du tas retenu avant elle (`M_transitoire` retient
//! aussi le pic de l'admission).
//!
//! Hors workspace : l'allocateur de comptage est un `unsafe impl GlobalAlloc`, interdit par
//! `unsafe_code = "forbid"` du workspace. Il ne sert qu'ici, jamais dans le cœur. Le scénario
//! est celui de l'exemple de temps `mx-sim/examples/mesures_classe0` (même fichier, inclus).
//!
//! `cargo run --release --manifest-path tools/mesure-alloc/Cargo.toml` (voir
//! `scripts/mesures-classe0.sh`). Variable : `MX_SEEDS` (10).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use mx_engine::EngineConfig;

#[path = "../../../crates/mx-sim/examples/mesures_classe0/scenario.rs"]
mod scenario;
#[path = "../../../crates/mx-sim/examples/mesures_5b/scenario.rs"]
mod scenario_5b;
#[path = "../../../crates/mx-sim/examples/mesures_classe0/stats.rs"]
mod stats;

use scenario::{Generator, Order, Workload};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

/// Compte les octets vivants et leur maximum ; délègue tout à `System`.
#[derive(Debug)]
struct Counting;

fn grow(by: usize) {
    let live = LIVE.fetch_add(by, Relaxed) + by;
    PEAK.fetch_max(live, Relaxed);
}

#[expect(
    unsafe_code,
    reason = "un allocateur global est un trait unsafe ; cet outil hors workspace est son seul porteur"
)]
// SAFETY: chaque méthode transmet telle quelle la demande à `System`, qui respecte le contrat
// de `GlobalAlloc`, et ne fait que compter les octets.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: même `layout` que l'appelant, contrat de `GlobalAlloc::alloc`.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            grow(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` vient de `alloc` avec ce `layout`, contrat de `GlobalAlloc::dealloc`.
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Relaxed);
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: même `layout` que l'appelant.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            grow(layout.size());
        }
        ptr
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: `ptr` et `layout` viennent d'une allocation de cet allocateur.
        let moved = unsafe { System.realloc(ptr, layout, new_size) };
        if !moved.is_null() {
            LIVE.fetch_sub(layout.size(), Relaxed);
            grow(new_size);
        }
        moved
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn live() -> usize {
    LIVE.load(Relaxed)
}

fn reset_peak() {
    PEAK.store(live(), Relaxed);
}

fn peak() -> usize {
    PEAK.load(Relaxed)
}

/// Octets de tas, au-dessus de l'état de départ.
struct Heap {
    /// Pic pendant l'admission des opérations.
    ingest_peak: usize,
    /// Retenu après l'admission, avant la révocation.
    stable: usize,
    /// Pic pendant la révocation et son recalcul.
    revoke_peak: usize,
    /// Journal seul : les mêmes opérations dans un `MemStore`.
    journal: usize,
}

fn measure(config: &EngineConfig, workload: Workload) -> Heap {
    let per_tick = scenario::verifs_per_tick(config);

    let mut generator = Generator::new(workload);
    let revocation = generator.revocation();
    let base = live();
    let mut node = scenario::node(*config, &generator);
    reset_peak();
    scenario::admit_all(&mut node, &mut generator, per_tick);
    let ingest_peak = peak() - base;
    let stable = live() - base;
    reset_peak();
    let mut published = scenario::receive(&mut node, revocation);
    while node.awaiting_recalc() > 0 {
        published += scenario::tick(&mut node);
    }
    let expected = if workload.ops > 1 {
        workload.entities
    } else {
        0
    };
    assert_eq!(
        published, expected,
        "toutes les entités doivent être recalculées"
    );
    let revoke_peak = peak() - base;
    drop(node);

    let mut generator = Generator::new(workload);
    let base = live();
    let store = scenario::journal_only(&mut generator);
    let journal = live() - base;
    drop(store);

    Heap {
        ingest_peak,
        stable,
        revoke_peak,
        journal,
    }
}

fn octets(value: usize) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

fn report(label: &str, config: &EngineConfig, entities: usize, ops: usize, seeds: u64) {
    let (mut pic, mut stable, mut journal, mut engine, mut transient, mut recalc) = (
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    for seed in 1..=seeds {
        let workload = Workload {
            entities,
            ops,
            order: Order::RoundRobin,
            seed,
        };
        let heap = measure(config, workload);
        let peak = heap.ingest_peak.max(heap.revoke_peak);
        pic.push(octets(peak));
        transient.push(octets(peak.saturating_sub(heap.stable)));
        recalc.push(octets(heap.revoke_peak.saturating_sub(heap.stable)));
        stable.push(octets(heap.stable));
        journal.push(octets(heap.journal));
        engine.push(octets(heap.stable.saturating_sub(heap.journal)));
    }
    let tag = format!("{label} {entities} entités x {ops} ops");
    stats::line(&format!("M_pic {tag}"), "o", &pic);
    stats::line(&format!("M_stable {tag}"), "o", &stable);
    stats::line(&format!("M_journal {tag}"), "o", &journal);
    stats::line(&format!("M_moteur {tag}"), "o", &engine);
    stats::line(&format!("M_transitoire {tag}"), "o", &transient);
    stats::line(&format!("M_recalc {tag}"), "o", &recalc);
}

/// Même découpage de tas que [`measure`], pour le protocole de la tranche 5b (retrait ACL ou
/// révocation d'administrateur au seuil `k_admin = 2`).
fn measure_5b(config: &EngineConfig, workload: scenario_5b::Workload) -> Heap {
    let per_tick = scenario_5b::verifs_per_tick(config);

    let mut generator = scenario_5b::Generator::new(workload);
    let base = live();
    let mut node = scenario_5b::node(*config, &generator);
    reset_peak();
    scenario_5b::admit_all(&mut node, &mut generator, per_tick);
    let ingest_peak = peak() - base;
    let stable = live() - base;
    reset_peak();
    let frames = generator.trigger_frames();
    let published = scenario_5b::revoke(&mut node, frames);
    assert_eq!(
        published,
        scenario_5b::expected(workload),
        "toutes les entités doivent être recalculées"
    );
    let revoke_peak = peak() - base;
    drop(node);

    let mut generator = scenario_5b::Generator::new(workload);
    let base = live();
    let store = scenario_5b::journal_only(&mut generator);
    let journal = live() - base;
    drop(store);

    Heap {
        ingest_peak,
        stable,
        revoke_peak,
        journal,
    }
}

fn report_5b(config: &EngineConfig, workload: scenario_5b::Workload, seeds: u64) {
    let seeds = if workload.entities * workload.ops >= 10_000 {
        seeds.min(5)
    } else {
        seeds
    };
    let (mut pic, mut stable, mut journal, mut engine, mut transient, mut recalc) = (
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    for seed in 1..=seeds {
        let heap = measure_5b(config, scenario_5b::Workload { seed, ..workload });
        let peak = heap.ingest_peak.max(heap.revoke_peak);
        pic.push(octets(peak));
        transient.push(octets(peak.saturating_sub(heap.stable)));
        recalc.push(octets(heap.revoke_peak.saturating_sub(heap.stable)));
        stable.push(octets(heap.stable));
        journal.push(octets(heap.journal));
        engine.push(octets(heap.stable.saturating_sub(heap.journal)));
    }
    let tag = format!(
        "{} {} entités x {} ops",
        workload.case.label(),
        workload.entities,
        workload.ops
    );
    stats::line(&format!("M_pic {tag}"), "o", &pic);
    stats::line(&format!("M_stable {tag}"), "o", &stable);
    stats::line(&format!("M_journal {tag}"), "o", &journal);
    stats::line(&format!("M_moteur {tag}"), "o", &engine);
    stats::line(&format!("M_transitoire {tag}"), "o", &transient);
    stats::line(&format!("M_recalc {tag}"), "o", &recalc);
}

fn main() {
    let seeds: u64 = std::env::var("MX_SEEDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(10);
    let mode = std::env::var("MX_MODE").unwrap_or_default();
    if mode == "5b" {
        println!(
            "## Mémoire du moteur, tranche 5b (retrait ACL et révocation admin k_admin=2), \
             hôte (allocateur de comptage), {seeds} graines\n"
        );
        let class_0 = EngineConfig::class_0();
        for (entities, ops) in [(64, 20), (256, 20), (1_000, 20)] {
            for case in [
                scenario_5b::Case::AclRetraction,
                scenario_5b::Case::AdminThreshold,
            ] {
                report_5b(
                    &class_0,
                    scenario_5b::Workload {
                        case,
                        entities,
                        ops,
                        seed: 1,
                    },
                    seeds,
                );
            }
        }
        println!("\nfin : mesures terminées");
        return;
    }
    println!("## Mémoire du moteur, hôte (allocateur de comptage), {seeds} graines\n");
    let class_0 = EngineConfig::class_0();
    for (entities, ops) in [(8, 20), (64, 1), (64, 20), (256, 20), (1_000, 20)] {
        report("base", &scenario::baseline_config(), entities, ops, seeds);
        report("classe0", &class_0, entities, ops, seeds);
    }
    println!("\n## Cache d'états : balayage de la capacité, classe 0, 64 entités x 20 ops\n");
    for size in [
        Some(1),
        Some(2),
        Some(4),
        Some(8),
        Some(16),
        Some(32),
        Some(64),
        None,
    ] {
        let name = size.map_or_else(|| "illimité".to_owned(), |n| n.to_string());
        let config = scenario::class_0_with_cache(size);
        report(&format!("cache={name}"), &config, 64, 20, seeds);
    }
    println!(
        "
fin : mesures terminées"
    );
}
