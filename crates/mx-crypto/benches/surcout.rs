//! Temps par opération de `mx-crypto` : chaque opération est chronométrée seule ; ce qui ne se
//! chronomètre que par groupe est rapporté en temps du groupe divisé par N.
//!
//! `cargo bench -p mx-crypto --bench surcout`

use std::hint::black_box;
use std::process::Command;
use std::time::{Duration, Instant};

use mx_core::{Envelope, Operation};
use mx_crypto::{
    compress, compress_batch_short, compress_proof_short, compress_short, open, open_all,
    open_batch, open_compressed, open_compressed_batch, open_compressed_proof, open_proof, seal,
    seal_batch, seal_batch_proof, Ed25519Signer,
};
use mx_ports::Signer;
use reference::{Kind, Steady};

#[expect(
    dead_code,
    reason = "fichier partagé : chaque consommateur en lit une partie"
)]
#[path = "../examples/surcout/reference.rs"]
mod reference;
#[path = "stats.rs"]
mod stats;

const RUNS: u8 = 5;
const MEASURES: usize = 1_000;
const FIRST_SEED: u8 = 0x07;

struct Line {
    label: String,
    runs: Vec<Vec<Duration>>,
}

/// Chaque exécution a sa graine : le signataire, donc la clé et les signatures, change d'une
/// exécution à l'autre ; la première graine est celle de la tranche 1.
fn run<G: FnMut() -> Duration>(label: String, divisor: u32, make: impl Fn(u8) -> G) -> Line {
    let runs = (0..RUNS)
        .map(|run| {
            let mut one = make(FIRST_SEED.saturating_add(run));
            (0..MEASURES).map(|_| one() / divisor).collect()
        })
        .collect();
    Line { label, runs }
}

fn fixture(kind: Kind, content_len: usize, n: usize, seed: u8) -> (Ed25519Signer, Vec<Operation>) {
    let signer = reference::signer_seeded(seed);
    let ops = reference::batch_by(kind, content_len, n, signer.public_key());
    (signer, ops)
}

fn timed<T>(work: impl FnOnce() -> T) -> Duration {
    let start = Instant::now();
    black_box(work());
    start.elapsed()
}

fn micros(duration: Duration) -> String {
    format!("{:.2}", duration.as_secs_f64() * 1e6)
}

fn print(line: &Line) {
    let medians: Vec<String> = line
        .runs
        .iter()
        .map(|run| micros(stats::median(run)))
        .collect();
    let p99s: Vec<String> = line
        .runs
        .iter()
        .map(|run| micros(stats::p99(run)))
        .collect();
    let pooled: Vec<Duration> = line.runs.iter().flatten().copied().collect();
    println!(
        "{:<44} médiane {:>8} us  p99 {:>8} us | par exécution, médiane [{}] p99 [{}]",
        line.label,
        micros(stats::median(&pooled)),
        micros(stats::p99(&pooled)),
        medians.join(" "),
        p99s.join(" ")
    );
}

fn command(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map_or_else(|| "inconnu".to_owned(), |text| text.trim().to_owned())
}

fn cpu_model() -> String {
    if let Ok(identifier) = std::env::var("PROCESSOR_IDENTIFIER") {
        return identifier;
    }
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|info| {
            info.lines()
                .find(|line| line.starts_with("model name"))
                .and_then(|line| line.split_once(':'))
                .map(|(_, name)| name.trim().to_owned())
        })
        .unwrap_or_else(|| command("sysctl", &["-n", "machdep.cpu.brand_string"]))
}

fn header() {
    let features = include_str!("../../../Cargo.toml")
        .lines()
        .find(|line| line.trim_start().starts_with("ed25519-dalek"))
        .unwrap_or("ed25519-dalek : ligne introuvable")
        .trim();
    println!("commit : {}", command("git", &["rev-parse", "HEAD"]));
    println!(
        "arbre modifié : {}",
        if command("git", &["status", "--porcelain"]).is_empty() {
            "non"
        } else {
            "oui"
        }
    );
    println!("compilateur : {}", command("rustc", &["-V"]));
    println!("processeur : {}", cpu_model());
    println!(
        "machine : {} {}, {} threads logiques",
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::thread::available_parallelism().map_or(0, usize::from)
    );
    println!("features : {features}");
    println!(
        "{RUNS} exécutions de {MEASURES} mesures, une graine par exécution à partir de {FIRST_SEED:#04x} ; durées par opération, en microsecondes\n"
    );
}

