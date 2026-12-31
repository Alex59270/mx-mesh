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
//! `scripts/mesures-classe0.sh`). Variable : `MX_SEEDS` (10). Argument `purge` : la seule mesure
//! de la purge CRDT (`src/purge.rs`) ; `files` : la seule mesure d'une file pleine de la façade
//! (`src/files.rs`).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use mx_engine::EngineConfig;

#[cfg(test)]
mod file_noms;
mod files;
mod journal;
mod purge;
#[path = "../../../crates/mx-sim/examples/mesures_classe0/scenario.rs"]
mod scenario;
#[path = "../../../crates/mx-sim/examples/mesures_5b/scenario.rs"]
mod scenario_5b;
#[path = "../../../crates/mx-sim/examples/mesures_classe0/stats.rs"]
mod stats;
mod tour;

use scenario::{Generator, Order, Workload};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
std::thread_local! {
    static THREAD_ALLOC_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static THREAD_ALLOC_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static THREAD_ALLOC_LARGEST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static THREAD_LIVE: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// Compte les octets vivants et leur maximum ; délègue tout à `System`.
#[derive(Debug)]
struct Counting;

fn grow(by: usize) {
    let live = LIVE.fetch_add(by, Relaxed) + by;
    PEAK.fetch_max(live, Relaxed);
    #[cfg(test)]
    record_thread_alloc(by);
}

#[cfg(test)]
fn record_thread_alloc(bytes: usize) {
    let _ = THREAD_ALLOC_COUNT.try_with(|count| count.set(count.get().saturating_add(1)));
    let _ = THREAD_ALLOC_BYTES.try_with(|total| total.set(total.get().saturating_add(bytes)));
    let _ = THREAD_ALLOC_LARGEST.try_with(|largest| largest.set(largest.get().max(bytes)));
    record_thread_live(isize::try_from(bytes).unwrap_or(isize::MAX));
}

/// Octets vivants du seul fil courant : `LIVE` mêle les tests lancés en parallèle.
#[cfg(test)]
fn record_thread_live(delta: isize) {
    let _ = THREAD_LIVE.try_with(|live| live.set(live.get().saturating_add(delta)));
}

fn shrink(by: usize) {
    LIVE.fetch_sub(by, Relaxed);
    #[cfg(test)]
    record_thread_live(isize::try_from(by).map_or(isize::MIN, |by| -by));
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
        shrink(layout.size());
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
            shrink(layout.size());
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
    let bounded = scenario::bounds_verifs(config);

    let mut generator = Generator::new(workload);
    let revocation = generator.revocation();
    let base = live();
    let mut node = scenario::node(*config, &generator);
    reset_peak();
    scenario::admit_all(&mut node, &mut generator, bounded);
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
    let bounded = scenario_5b::bounds_verifs(config);

    let mut generator = scenario_5b::Generator::new(workload);
    let frames = generator.trigger_frames();
    let base = live();
    let mut node = scenario_5b::node(*config, &generator);
    reset_peak();
    scenario_5b::admit_all(&mut node, &mut generator, bounded);
    let ingest_peak = peak() - base;
    let stable = live() - base;
    reset_peak();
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("retard") => {
            let numbers: Vec<u64> = args[1..].iter().filter_map(|a| a.parse().ok()).collect();
            return tour::delays(&numbers);
        }
        Some("gardes") => return tour::held(),
        Some("journal") => return journal::run(&args[1..]),
        Some("retrait") => return tour::removal(),
        _ => {}
    }
    if std::env::args().nth(1).as_deref() == Some("purge") {
        purge::report();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("files") {
        files::report();
        return;
    }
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

#[cfg(test)]
mod tests {
    use std::hint::black_box;

    use mx_core::{
        DataClass, EntityName, EntityPrefix, Hlc, Millis, NodeId, OpId, OpMeta, Operation,
        Priority, PublicKey, VerifiedOp,
    };
    use mx_crypto::{seal_verified, Ed25519Signer};
    use mx_custody::StaticPolicy;
    use mx_engine::{encode_envelope_frame, EngineConfig};
    use mx_ports::{AccessPolicy, CustodyPolicy, Signer};
    use mx_registry::Registry;

    use super::scenario::{self, Generator, Order, Workload};
    use super::{THREAD_ALLOC_BYTES, THREAD_ALLOC_COUNT, THREAD_ALLOC_LARGEST, THREAD_LIVE};

    const THEATRE: &str = "t1";
    const HLC_BASE: u64 = 0x019b_76da_a800_0000;
    const ADMIN_A: [u8; 32] = [0xa1; 32];
    const ADMIN_B: [u8; 32] = [0xa2; 32];
    const ADMIN_C: [u8; 32] = [0xa3; 32];

    fn measure_allocations<R>(call: impl FnOnce() -> R) -> (R, usize, usize) {
        THREAD_ALLOC_COUNT.with(|count| count.set(0));
        THREAD_ALLOC_BYTES.with(|bytes| bytes.set(0));
        let result = call();
        let count = THREAD_ALLOC_COUNT.with(std::cell::Cell::get);
        let bytes = THREAD_ALLOC_BYTES.with(std::cell::Cell::get);
        (result, count, bytes)
    }

    fn key_seed(index: usize) -> [u8; 32] {
        let mut bytes = [0x11; 32];
        bytes[..8].copy_from_slice(&u64::try_from(index).unwrap_or(u64::MAX).to_be_bytes());
        bytes
    }

    fn admit(
        registry: &mut Registry,
        signer: &Ed25519Signer,
        entity: EntityName,
        payload: Vec<u8>,
        hlc: u64,
    ) {
        let op = Operation::new(
            entity,
            Vec::new(),
            Hlc::from_raw(hlc),
            signer.public_key(),
            Priority::Flash,
            payload,
        )
        .expect("opération de registre valide");
        let (_, verified) = seal_verified(op, signer).expect("signature valide");
        registry.admit(&verified).expect("admission valide");
    }

    fn assert_zero_alloc(label: &str, expected: bool, call: impl FnOnce() -> bool) {
        let (actual, alloc_count, alloc_bytes) = measure_allocations(call);
        assert_eq!(actual, expected, "{label} : verdict inattendu");
        assert_eq!(
            alloc_count, 0,
            "{label} : attendu 0 allocation, mesuré {alloc_count} ({alloc_bytes} o)"
        );
        assert_eq!(
            alloc_bytes, 0,
            "{label} : attendu 0 octet alloué, mesuré {alloc_bytes} o"
        );
    }

    #[test]
    fn counting_allocator_detects_real_heap_allocations() {
        let (buf, alloc_count, alloc_bytes) =
            measure_allocations(|| black_box(Vec::<u8>::with_capacity(64)));
        assert!(buf.capacity() >= 64);
        assert!(
            alloc_count >= 1 && alloc_bytes >= 64,
            "l'allocateur de comptage doit détecter les allocations (count={alloc_count}, bytes={alloc_bytes})"
        );
    }

    #[test]
    fn is_authorized_and_can_write_perform_zero_allocations_on_100_and_1000_acl_rules() {
        let admin_a = Ed25519Signer::from_seed(ADMIN_A);
        let admin_b = Ed25519Signer::from_seed(ADMIN_B);
        let admin_c = Ed25519Signer::from_seed(ADMIN_C);

        for rule_count in [100_usize, 1_000] {
            let mut registry = Registry::new(
                THEATRE,
                [
                    admin_a.public_key(),
                    admin_b.public_key(),
                    admin_c.public_key(),
                ],
            )
            .expect("registre valide");

            let keys: Vec<PublicKey> = (0..rule_count)
                .map(|i| Ed25519Signer::from_seed(key_seed(i)).public_key())
                .collect();
            let author = keys[0];
            let revoked_deep = keys[1];
            let revoked_solo = keys[2];

            for (i, key) in keys.iter().enumerate() {
                let (entity, payload) = mx_registry::enrolment(THEATRE, key).expect("enrôlement");
                admit(
                    &mut registry,
                    &admin_a,
                    entity,
                    payload,
                    HLC_BASE + u64::try_from(i).unwrap_or(0),
                );
            }
            for i in 0..rule_count {
                let prefix: EntityPrefix = format!("c{i:04}/state").parse().expect("préfixe");
                let (entity, payload) =
                    mx_registry::acl_grant(THEATRE, &author, &prefix).expect("octroi");
                admit(
                    &mut registry,
                    &admin_a,
                    entity,
                    payload,
                    HLC_BASE + u64::try_from(rule_count + i).unwrap_or(0),
                );
            }

            let op_ms = (HLC_BASE >> 16) + 10_000;
            let op_hlc = op_ms << 16;
            let shallow_horizon = (op_ms - 1_000) << 16;

            // Révocation profonde au seuil k_admin=2.
            let (deep_entity, deep_payload) =
                mx_registry::revocation(THEATRE, &revoked_deep, Hlc::from_raw(0))
                    .expect("révocation profonde");
            admit(
                &mut registry,
                &admin_a,
                deep_entity.clone(),
                deep_payload.clone(),
                op_hlc,
            );
            admit(&mut registry, &admin_b, deep_entity, deep_payload, op_hlc);

            // Révocation récente en solo (exerce within_solo_quota).
            let (solo_entity, solo_payload) =
                mx_registry::revocation(THEATRE, &revoked_solo, Hlc::from_raw(shallow_horizon))
                    .expect("révocation solo");
            admit(&mut registry, &admin_a, solo_entity, solo_payload, op_hlc);

            // 16 retraits ACL récents par admin_a dans la même tranche : les 2 premiers entrent
            // dans le quota solo (avec revoked_solo = 3 cibles), les suivants le dépassent.
            for i in 0..16_usize {
                let prefix: EntityPrefix = format!("c{i:04}/state").parse().expect("préfixe");
                let (entity, payload) = mx_registry::acl_retraction(
                    THEATRE,
                    &author,
                    &prefix,
                    Hlc::from_raw(shallow_horizon),
                )
                .expect("retrait ACL");
                admit(
                    &mut registry,
                    &admin_a,
                    entity,
                    payload,
                    op_hlc + u64::try_from(i + 1).unwrap_or(0),
                );
            }

            let query_hlc = Hlc::from_raw((op_ms + 5_000) << 16);
            let last = rule_count - 1;
            let allowed_entity: EntityName = format!("/t1/c{last:04}/state/track/0001")
                .parse()
                .expect("nom");
            let refused_entity: EntityName = "/t1/refus/state/track/0001".parse().expect("nom");
            let retracted_in_quota: EntityName = "/t1/c0000/state/track/0001".parse().expect("nom");
            let retracted_over_quota: EntityName =
                "/t1/c0015/state/track/0001".parse().expect("nom");

            assert_zero_alloc(
                &format!("is_authorized autorisée ({rule_count} règles)"),
                true,
                || registry.is_authorized(black_box(&author), black_box(query_hlc)),
            );
            assert_zero_alloc(
                &format!("is_authorized révoquée seuil ({rule_count} règles)"),
                false,
                || registry.is_authorized(black_box(&revoked_deep), black_box(query_hlc)),
            );
            assert_zero_alloc(
                &format!("is_authorized révoquée solo-quota ({rule_count} règles)"),
                false,
                || registry.is_authorized(black_box(&revoked_solo), black_box(query_hlc)),
            );
            assert_zero_alloc(
                &format!("can_write autorisée ({rule_count} règles)"),
                true,
                || {
                    registry.can_write(
                        black_box(&author),
                        black_box(&allowed_entity),
                        black_box(query_hlc),
                    )
                },
            );
            assert_zero_alloc(
                &format!("can_write refusée ({rule_count} règles)"),
                false,
                || {
                    registry.can_write(
                        black_box(&author),
                        black_box(&refused_entity),
                        black_box(query_hlc),
                    )
                },
            );
            assert_zero_alloc(
                &format!("can_write retrait dans quota solo ({rule_count} règles)"),
                false,
                || {
                    registry.can_write(
                        black_box(&author),
                        black_box(&retracted_in_quota),
                        black_box(query_hlc),
                    )
                },
            );
            assert_zero_alloc(
                &format!("can_write retrait hors quota solo ({rule_count} règles)"),
                true,
                || {
                    registry.can_write(
                        black_box(&author),
                        black_box(&retracted_over_quota),
                        black_box(query_hlc),
                    )
                },
            );

            // L'empreinte en cache n'alloue pas non plus au second appel.
            let expected_fp = registry.fingerprint();
            let (cached_fp, fp_allocs, fp_bytes) = measure_allocations(|| registry.fingerprint());
            assert_eq!(cached_fp, expected_fp);
            assert_eq!(fp_allocs, 0, "fingerprint en cache doit allouer 0 fois");
            assert_eq!(fp_bytes, 0, "fingerprint en cache doit allouer 0 octet");
        }
    }

    /// Plus grand bloc demandé par les `Tick` qui recalculent une entité de `ops` opérations,
    /// toutes gardées par l'horizon de la révocation.
    fn largest_block_while_rebuilding(ops: usize) -> usize {
        let workload = Workload {
            entities: 1,
            ops,
            order: Order::RoundRobin,
            seed: 1,
        };
        let config = EngineConfig::class_0();
        let mut generator = Generator::new(workload);
        let mut node = scenario::node(config, &generator);
        scenario::admit_all(&mut node, &mut generator, scenario::bounds_verifs(&config));

        let admin = Ed25519Signer::from_seed(ADMIN_A);
        let after_every_op = Hlc::from_raw(HLC_BASE + 1_000_000);
        let (entity, payload) =
            mx_registry::revocation(THEATRE, &generator.writer(), after_every_op)
                .expect("révocation");
        let op = Operation::new(
            entity,
            Vec::new(),
            Hlc::from_raw(after_every_op.to_raw() + 1),
            admin.public_key(),
            Priority::Flash,
            payload,
        )
        .expect("state sans parent");
        let (envelope, _) = seal_verified(op, &admin).expect("signature valide");
        scenario::receive(
            &mut node,
            encode_envelope_frame(&envelope, 400).expect("tient"),
        );
        assert_eq!(node.awaiting_recalc(), 1, "le recalcul doit être différé");

        THREAD_ALLOC_LARGEST.with(|largest| largest.set(0));
        while node.awaiting_recalc() > 0 {
            scenario::tick(&mut node);
        }
        THREAD_ALLOC_LARGEST.with(std::cell::Cell::get)
    }

    #[test]
    fn rebuilding_an_entity_requests_no_block_that_follows_its_operation_sizes() {
        for ops in [1_usize, 20, 200] {
            let largest = largest_block_while_rebuilding(ops);
            // Il reste des blocs d'identifiants : la liste rendue par `Store::entity_ops` (un
            // `OpId` par opération) et la pile des ancêtres de la fusion, qui double.
            let index = ops * size_of::<OpId>();
            let bound = 2_048 + 2 * index;
            println!("N={ops} : plus grand bloc {largest} o, borne {bound} o");
            assert!(
                largest >= index,
                "N={ops} : les {ops} opérations doivent être relues (bloc {largest} o)"
            );
            assert!(
                largest <= bound,
                "N={ops} : plus grand bloc {largest} o au-delà de {bound} o \
                 (VerifiedOp : {} o)",
                size_of::<VerifiedOp>()
            );
        }
    }

    const LOCAL: PublicKey = PublicKey([0x01; 32]);
    const REMOTE: PublicKey = PublicKey([0x02; 32]);
    const GUARDIANS: [PublicKey; 3] = [
        PublicKey([0x21; 32]),
        PublicKey([0x22; 32]),
        PublicKey([0x23; 32]),
    ];
    /// Un accusé retenu : la clé du gardien et le HLC de son accusé.
    const ACK: usize = size_of::<(PublicKey, Hlc)>();

    fn live_delta(call: impl FnOnce()) -> isize {
        let before = THREAD_LIVE.with(std::cell::Cell::get);
        call();
        THREAD_LIVE.with(std::cell::Cell::get) - before
    }

    /// Politique `k = 2` avec `ops` opérations `state` de `author` sans accusé.
    fn custody_of(ops: usize, author: PublicKey) -> (StaticPolicy, Vec<OpId>) {
        let mut policy = StaticPolicy::new(LOCAL, GUARDIANS).expect("politique valide");
        let entity: EntityName = "/t1/c42/state/track/a".parse().expect("nom");
        let ids: Vec<OpId> = (0..ops).map(|i| OpId(key_seed(i))).collect();
        for &id in &ids {
            let meta = OpMeta {
                id,
                entity: entity.clone(),
                class: DataClass::State,
                priority: Priority::Routine,
                hlc: Hlc::from_raw(1),
                author,
                encoded_len: 100,
            };
            policy.take_custody(&meta, &NodeId(author.0), Millis(0));
        }
        (policy, ids)
    }

    fn ack_all(policy: &mut StaticPolicy, ids: &[OpId], guardian: PublicKey) {
        for id in ids {
            policy.on_custody_ack(id, &NodeId(guardian.0), Hlc::from_raw(10));
        }
    }

    #[test]
    fn a_first_guard_ack_adds_only_that_ack_to_each_operation() {
        for ops in [1_usize, 20, 200] {
            let (mut policy, ids) = custody_of(ops, REMOTE);
            let added = live_delta(|| ack_all(&mut policy, &ids, GUARDIANS[0]));
            println!("N={ops} : premier accusé, {added} o ajoutés");
            assert!(
                ids.iter()
                    .all(|id| policy.pending_guardians(id).len() == GUARDIANS.len() - 1),
                "N={ops} : chaque accusé doit être retenu"
            );
            let bound = isize::try_from(ops * ACK).expect("petit");
            assert!(
                added <= bound,
                "N={ops} : {added} o ajoutés, borne {bound} o ({ACK} o par accusé)"
            );
        }
    }

    /// Octets vivants ajoutés par la révocation d'un gardien qui fait repasser `ops` opérations
    /// de `author` de « sécurisée » à un seul accusé.
    fn added_by_revocation(ops: usize, author: PublicKey) -> isize {
        let (mut policy, ids) = custody_of(ops, author);
        ack_all(&mut policy, &ids, GUARDIANS[0]);
        ack_all(&mut policy, &ids, GUARDIANS[1]);
        assert!(ids.iter().all(|id| policy.is_secured(id)));
        // Un premier horizon alloue la table des révocations, une fois par politique : il est
        // posé hors mesure, sur le gardien qui n'a rien accusé.
        let none = policy.on_guardian_revoked(&NodeId(GUARDIANS[2].0), Hlc::from_raw(0));
        assert!(none.is_empty());
        drop(none);

        let added = live_delta(|| {
            let unsecured = policy.on_guardian_revoked(&NodeId(GUARDIANS[0].0), Hlc::from_raw(0));
            assert_eq!(unsecured.len(), ops);
        });
        // Les deux autres gardiens sont révoqués : si le second était encore attendu, son accusé
        // aurait été oublié.
        assert!(ids.iter().all(|id| policy.pending_guardians(id).is_empty()));
        added
    }

    #[test]
    fn revoking_a_guardian_adds_no_byte_to_an_operation_guarded_for_another_node() {
        for ops in [1_usize, 20, 200] {
            let added = added_by_revocation(ops, REMOTE);
            println!("N={ops} : révocation, auteur distant, {added} o ajoutés");
            // Chaque opération passe de deux accusés à un : la révocation ne fait que rendre.
            assert!(added <= 0, "N={ops} : {added} o ajoutés, borne 0 o");
        }
    }

    #[test]
    fn revoking_a_guardian_adds_only_the_deadline_index_to_a_local_operation() {
        // La réémission d'une opération locale est réarmée : une entrée (échéance, identifiant)
        // par opération dans un arbre B, dont un nœud peut n'être rempli qu'à 5 places sur 11.
        // Accusé rendu déduit, deux entrées par opération et seize de marge la couvrent.
        let entry = size_of::<(Millis, OpId)>();
        for ops in [1_usize, 20, 200] {
            let added = added_by_revocation(ops, LOCAL);
            println!("N={ops} : révocation, auteur local, {added} o ajoutés");
            let bound = isize::try_from(ops * 2 * entry + 16 * entry).expect("petit");
            assert!(
                added <= bound,
                "N={ops} : {added} o ajoutés, borne {bound} o"
            );
        }
    }
}
