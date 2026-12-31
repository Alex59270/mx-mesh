//! Le journal à 10 000 et 100 000 opérations `state` : débit, octets écrits, réouverture et mémoire,
//! sur `redb` et en mémoire. Une mesure par processus, pour que la mémoire lue soit la sienne.

use std::path::Path;
use std::time::Instant;

use matrix::mx_core::{EntityName, Hlc, OpId, Operation, Priority, VerifiedOp};
use matrix::mx_crypto::{open, seal, Ed25519Signer};
use matrix::ports::{Signer, Store};
use mx_store_mem::MemStore;
use mx_store_redb::RedbStore;

const ENTITIES: usize = 1_000;
const PAYLOAD: usize = 100;
/// Lignes par validation du remplissage.
const BATCH: usize = 100;
/// Validations d'une seule ligne faites ensuite, sur le journal plein.
const SINGLES: usize = 1_000;

/// `state` chaînés, à tour de rôle sur les entités.
fn operations(count: usize) -> Vec<VerifiedOp> {
    let signer = Ed25519Signer::from_seed([1; 32]);
    let mut heads: Vec<Vec<OpId>> = vec![Vec::new(); ENTITIES];
    (0..count)
        .map(|n| {
            let entity: EntityName = format!("/t1/c42/state/track/{}", n % ENTITIES)
                .parse()
                .expect("nom");
            let op = Operation::new(
                entity,
                std::mem::take(&mut heads[n % ENTITIES]),
                Hlc::from_raw(n as u64 + 1),
                signer.public_key(),
                Priority::Routine,
                vec![7; PAYLOAD],
            )
            .expect("opération");
            let op = open(seal(&op, &signer).expect("scellement")).expect("ouverture");
            heads[n % ENTITIES].push(op.id());
            op
        })
        .collect()
}

fn journal(path: &Path) -> RedbStore {
    let node = Ed25519Signer::from_seed([1; 32]).public_key();
    RedbStore::open(path, "t1", node).expect("journal")
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1_000.0
}

fn written_bytes() -> u64 {
    status("/proc/self/io", "write_bytes:")
}