fn bench_kind(name: &str, content_len: usize, kind: Kind) {
    let tag = format!("{name} {content_len} o");

    print(&run(
        format!("{tag} : signature unitaire (seal)"),
        1,
        |seed| {
            let (signer, ops) = fixture(kind, content_len, 1, seed);
            move || timed(|| ops.first().map(|op| seal(op, &signer)))
        },
    ));
    print(&run(
        format!("{tag} : ouverture unitaire (open)"),
        1,
        |seed| {
            let (signer, ops) = fixture(kind, content_len, 1, seed);
            let sealed = ops.first().and_then(|op| seal(op, &signer).ok());
            move || {
                let envelope = sealed.clone();
                timed(|| envelope.map(open))
            }
        },
    ));

    for n in reference::BATCH_SIZES.into_iter().filter(|&n| n > 1) {
        let divisor = u32::try_from(n).expect("N petit");
        print(&run(
            format!("{tag} : vérification groupée open_all, N={n}"),
            divisor,
            |seed| {
                let (signer, ops) = fixture(kind, content_len, n, seed);
                let sealed: Vec<Envelope> =
                    ops.iter().filter_map(|op| seal(op, &signer).ok()).collect();
                move || {
                    let envelopes = sealed.clone();
                    timed(|| open_all(envelopes))
                }
            },
        ));
        print(&run(
            format!("{tag} : scellement lot entier, N={n}"),
            divisor,
            |seed| {
                let (signer, ops) = fixture(kind, content_len, n, seed);
                move || timed(|| seal_batch(&ops, &signer))
            },
        ));
        print(&run(
            format!("{tag} : ouverture lot entier, N={n}"),
            divisor,
            |seed| {
                let (signer, ops) = fixture(kind, content_len, n, seed);
                let batch = seal_batch(&ops, &signer).ok();
                move || {
                    let envelope = batch.clone();
                    timed(|| envelope.map(open_batch))
                }
            },
        ));
        print(&run(
            format!("{tag} : scellement d'une preuve, lot N={n}"),
            1,
            |seed| {
                let (signer, ops) = fixture(kind, content_len, n, seed);
                move || timed(|| seal_batch_proof(&ops, 0, &signer))
            },
        ));
        print(&run(
            format!("{tag} : ouverture d'une preuve, lot N={n}"),
            1,
            |seed| {
                let (signer, ops) = fixture(kind, content_len, n, seed);
                let proof = seal_batch_proof(&ops, 0, &signer).ok();
                move || {
                    let envelope = proof.clone();
                    timed(|| envelope.map(open_proof))
                }
            },
        ));
    }
}

