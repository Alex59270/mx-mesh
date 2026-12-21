//! Latence de `Registry::is_authorized` et `Registry::can_write` pour 10, 100 et 1 000 clés
//! et règles ACL : cas autorisé, cas refusé et ligne de base `AllowAll`. Sur plusieurs graines,
//! par échantillons chronométrés en lot (le coût de l'horloge est réparti sur le lot).

use std::hint::black_box;
use std::time::Instant;

use mx_core::{EntityName, EntityPrefix, Hlc, Operation, Priority, PublicKey};
use mx_crypto::{seal_verified, Ed25519Signer};
use mx_ports::{AccessPolicy, AllowAll, Signer};
use mx_registry::Registry;

use crate::stats;

const THEATRE: &str = "t1";
const HLC_BASE: u64 = 0x019b_76da_a800_0000;
const QUERY_OFFSET: u64 = 5_000;
const ADMIN_SEED: [u8; 32] = [0xa1; 32];
const COUNTS: [usize; 3] = [10, 100, 1_000];
const SAMPLES_PER_SEED: usize = 20;

fn key_seed(seed: u64, index: usize) -> [u8; 32] {
    let mut bytes = [0x11; 32];
    bytes[..8].copy_from_slice(&seed.to_be_bytes());
    bytes[8..16].copy_from_slice(&u64::try_from(index).unwrap_or(u64::MAX).to_be_bytes());
    bytes
}

fn admit(registry: &mut Registry, signer: &Ed25519Signer, op: Operation) {
    let (_, verified) = seal_verified(op, signer).expect("auteur du signataire");
    registry
        .admit(&verified)
        .expect("opération de registre valide");
}

fn registry_op(entity: EntityName, payload: Vec<u8>, hlc: u64, author: PublicKey) -> Operation {
    Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(hlc),
        author,
        Priority::Flash,
        payload,
    )
    .expect("state sans parent")
}

struct Built {
    registry: Registry,
    author: PublicKey,
    allowed_keys: Vec<PublicKey>,
    revoked_key: PublicKey,
    entities_allowed: Vec<EntityName>,
    entities_refused: Vec<EntityName>,
}

fn build(seed: u64, count: usize) -> Built {
    let admin = Ed25519Signer::from_seed(ADMIN_SEED);
    let mut registry = Registry::new(THEATRE, [admin.public_key()]).expect("théâtre valide");
    let keys: Vec<PublicKey> = (0..count)
        .map(|index| Ed25519Signer::from_seed(key_seed(seed, index)).public_key())
        .collect();
    let author = keys[0];
    for (index, key) in keys.iter().enumerate() {
        let (entity, payload) = mx_registry::enrolment(THEATRE, key).expect("enrôlement");
        let offset = u64::try_from(index).unwrap_or(0);
        admit(
            &mut registry,
            &admin,
            registry_op(entity, payload, HLC_BASE + offset, admin.public_key()),
        );
    }
    for index in 0..count {
        let prefix: EntityPrefix = format!("c{index:04}/state")
            .parse()
            .expect("préfixe valide");
        let (entity, payload) =
            mx_registry::acl_grant(THEATRE, &author, &prefix).expect("octroi ACL");
        let offset = u64::try_from(count + index).unwrap_or(0);
        admit(
            &mut registry,
            &admin,
            registry_op(entity, payload, HLC_BASE + offset, admin.public_key()),
        );
    }
    let revoked_key = keys[1];
    let (entity, payload) =
        mx_registry::revocation(THEATRE, &revoked_key, Hlc::from_raw(0)).expect("révocation");
    let offset = u64::try_from(2 * count + 1).unwrap_or(0);
    admit(
        &mut registry,
        &admin,
        registry_op(entity, payload, HLC_BASE + offset, admin.public_key()),
    );

    let allowed_keys = (0..16)
        .map(|i| {
            let mut index = i % count;
            if index == 1 {
                index = 0;
            }
            keys[index]
        })
        .collect();
    let last = count - 1;
    let entities_allowed = (0..16)
        .map(|salt| {
            format!("/t1/c{last:04}/state/track/{salt:04x}")
                .parse()
                .expect("nom conforme")
        })
        .collect();
    let entities_refused = (0..16)
        .map(|salt| {
            format!("/t1/refus/state/track/{salt:04x}")
                .parse()
                .expect("nom conforme")
        })
        .collect();
    Built {
        registry,
        author,
        allowed_keys,
        revoked_key,
        entities_allowed,
        entities_refused,
    }
}

