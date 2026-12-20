//! Mesures 35 et 36 à la couture du port `Scheduler` : délai `Flash` sous saturation
//! `Routine`, octets économisés par la coalescence des `obs`.
//!
//! `cargo run --release -p mx-sim --example mesures_sched` (voir
//! `scripts/mesures-sched.sh`). Variables : `MX_SEEDS` (30).

use mx_core::{
    DataClass, EntityName, Envelope, Hlc, OpMeta, Operation, Priority, PublicKey, Signature,
};
use mx_crypto::{compress_short, op_id};
use mx_ports::{Frame, Outgoing, Scheduler};
use mx_sched::{LinkScheduler, RoutineReserve};
use mx_transport_sim::{Random, SplitMix64};

const BUDGET: usize = 200;
const BASE_HLC: u64 = 0x019b_76da_a800_0000;
const AUTHOR: PublicKey = PublicKey([0x07; 32]);

fn entity(text: &str) -> EntityName {
    text.parse().expect("nom conforme")
}

fn obs_outgoing(
    priority: Priority,
    entity_text: &str,
    payload_len: usize,
    salt: u8,
) -> (Vec<u8>, Outgoing) {
    let name = entity(entity_text);
    let payload = vec![salt; payload_len];
    let op = Operation::new(
        name.clone(),
        Vec::new(),
        Hlc::from_raw(BASE_HLC),
        AUTHOR,
        priority,
        payload,
    )
    .expect("obs sans parent");
    let envelope = Envelope::Unit {
        op: op.clone(),
        signature: Signature([0; 64]),
    };
    let unit = compress_short(&envelope).expect("obs compressible");
    let body = unit.encode();
    let meta = OpMeta {
        id: op_id(&op),
        entity: name,
        class: DataClass::Obs,
        priority,
        hlc: op.hlc(),
        author: AUTHOR,
        encoded_len: body.len(),
    };
    (body.clone(), Outgoing::Operation { meta, bytes: body })
}

fn payload_len(rng: &mut SplitMix64) -> usize {
    let value = u8::try_from(rng.next_u64() % 32).expect("moins de 32") + 1;
    usize::from(value)
}

fn first_item_body(frame: &Frame) -> &[u8] {
    let bytes = &frame.bytes;
    if bytes.first() == Some(&2) {
        let len = usize::from(u16::from_be_bytes([bytes[2], bytes[3]]));
        &bytes[4..4 + len]
    } else {
        &bytes[1..]
    }
}

fn measure_flash_delay(seeds: u64) -> Vec<(u64, usize)> {
    let mut results = Vec::new();
    for seed in 1..=seeds {
        let mut rng = SplitMix64::new(seed);
        let mut scheduler = LinkScheduler::new(RoutineReserve::new(5).expect("réserve valide"));
        let mut flash_body = Vec::new();
        for index in 0..400_u32 {
            let len = payload_len(&mut rng);
            let entity = format!("/t1/c42/obs/track/r{index:04}");
            let (_, item) = obs_outgoing(
                Priority::Routine,
                &entity,
                len,
                u8::try_from(index % 200).expect("petit"),
            );
            scheduler.enqueue(item);
        }
        let target = 5 + usize::try_from(rng.next_u64() % 15).expect("moins de 15");
        let mut frames = 0_usize;
        let mut bytes_before = 0_usize;
        let mut next = scheduler.next_frame(BUDGET);
        while let Some(frame) = next {
            if frames == target {
                let len = frame.bytes.len();
                let offset = usize::try_from(rng.next_u64() % u64::try_from(len).expect("non nul"))
                    .expect("dans la trame");
                bytes_before = len - offset;
                let (body, flash) =
                    obs_outgoing(Priority::Flash, "/t1/c42/obs/track/fffff", 32, 0xaa);
                flash_body = body;
                scheduler.enqueue(flash);
                let following = scheduler.next_frame(BUDGET).expect("trame suivante");
                assert_eq!(
                    first_item_body(&following),
                    flash_body.as_slice(),
                    "la Flash doit ouvrir la trame suivante"
                );
                break;
            }
            frames += 1;
            next = scheduler.next_frame(BUDGET);
        }
        assert!(
            !flash_body.is_empty(),
            "aucune Flash n'a été injectée pour la graine {seed}"
        );
        results.push((seed, bytes_before));
    }
    results
}

fn drain_bytes(scheduler: &mut LinkScheduler) -> usize {
    let mut total = 0_usize;
    while let Some(frame) = scheduler.next_frame(BUDGET) {
        total += frame.bytes.len();
    }
    total
}

