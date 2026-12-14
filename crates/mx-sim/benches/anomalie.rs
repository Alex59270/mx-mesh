//! Anomalie de la PR #164 : l'ouverture compressée d'un lot de N = 1 `state2` coûte ~340 us
//! contre ~53 us pour une `obs`. Le banc isole la cause : temps de chaque étape de l'ouverture
//! et nombre de candidats que le résolveur rend, pour une `obs` et pour des `state` de 0 à 3
//! parents.
//!
//! `cargo bench -p mx-sim --bench anomalie` : étapes et candidats. Avec `MX_PHASES=1` (et
//! `MX_SECONDS`, 30 par défaut) : la médiane par seconde, qui montre un ralentissement du
//! processeur en cours d'exécution.

use std::cell::Cell;
use std::hint::black_box;
use std::time::{Duration, Instant};

use mx_core::{
    AuthorFingerprint, EntityName, OpId, Operation, ParentPrefix, PublicKey, Resolver, ShortNameId,
};
use mx_crypto::{
    compress_batch_short, compress_short, open, open_batch, open_compressed, open_compressed_batch,
    seal, seal_batch, Ed25519Signer,
};
use mx_ports::Signer;
use reference::Steady;

#[expect(
    dead_code,
    reason = "fichier partagé : chaque consommateur en lit une partie"
)]
#[path = "../../mx-crypto/examples/surcout/reference.rs"]
mod reference;
#[expect(dead_code, reason = "fichier partagé : ce banc n'utilise pas le p99")]
#[path = "../../mx-crypto/benches/stats.rs"]
mod stats;

const MEASURES: usize = 2_000;

fn env_seconds() -> u64 {
    std::env::var("MX_SECONDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(30)
}

struct Counting<'a> {
    inner: &'a Steady,
    calls: Cell<[usize; 3]>,
    returned: Cell<[usize; 3]>,
}

impl Resolver for Counting<'_> {
    fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey> {
        let out = self.inner.author_candidates(fingerprint);
        bump(&self.calls, &self.returned, 0, out.len());
        out
    }

    fn name_candidates(&self, short: ShortNameId) -> Vec<EntityName> {
        let out = self.inner.name_candidates(short);
        bump(&self.calls, &self.returned, 1, out.len());
        out
    }

    fn parent_candidates(&self, prefix: ParentPrefix) -> Vec<OpId> {
        let out = self.inner.parent_candidates(prefix);
        bump(&self.calls, &self.returned, 2, out.len());
        out
    }
}

fn bump(calls: &Cell<[usize; 3]>, returned: &Cell<[usize; 3]>, at: usize, len: usize) {
    let mut c = calls.get();
    let mut r = returned.get();
    if let (Some(c), Some(r)) = (c.get_mut(at), r.get_mut(at)) {
        *c += 1;
        *r += len;
    }
    calls.set(c);
    returned.set(r);
}

fn median_us(mut work: impl FnMut() -> Duration) -> f64 {
    let samples: Vec<Duration> = (0..MEASURES).map(|_| work()).collect();
    stats::median(&samples).as_secs_f64() * 1e6
}

fn timed<T>(work: impl FnOnce() -> T) -> Duration {
    let start = Instant::now();
    black_box(work());
    start.elapsed()
}

fn probe(label: &str, make: impl Fn(PublicKey) -> Vec<Operation>) {
    let signer: Ed25519Signer = reference::signer_seeded(0x07);
    let ops = make(signer.public_key());
    let one = ops.first().expect("une opération");
    let unit = seal(one, &signer).expect("scellement");
    let batch = seal_batch(&ops, &signer).expect("lot");
    let compressed_unit = compress_short(&unit).expect("compression");
    let compressed_batch = compress_batch_short(&batch).expect("compression");
    let steady = Steady::new(signer.public_key(), &ops);

    let open_unit = median_us(|| {
        let e = unit.clone();
        timed(|| open(e))
    });
    let open_lot = median_us(|| {
        let e = batch.clone();
        timed(|| open_batch(e))
    });
    let c_unit = median_us(|| timed(|| open_compressed(&compressed_unit, &steady)));
    let c_lot = median_us(|| timed(|| open_compressed_batch(&compressed_batch, &steady)));

    let counting = Counting {
        inner: &steady,
        calls: Cell::new([0; 3]),
        returned: Cell::new([0; 3]),
    };
    let ok = open_compressed_batch(&compressed_batch, &counting).is_ok();
    println!(
        "{label:<22} open {open_unit:>7.2}  open_batch {open_lot:>7.2}  open_compressed {c_unit:>7.2}  \
         open_compressed_batch {c_lot:>7.2} us | ouvert {ok} | appels (auteur, nom, parent) {:?} candidats rendus {:?}",
        counting.calls.get(),
        counting.returned.get()
    );
}

/// Médiane par seconde de l'ouverture compressée d'un lot de N = 1 `state2`, pendant `seconds`
/// secondes : un ralentissement du processeur en cours d'exécution se voit comme une marche.
fn phases(seconds: u64) {
    let signer: Ed25519Signer = reference::signer_seeded(0x07);
    let ops = reference::batch_by(reference::Kind::State2, 32, 1, signer.public_key());
    let steady = Steady::new(signer.public_key(), &ops);
    let batch = seal_batch(&ops, &signer)
        .ok()
        .and_then(|sealed| compress_batch_short(&sealed).ok())
        .expect("lot compressé");
    let start = Instant::now();
    for second in 0..seconds {
        let mut samples = Vec::new();
        while start.elapsed() < Duration::from_secs(second + 1) {
            samples.push(timed(|| open_compressed_batch(&batch, &steady)));
        }
        println!(
            "t={second:>3} s  médiane {:>7.2} us  ({} mesures)",
            stats::median(&samples).as_secs_f64() * 1e6,
            samples.len()
        );
    }
}

fn main() {
    if std::env::var_os("MX_PHASES").is_some() {
        phases(env_seconds());
        return;
    }
    println!("médiane de {MEASURES} mesures, N = 1, contenu 32 o, nom court\n");
    probe("obs", |a| {
        reference::batch_by(reference::Kind::Obs, 32, 1, a)
    });
    probe("state, 1 parent", |a| {
        reference::batch_by(reference::Kind::State, 32, 1, a)
    });
    probe("state2, 2 parents", |a| {
        reference::batch_by(reference::Kind::State2, 32, 1, a)
    });
    for parents in 0..=1_u8 {
        probe(&format!("state, {parents} parent(s)"), |a| {
            let _ = a;
            vec![reference::state_with_parents(32, parents)]
        });
    }
}