/// Valeur d'une ligne `clé valeur` d'un fichier de `/proc/self`.
fn status(file: &str, key: &str) -> u64 {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines()
        .find_map(|line| line.strip_prefix(key))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

fn percentile(values: &mut [f64], percent: usize) -> f64 {
    values.sort_by(f64::total_cmp);
    let rank = (values.len() * percent).div_ceil(100).saturating_sub(1);
    values[rank]
}

fn fill(store: &mut impl Store, ops: &[VerifiedOp]) -> (f64, Vec<f64>) {
    let mut commits = Vec::new();
    let start = Instant::now();
    for batch in ops.chunks(BATCH) {
        for op in batch {
            store.insert(op.clone()).expect("insertion");
        }
        let commit = Instant::now();
        store.commit().expect("validation");
        commits.push(ms(commit));
    }
    (ms(start), commits)
}

/// Taille du fichier, puis place qu'il occupe sur le support (un fichier peut avoir des trous).
fn sizes(path: &Path) -> (u64, String) {
    let file = std::fs::metadata(path).expect("fichier");
    (file.len(), allocated(&file))
}

#[cfg(unix)]
fn allocated(file: &std::fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    (file.blocks() * 512).to_string()
}

#[cfg(not(unix))]
fn allocated(_: &std::fs::Metadata) -> String {
    "inconnu".to_owned()
}

/// Remplit par lots de `batch` lignes et écrit chaque changement de taille du fichier ouvert, puis
/// la taille après fermeture, après réouverture et après une validation de plus.
fn steps(path: &Path, count: usize, batch: usize) {
    let ops = operations(count + 1);
    let (ops, last) = ops.split_at(count);
    let mut store = journal(path);
    let (mut size, mut written) = (0, 0);
    for lot in ops.chunks(batch) {
        for op in lot {
            store.insert(op.clone()).expect("insertion");
        }
        store.commit().expect("validation");
        written += lot.len();
        let (now, blocks) = sizes(path);
        if now != size {
            size = now;
            println!("PALIER lot={batch} ops={written} fichier={now} alloue={blocks}");
        }
    }
    let show = |moment: &str| {
        let (len, blocks) = sizes(path);
        println!("FIN lot={batch} ops={written} {moment} fichier={len} alloue={blocks}");
    };
    show("ouvert");
    drop(store);
    show("ferme");
    let mut store = journal(path);
    show("rouvert");
    store.insert(last[0].clone()).expect("insertion");
    store.commit().expect("validation");
    show("une_validation_de_plus");
}

/// `journal <ecrire|rouvrir|memoire|paliers> <opérations> <fichier>` ; rien n'est lu du fichier en mémoire.
pub(crate) fn run(args: &[String]) {
    let [phase, count, path @ ..] = args else {
        panic!("journal <ecrire|rouvrir|memoire|paliers> <opérations> [fichier] [lot]");
    };
    let count: usize = count.parse().expect("nombre d'opérations");
    match (phase.as_str(), path) {
        ("ecrire", [path]) => {
            let ops = operations(count + SINGLES);
            let (ops, singles) = ops.split_at(count);
            let before = crate::live();
            let mut store = journal(Path::new(path));
            crate::reset_peak();
            let wrote = written_bytes();
            let (total, mut commits) = fill(&mut store, ops);
            let filled = written_bytes() - wrote;
            let (held, peak) = (crate::live() - before, crate::peak() - before);
            let wrote = written_bytes();
            let mut one: Vec<f64> = singles
                .iter()
                .map(|op| {
                    let start = Instant::now();
                    store.insert(op.clone()).expect("insertion");
                    store.commit().expect("validation");
                    ms(start)
                })
                .collect();
            let single = (written_bytes() - wrote) / SINGLES as u64;
            let (open, open_blocks) = sizes(Path::new(path));
            drop(store);
            println!(
                "ECRIRE n={count} remplissage_ms={total:.0} ops_s={:.0} octets_op={} \
                 lot_p50={:.2} lot_p99={:.2} une_p50={:.2} une_p99={:.2} une_octets={single} \
                 tas={held} pic={peak} fichier={} ouvert={open} ouvert_alloue={open_blocks}",
                count as f64 * 1_000.0 / total,
                filled / count as u64,
                percentile(&mut commits, 50),
                percentile(&mut commits, 99),
                percentile(&mut one, 50),
                percentile(&mut one, 99),
                std::fs::metadata(path).expect("fichier").len()
            );
        }
        ("rouvrir", [path]) => {
            let before = crate::live();
            crate::reset_peak();
            let rss = status("/proc/self/status", "VmRSS:");
            let start = Instant::now();
            let store = journal(Path::new(path));
            let opened = ms(start);
            println!(
                "ROUVRIR n={count} ouverture_ms={opened:.1} tas={} pic={} rss_ko={} rss_max_ko={}",
                crate::live() - before,
                crate::peak() - before,
                status("/proc/self/status", "VmRSS:") - rss,
                status("/proc/self/status", "VmHWM:")
            );
            drop(store);
        }
        ("paliers", [path]) => steps(Path::new(path), count, BATCH),
        ("paliers", [path, batch]) => steps(Path::new(path), count, batch.parse().expect("lot")),
        ("memoire", []) => {
            let ops = operations(count);
            let before = crate::live();
            crate::reset_peak();
            let mut store = MemStore::new();
            let (total, _) = fill(&mut store, &ops);
            println!(
                "MEMOIRE n={count} remplissage_ms={total:.0} ops_s={:.0} tas={} pic={}",
                count as f64 * 1_000.0 / total,
                crate::live() - before,
                crate::peak() - before
            );
        }
        _ => panic!("journal <ecrire|rouvrir|memoire|paliers> <opérations> [fichier] [lot]"),
    }
}
