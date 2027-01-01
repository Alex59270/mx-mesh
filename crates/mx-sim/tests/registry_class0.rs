//! Un registre plus grand que ce qu'un nœud de classe 0 vérifie d'un coup finit par lui arriver.

use std::num::NonZeroU64;

use mx_core::{Hlc, Millis, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::EngineConfig;
use mx_ports::{Signer, Store};
use mx_sim::{Simulation, SimulationSetup, TraceEntry, START};
use mx_transport_sim::{LinkParams, LinkProfile, Permille, Random, SplitMix64};

const ADMIN: usize = 0;
const SMALL: usize = 1;

fn at(millis: u64) -> UnixMillis {
    UnixMillis(START.0 + millis)
}

fn link(latency: u64) -> LinkParams {
    LinkParams {
        latency: Millis(latency),
        loss: Permille::try_from(0).expect("au plus 1000"),
    }
}

/// Lien à `rate` bits par seconde, sans limite si `None`.
fn profile(rate: Option<u64>) -> LinkProfile {
    rate.and_then(NonZeroU64::new)
        .map_or_else(LinkProfile::default, |rate| {
            LinkProfile::default().rate_bps(rate)
        })
}

fn keys(seed: u64, count: u64) -> (Vec<PublicKey>, u64) {
    let mut rng = SplitMix64::new(seed ^ 0x704);
    let keys = (0..count)
        .map(|_| {
            let mut bytes = [0; 32];
            for chunk in bytes.chunks_mut(8) {
                chunk.copy_from_slice(&rng.next_u64().to_le_bytes());
            }
            Ed25519Signer::from_seed(bytes).public_key()
        })
        .collect();
    (keys, rng.next_u64() % count)
}

fn registry_ops(sim: &Simulation, node: usize) -> usize {
    sim.engine(node)
        .expect("nœud")
        .store()
        .sync_keys(None, usize::MAX)
        .expect("lu")
        .len()
}

fn simulation(seed: u64, small: EngineConfig) -> Simulation {
    let setup = SimulationSetup::new(seed, 2, 1).with_node_engine_config(SMALL, small);
    Simulation::from_setup(setup)
        .expect("simulation")
        .with_periodic_reconciliation()
}

/// Fait avancer de 100 ms en 100 ms jusqu'à ce que le petit nœud tienne `want` opérations.
fn arrival(sim: &mut Simulation, from: u64, want: usize) -> Option<u64> {
    (1..=3_000).map(|turn| turn * 100).find(|&after| {
        sim.run_until(at(from + after)).expect("avance");
        registry_ops(sim, SMALL) >= want
    })
}

/// Deux périodes de classe 0 après l'arrivée à `from`, quatre sans qu'aucune opération ne soit
/// reçue.
fn assert_quiet(sim: &mut Simulation, from: u64) {
    let period = EngineConfig::class_0().sync_period.0;
    sim.run_until(at(from + 2 * period)).expect("avance");
    let mark = sim.trace().len();
    sim.run_until(at(from + 6 * period)).expect("avance");
    let received = sim.trace()[mark..]
        .iter()
        .filter(|entry| matches!(entry, TraceEntry::Ingested { .. }))
        .count();
    assert_eq!(received, 0);
}

/// Un nœud coupé manque la seule révocation parmi `count` opérations ; le lien revient à
/// 250 kbit/s.
fn missed_revocation(seed: u64, count: u64) {
    let (keys, missing) = keys(seed, count);
    let mut sim = simulation(seed, EngineConfig::class_0());
    let first = sim
        .connect_with_profiles(ADMIN, SMALL, link(5), profile(None), profile(None))
        .expect("lien");
    let mut now = 1_000;
    sim.run_until(at(now)).expect("avance");
    for (rank, key) in (0..).zip(&keys) {
        if rank != missing {
            sim.enrol(ADMIN, key).expect("enrôlement");
            now += 300;
            sim.run_until(at(now)).expect("avance");
        }
    }
    now += 700_000;
    sim.run_until(at(now)).expect("avance");
    assert_eq!(
        registry_ops(&sim, SMALL),
        registry_ops(&sim, ADMIN),
        "montage"
    );
    sim.disconnect_link(first).expect("coupure");
    let revoked = usize::try_from((missing + 1) % count).expect("petit");
    sim.revoke(ADMIN, &keys[revoked], Hlc::from_raw(at(now).0 << 16))
        .expect("révocation");
    now += 1_000;
    sim.run_until(at(now)).expect("avance");
    let want = registry_ops(&sim, ADMIN);

    let rate = profile(Some(250_000));
    sim.reconnect_link_with_profiles(first, link(20), rate.clone(), rate)
        .expect("retour");

    let after = arrival(&mut sim, now, want);
    assert!(after.is_some_and(|after| after <= 10_000), "{after:?}");
    assert_quiet(&mut sim, now + after.expect("arrivé"));
}

/// Un nœud de réglage `small` qui n'a rien reçu se connecte à un registre de `count`
/// enrôlements.
fn new_node(seed: u64, count: u64, small: EngineConfig, rate: Option<u64>, within: u64) {
    let (keys, _) = keys(seed, count);
    let mut sim = simulation(seed, small);
    let mut now = 1_000;
    for key in &keys {
        sim.enrol(ADMIN, key).expect("enrôlement");
        now += 10;
        sim.run_until(at(now)).expect("avance");
    }
    let want = registry_ops(&sim, ADMIN);

    sim.connect_with_profiles(ADMIN, SMALL, link(20), profile(rate), profile(rate))
        .expect("lien");

    let after = arrival(&mut sim, now, want);
    assert!(after.is_some_and(|after| after <= within), "{after:?}");
    assert_quiet(&mut sim, now + after.expect("arrivé"));
}

#[test]
fn a_missed_revocation_among_fifty_operations_reaches_a_class_0_node() {
    missed_revocation(101, 50);
}

#[test]
fn a_new_class_0_node_gets_a_registry_of_fifty_operations() {
    new_node(101, 50, EngineConfig::class_0(), Some(250_000), 240_000);
}

#[test]
fn a_registry_larger_than_the_default_burst_reaches_a_new_node_at_unlimited_rate() {
    new_node(101, 400, EngineConfig::default(), None, 40_000);
}

#[test]
fn a_registry_of_512_operations_reaches_a_new_node_at_ten_megabits() {
    new_node(101, 512, EngineConfig::default(), Some(10_000_000), 40_000);
}