fn measure_coalescence(seeds: u64) -> Vec<(u64, usize, usize, usize)> {
    const ENTITIES: usize = 8;
    const ROUNDS: usize = 20;
    let mut results = Vec::new();
    for seed in 1..=seeds {
        let mut rng = SplitMix64::new(seed.wrapping_mul(1_000_003).wrapping_add(17));
        let mut writes: Vec<(String, usize, u8)> = Vec::new();
        for _ in 0..ROUNDS {
            let mut order: Vec<usize> = (0..ENTITIES).collect();
            for position in (1..ENTITIES).rev() {
                let span = u64::try_from(position + 1).expect("petit");
                let other = usize::try_from(rng.next_u64() % span).expect("dans l'ordre");
                order.swap(position, other);
            }
            for entity_index in order {
                let len = payload_len(&mut rng);
                let salt = u8::try_from(rng.next_u64() % 256).expect("octet");
                writes.push((format!("/t1/c42/obs/track/e{entity_index:02}"), len, salt));
            }
        }
        let mut without = LinkScheduler::new(RoutineReserve::new(5).expect("réserve valide"));
        let mut without_bytes = 0_usize;
        for (name, len, salt) in &writes {
            let (_, item) = obs_outgoing(Priority::Routine, name, *len, *salt);
            without.enqueue(item);
            without_bytes += drain_bytes(&mut without);
        }
        let mut coalesced = LinkScheduler::new(RoutineReserve::new(5).expect("réserve valide"));
        for (name, len, salt) in &writes {
            let (_, item) = obs_outgoing(Priority::Routine, name, *len, *salt);
            coalesced.enqueue(item);
        }
        let coalesced_bytes = drain_bytes(&mut coalesced);
        results.push((seed, without_bytes, coalesced_bytes, ENTITIES));
    }
    results
}

fn median(values: &[usize]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let len = sorted.len();
    if len % 2 == 1 {
        f64::from(u32::try_from(sorted[len / 2]).expect("petit")) / 1.0
    } else {
        (f64::from(u32::try_from(sorted[len / 2 - 1]).expect("petit"))
            + f64::from(u32::try_from(sorted[len / 2]).expect("petit")))
            / 2.0
    }
}

fn p99(values: &[usize]) -> usize {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let rank = (sorted.len() * 99).div_ceil(100);
    sorted[rank.saturating_sub(1)]
}

fn main() {
    let seeds: u64 = std::env::var("MX_SEEDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(30);
    let delay = measure_flash_delay(seeds);
    let octets: Vec<usize> = delay.iter().map(|(_, bytes)| *bytes).collect();
    let millis: Vec<usize> = octets.iter().map(|bytes| bytes * 8).collect();
    println!("mesure35 graines={seeds} budget={BUDGET} reserve=5% debit=1kbit/s");
    println!(
        "mesure35 octets_avant_flash mediane={:.1} p99={}",
        median(&octets),
        p99(&octets)
    );
    println!(
        "mesure35 delai_a_1kbit_s_ms mediane={:.1} p99={}",
        median(&millis),
        p99(&millis)
    );
    println!(
        "mesure35 octets_par_graine={}",
        octets
            .iter()
            .enumerate()
            .map(|(index, value)| format!("{}:{}", index + 1, value))
            .collect::<Vec<_>>()
            .join(",")
    );

    let coalescence = measure_coalescence(seeds);
    let saved: Vec<usize> = coalescence
        .iter()
        .map(|(_, without, coalesced, _)| without.saturating_sub(*coalesced))
        .collect();
    let without_total: usize = coalescence.iter().map(|(_, without, _, _)| *without).sum();
    let coalesced_total: usize = coalescence
        .iter()
        .map(|(_, _, coalesced, _)| *coalesced)
        .sum();
    println!(
        "mesure36 graines={seeds} entites=8 tours=20 budget={BUDGET} obs_par_graine={}",
        8 * 20
    );
    println!(
        "mesure36 octets_economises mediane={:.1} p99={}",
        median(&saved),
        p99(&saved)
    );
    println!(
        "mesure36 totaux sans_coalescence={without_total} avec_coalescence={coalesced_total} economises={}",
        without_total.saturating_sub(coalesced_total)
    );
    println!(
        "mesure36 octets_economises_par_graine={}",
        saved
            .iter()
            .enumerate()
            .map(|(index, value)| format!("{}:{}", index + 1, value))
            .collect::<Vec<_>>()
            .join(",")
    );
    println!("fin : mesures_sched");
}
