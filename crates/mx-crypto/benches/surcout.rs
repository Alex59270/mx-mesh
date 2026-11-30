//! Temps par opération de `mx-crypto` : chaque opération est chronométrée seule ; ce qui ne se
//! chronomètre que par groupe est rapporté en temps du groupe divisé par N.
//!
//! `cargo bench -p mx-crypto --bench surcout`

use std::hint::black_box;
use std::process::Command;
use std::time::{Duration, Instant};

use mx_core::{Envelope, Operation};
use mx_crypto::{open, open_all, open_batch, open_proof, seal, seal_batch, seal_batch_proof};

#[expect(
    dead_code,
    reason = "fichier partagé : chaque consommateur en lit une partie"
)]
#[path = "../examples/surcout/reference.rs"]
mod reference;
#[path = "stats.rs"]
mod stats;

const RUNS: usize = 5;
const MEASURES: usize = 1_000;
const GROUP_SIZES: [usize; 2] = [10, 50];

struct Line {
    label: String,
    runs: Vec<Vec<Duration>>,
}

fn run(label: String, divisor: u32, mut one: impl FnMut() -> Duration) -> Line {
    let runs = (0..RUNS)
        .map(|_| (0..MEASURES).map(|_| one() / divisor).collect())
        .collect();
    Line { label, runs }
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
    println!(
        "machine : {} {}, {} threads logiques",
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::thread::available_parallelism().map_or(0, usize::from)
    );
    println!("features : {features}");
    println!("{RUNS} exécutions de {MEASURES} mesures ; durées par opération, en microsecondes\n");
}

fn bench_kind(name: &str, content_len: usize, ops_of: fn(usize, usize) -> Vec<Operation>) {
    let signer = reference::signer();
    let single = ops_of(content_len, 1);
    let Some(op) = single.first() else { return };
    let tag = format!("{name} {content_len} o");

    print(&run(
        format!("{tag} : signature unitaire (seal)"),
        1,
        || timed(|| seal(op, &signer)),
    ));
    let sealed = seal(op, &signer).expect("auteur");
    print(&run(
        format!("{tag} : ouverture unitaire (open)"),
        1,
        || {
            let envelope = sealed.clone();
            timed(|| open(envelope))
        },
    ));

    for n in GROUP_SIZES {
        let ops = ops_of(content_len, n);
        let divisor = u32::try_from(n).expect("N petit");
        let unit_envelopes: Vec<Envelope> = ops
            .iter()
            .map(|op| seal(op, &signer).expect("auteur"))
            .collect();
        print(&run(
            format!("{tag} : vérification groupée open_all, N={n}"),
            divisor,
            || {
                let envelopes = unit_envelopes.clone();
                timed(|| open_all(envelopes))
            },
        ));
        print(&run(
            format!("{tag} : scellement lot entier, N={n}"),
            divisor,
            || timed(|| seal_batch(&ops, &signer)),
        ));
        let batch = seal_batch(&ops, &signer).expect("lot");
        print(&run(
            format!("{tag} : ouverture lot entier, N={n}"),
            divisor,
            || {
                let envelope = batch.clone();
                timed(|| open_batch(envelope))
            },
        ));
        print(&run(
            format!("{tag} : scellement d'une preuve, lot N={n}"),
            1,
            || timed(|| seal_batch_proof(&ops, 0, &signer)),
        ));
        let proof = seal_batch_proof(&ops, 0, &signer).expect("position");
        print(&run(
            format!("{tag} : ouverture d'une preuve, lot N={n}"),
            1,
            || {
                let envelope = proof.clone();
                timed(|| open_proof(envelope))
            },
        ));
    }
}

fn main() {
    header();
    for content_len in reference::CONTENT_LENS {
        bench_kind("obs", content_len, reference::batch_obs);
        bench_kind("state", content_len, reference::batch_state);
    }
}