fn query_hlc(i: usize) -> Hlc {
    let step = u64::try_from(i % 4_096).unwrap_or(0);
    Hlc::from_raw(HLC_BASE + QUERY_OFFSET + step)
}

fn timed<F: Fn(usize) -> bool>(batch: usize, call: &F) -> f64 {
    let started = Instant::now();
    let mut acc = 0_u64;
    for i in 0..batch {
        acc += u64::from(black_box(call(i)));
    }
    black_box(acc);
    let elapsed = started.elapsed().as_secs_f64() * 1e9;
    elapsed / f64::from(u32::try_from(batch).unwrap_or(u32::MAX))
}

fn batch_for(case: usize, count: usize) -> usize {
    match case {
        0 | 1 => 5_000,
        _ => match count {
            10 => 1_000,
            100 => 200,
            _ => 20,
        },
    }
}

fn measure(seeds: u64, count: usize) -> [Vec<f64>; 4] {
    let mut results: [Vec<f64>; 4] = std::array::from_fn(|_| Vec::new());
    for seed in 1..=seeds {
        let built = build(seed, count);
        let registry = &built.registry;
        {
            let batch = batch_for(0, count);
            let call = |i: usize| {
                let key = &built.allowed_keys[i % built.allowed_keys.len()];
                registry.is_authorized(black_box(key), black_box(query_hlc(i)))
            };
            let _ = timed(batch, &call);
            for _ in 0..SAMPLES_PER_SEED {
                results[0].push(timed(batch, &call));
            }
        }
        {
            let batch = batch_for(1, count);
            let call = |i: usize| {
                registry.is_authorized(black_box(&built.revoked_key), black_box(query_hlc(i)))
            };
            let _ = timed(batch, &call);
            for _ in 0..SAMPLES_PER_SEED {
                results[1].push(timed(batch, &call));
            }
        }
        {
            let batch = batch_for(2, count);
            let call = |i: usize| {
                let entity = &built.entities_allowed[i % built.entities_allowed.len()];
                registry.can_write(
                    black_box(&built.author),
                    black_box(entity),
                    black_box(query_hlc(i)),
                )
            };
            let _ = timed(batch, &call);
            for _ in 0..SAMPLES_PER_SEED {
                results[2].push(timed(batch, &call));
            }
        }
        {
            let batch = batch_for(3, count);
            let call = |i: usize| {
                let entity = &built.entities_refused[i % built.entities_refused.len()];
                registry.can_write(
                    black_box(&built.author),
                    black_box(entity),
                    black_box(query_hlc(i)),
                )
            };
            let _ = timed(batch, &call);
            for _ in 0..SAMPLES_PER_SEED {
                results[3].push(timed(batch, &call));
            }
        }
    }
    results
}

fn allow_all_baseline(seeds: u64) -> Vec<f64> {
    let allow_all = AllowAll;
    let key = Ed25519Signer::from_seed([0x0b; 32]).public_key();
    let entities: Vec<EntityName> = (0..16)
        .map(|salt| {
            format!("/t1/c42/state/track/{salt:04x}")
                .parse()
                .expect("nom conforme")
        })
        .collect();
    let call = |i: usize| {
        let entity = &entities[i % entities.len()];
        allow_all.can_write(black_box(&key), black_box(entity), black_box(query_hlc(i)))
    };
    let batch = 100_000;
    let _ = timed(batch, &call);
    let mut values = Vec::with_capacity(SAMPLES_PER_SEED * usize::try_from(seeds).unwrap_or(1));
    for _ in 0..seeds {
        for _ in 0..SAMPLES_PER_SEED {
            values.push(timed(batch, &call));
        }
    }
    values
}

pub(crate) fn run(seeds: u64) {
    println!(
        "## Évaluation du registre : is_authorized et can_write, hôte, {seeds} graines, \
         {SAMPLES_PER_SEED} échantillons par graine\n"
    );
    let baseline = allow_all_baseline(seeds);
    stats::line("can_write AllowAll (base)", "ns", &baseline);
    for count in COUNTS {
        let results = measure(seeds, count);
        let label = format!("{count} clés");
        stats::line(
            &format!("is_authorized {label} autorisée"),
            "ns",
            &results[0],
        );
        stats::line(
            &format!("is_authorized {label} révoquée"),
            "ns",
            &results[1],
        );
        stats::line(&format!("can_write {label} autorisée"), "ns", &results[2]);
        stats::line(&format!("can_write {label} refusée"), "ns", &results[3]);
    }
}