/// Formes compressées en régime établi : le résolveur connaît l'auteur, les noms et les
/// parents extérieurs, par tables de hachage ; le coût d'un vrai journal n'y est pas.
fn bench_compressed(name: &str, content_len: usize, kind: Kind) {
    let tag = format!("{name} {content_len} o");

    print(&run(
        format!("{tag} : compression unitaire, nom court"),
        1,
        |seed| {
            let (signer, ops) = fixture(kind, content_len, 1, seed);
            let sealed = ops.first().and_then(|op| seal(op, &signer).ok());
            move || timed(|| sealed.as_ref().map(compress_short))
        },
    ));
    print(&run(
        format!("{tag} : compression unitaire, nom complet"),
        1,
        |seed| {
            let (signer, ops) = fixture(kind, content_len, 1, seed);
            let sealed = ops.first().and_then(|op| seal(op, &signer).ok());
            move || timed(|| sealed.as_ref().map(compress))
        },
    ));
    print(&run(
        format!("{tag} : ouverture compressée unitaire, nom court"),
        1,
        |seed| {
            let (signer, ops) = fixture(kind, content_len, 1, seed);
            let resolver = Steady::new(signer.public_key(), &ops);
            let unit = ops
                .first()
                .and_then(|op| seal(op, &signer).ok())
                .and_then(|sealed| compress_short(&sealed).ok());
            move || timed(|| unit.as_ref().map(|unit| open_compressed(unit, &resolver)))
        },
    ));
    print(&run(
        format!("{tag} : ouverture compressée unitaire, nom complet"),
        1,
        |seed| {
            let (signer, ops) = fixture(kind, content_len, 1, seed);
            let resolver = Steady::new(signer.public_key(), &ops);
            let unit = ops
                .first()
                .and_then(|op| seal(op, &signer).ok())
                .and_then(|sealed| compress(&sealed).ok());
            move || timed(|| unit.as_ref().map(|unit| open_compressed(unit, &resolver)))
        },
    ));

    for n in reference::BATCH_SIZES.into_iter().filter(|&n| n > 1) {
        let divisor = u32::try_from(n).expect("N petit");
        print(&run(
            format!("{tag} : compression lot, nom court, N={n}"),
            divisor,
            |seed| {
                let (signer, ops) = fixture(kind, content_len, n, seed);
                let sealed = seal_batch(&ops, &signer).ok();
                move || timed(|| sealed.as_ref().map(compress_batch_short))
            },
        ));
        print(&run(
            format!("{tag} : ouverture compressée lot, nom court, N={n}"),
            divisor,
            |seed| {
                let (signer, ops) = fixture(kind, content_len, n, seed);
                let resolver = Steady::new(signer.public_key(), &ops);
                let batch = seal_batch(&ops, &signer)
                    .ok()
                    .and_then(|sealed| compress_batch_short(&sealed).ok());
                move || {
                    timed(|| {
                        batch
                            .as_ref()
                            .map(|batch| open_compressed_batch(batch, &resolver))
                    })
                }
            },
        ));
        if kind != Kind::Obs {
            print(&run(
                format!("{tag} : ouverture compressée lot chaîné, nom court, N={n}"),
                divisor,
                |seed| {
                    let signer = reference::signer_seeded(seed);
                    let chain = reference::chain(kind, content_len, n, signer.public_key());
                    let resolver = Steady::new(signer.public_key(), &chain);
                    let batch = seal_batch(&chain, &signer)
                        .ok()
                        .and_then(|sealed| compress_batch_short(&sealed).ok());
                    move || {
                        timed(|| {
                            batch
                                .as_ref()
                                .map(|batch| open_compressed_batch(batch, &resolver))
                        })
                    }
                },
            ));
        }
        print(&run(
            format!("{tag} : compression d'une preuve, nom court, lot N={n}"),
            1,
            |seed| {
                let (signer, ops) = fixture(kind, content_len, n, seed);
                let proof = seal_batch_proof(&ops, 0, &signer).ok();
                move || timed(|| proof.as_ref().map(compress_proof_short))
            },
        ));
        print(&run(
            format!("{tag} : ouverture compressée d'une preuve, nom court, lot N={n}"),
            1,
            |seed| {
                let (signer, ops) = fixture(kind, content_len, n, seed);
                let resolver = Steady::new(signer.public_key(), &ops);
                let proof = seal_batch_proof(&ops, 0, &signer)
                    .ok()
                    .and_then(|sealed| compress_proof_short(&sealed).ok());
                move || {
                    timed(|| {
                        proof
                            .as_ref()
                            .map(|proof| open_compressed_proof(proof, &resolver))
                    })
                }
            },
        ));
    }
}

fn main() {
    header();
    for content_len in reference::CONTENT_LENS {
        bench_kind("obs", content_len, Kind::Obs);
        bench_kind("state", content_len, Kind::State);
    }
    for content_len in [32, 64] {
        bench_kind("state2", content_len, Kind::State2);
    }
    println!();
    bench_compressed("obs", 64, Kind::Obs);
    bench_compressed("state2", 32, Kind::State2);
}
