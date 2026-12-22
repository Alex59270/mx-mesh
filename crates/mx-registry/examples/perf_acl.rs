#![forbid(unsafe_code)]
//! Micro-banc reproductible pour `mx-registry` : `is_authorized`, `can_write` (100 et 1 000 règles
//! ACL, avec et sans retraits actifs exerçant `within_solo_quota`) et `fingerprint()`.
//!
//! `cargo run --release -p mx-registry --example perf_acl`

use std::hint::black_box;
use std::time::Instant;

use mx_core::{EntityName, EntityPrefix, Hlc, Operation, Priority, PublicKey};
use mx_crypto::{seal_verified, Ed25519Signer};
use mx_ports::{AccessPolicy, Signer};
use mx_registry::Registry;

const THEATRE: &str = "t1";
const HLC_BASE: u64 = 0x019b_76da_a800_0000;
const ADMIN_A: [u8; 32] = [0xa1; 32];
const ADMIN_B: [u8; 32] = [0xa2; 32];
const ADMIN_C: [u8; 32] = [0xa3; 32];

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

fn measure_ns(iters: usize, mut call: impl FnMut(usize) -> u64) -> f64 {
    let warmup = (iters / 10).max(1);
    let mut sink = 0_u64;
    for i in 0..warmup {
        sink ^= black_box(call(i));
    }
    let started = Instant::now();
    for i in 0..iters {
        sink ^= black_box(call(i));
    }
    black_box(sink);
    let elapsed_ns = started.elapsed().as_secs_f64() * 1e9;
    elapsed_ns / f64::from(u32::try_from(iters).unwrap_or(u32::MAX))
}

fn bench_count(count: usize) {
    let admin_a = Ed25519Signer::from_seed(ADMIN_A);
    let admin_b = Ed25519Signer::from_seed(ADMIN_B);
    let admin_c = Ed25519Signer::from_seed(ADMIN_C);
    let mut registry = Registry::new(
        THEATRE,
        [
            admin_a.public_key(),
            admin_b.public_key(),
            admin_c.public_key(),
        ],
    )
    .expect("registre valide");

    let keys: Vec<PublicKey> = (0..count)
        .map(|i| Ed25519Signer::from_seed(key_seed(i)).public_key())
        .collect();
    let author = keys[0];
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
    for i in 0..count {
        let prefix: EntityPrefix = format!("c{i:04}/state").parse().expect("préfixe");
        let (entity, payload) = mx_registry::acl_grant(THEATRE, &author, &prefix).expect("octroi");
        admit(
            &mut registry,
            &admin_a,
            entity,
            payload,
            HLC_BASE + u64::try_from(count + i).unwrap_or(0),
        );
    }

    // Révocations et retraits ACL récents (non profonds) exerçant `within_solo_quota`.
    let op_ms = (HLC_BASE >> 16) + 10_000;
    let op_hlc = op_ms << 16;
    let shallow_horizon = (op_ms - 1_000) << 16;
    let revoked_key = keys[1];
    let (rev_entity, rev_payload) =
        mx_registry::revocation(THEATRE, &revoked_key, Hlc::from_raw(shallow_horizon))
            .expect("révocation");
    admit(&mut registry, &admin_a, rev_entity, rev_payload, op_hlc);

    for i in 0..16.min(count) {
        let prefix: EntityPrefix = format!("c{i:04}/state").parse().expect("préfixe");
        let (entity, payload) =
            mx_registry::acl_retraction(THEATRE, &author, &prefix, Hlc::from_raw(shallow_horizon))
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
    let last = count - 1;
    let allowed_entity: EntityName = format!("/t1/c{last:04}/state/track/0001")
        .parse()
        .expect("nom");
    let retracted_entity: EntityName = "/t1/c0000/state/track/0001".parse().expect("nom");
    let refused_entity: EntityName = "/t1/refus/state/track/0001".parse().expect("nom");

    let auth_ok = measure_ns(20_000, |_| {
        u64::from(registry.is_authorized(black_box(&author), black_box(query_hlc)))
    });
    let auth_rev = measure_ns(20_000, |_| {
        u64::from(registry.is_authorized(black_box(&revoked_key), black_box(query_hlc)))
    });
    let cw_iters = if count >= 1_000 { 2_000 } else { 10_000 };
    let cw_ok = measure_ns(cw_iters, |_| {
        u64::from(registry.can_write(
            black_box(&author),
            black_box(&allowed_entity),
            black_box(query_hlc),
        ))
    });
    let cw_retracted = measure_ns(cw_iters, |_| {
        u64::from(registry.can_write(
            black_box(&author),
            black_box(&retracted_entity),
            black_box(query_hlc),
        ))
    });
    let cw_refused = measure_ns(cw_iters, |_| {
        u64::from(registry.can_write(
            black_box(&author),
            black_box(&refused_entity),
            black_box(query_hlc),
        ))
    });
    let fp_iters = if count >= 1_000 { 200 } else { 1_000 };
    let fp_ns = measure_ns(fp_iters, |_| {
        u64::from(registry.fingerprint().as_bytes()[0])
    });

    println!("count={count}:");
    println!("  is_authorized (autorisée)          : {auth_ok:10.1} ns");
    println!("  is_authorized (révoquée solo-quota): {auth_rev:10.1} ns");
    println!("  can_write     (autorisée)          : {cw_ok:10.1} ns");
    println!("  can_write     (retrait solo-quota) : {cw_retracted:10.1} ns");
    println!("  can_write     (refusée)            : {cw_refused:10.1} ns");
    println!("  fingerprint   (répété)             : {fp_ns:10.1} ns");
}

fn main() {
    bench_count(100);
    bench_count(1_000);
}
