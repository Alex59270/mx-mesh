//! Un registre plus grand que ce qu'un nœud de classe 0 vérifie d'un coup finit par lui arriver.

use std::num::NonZeroU64;

use mx_core::{Hlc, Millis, Priority, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::EngineConfig;
use mx_ports::{LocalWrite, Signer, Store};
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

fn setup(seed: u64, small: EngineConfig) -> SimulationSetup {
    SimulationSetup::new(seed, 2, 1).with_node_engine_config(SMALL, small)
}

fn simulation(seed: u64, small: EngineConfig) -> Simulation {
    Simulation::from_setup(setup(seed, small))
        .expect("simulation")
        .with_periodic_reconciliation()
}

/// Fait avancer de 100 ms en 100 ms jusqu'à ce que le petit nœud tienne `want` opérations.
fn arrival(sim: &mut Simulation, from: u64, want: usize) -> Option<u64> {
    (1..=6_000).map(|turn| turn * 100).find(|&after| {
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

/// Sans cadence, ce nœud ne reçoit jamais tout ce registre.
#[test]
fn a_new_class_0_node_gets_a_registry_of_two_hundred_operations() {
    for seed in 101..=103 {
        new_node(seed, 200, EngineConfig::class_0(), Some(1_000_000), 400_000);
    }
}

/// Quatre voisins envoient chacun leur copie au nœud neuf, qui paie la reconnaissance de chacune.
#[test]
fn a_new_class_0_node_with_four_neighbors_gets_a_registry_of_two_hundred_operations() {
    let (keys, _) = keys(101, 200);
    let five =
        SimulationSetup::new(101, 5, 1).with_node_engine_config(SMALL, EngineConfig::class_0());
    let mut sim = Simulation::from_setup(five)
        .expect("simulation")
        .with_periodic_reconciliation();
    let neighbors = 2..5;
    for neighbor in neighbors.clone() {
        sim.connect(ADMIN, neighbor, link(5)).expect("lien");
    }
    let mut now = 1_000;
    for key in &keys {
        sim.enrol(ADMIN, key).expect("enrôlement");
        now += 10;
        sim.run_until(at(now)).expect("avance");
    }
    now += 1_000;
    sim.run_until(at(now)).expect("avance");
    let want = registry_ops(&sim, ADMIN);

    let rate = profile(Some(1_000_000));
    for neighbor in [ADMIN].into_iter().chain(neighbors) {
        sim.connect_with_profiles(neighbor, SMALL, link(20), rate.clone(), rate.clone())
            .expect("lien");
    }

    let after = arrival(&mut sim, now, want);
    assert!(after.is_some_and(|after| after <= 400_000), "{after:?}");
}

#[test]
fn a_flash_written_while_the_registry_is_paced_does_not_wait_for_it() {
    let (keys, _) = keys(101, 200);
    // Un troisième nœud écrit les alertes, que l'administrateur relaie au petit nœud.
    const WRITER: usize = 2;
    let three = SimulationSetup::new(101, 3, 1)
        .with_node_engine_config(SMALL, EngineConfig::class_0())
        .with_fail_closed(false);
    let mut sim = Simulation::from_setup(three)
        .expect("simulation")
        .with_periodic_reconciliation();
    sim.connect(WRITER, ADMIN, link(5)).expect("lien");
    let mut now = 1_000;
    for key in &keys {
        sim.enrol(ADMIN, key).expect("enrôlement");
        now += 10;
        sim.run_until(at(now)).expect("avance");
    }
    let want = registry_ops(&sim, ADMIN);
    let rate = profile(Some(1_000_000));
    let paced_link = sim
        .connect_with_profiles(ADMIN, SMALL, link(20), rate.clone(), rate)
        .expect("lien");
    sim.set_flash_relay(paced_link, true).expect("lien");

    let (mut waiting, mut delays, mut paced) = (Vec::new(), Vec::new(), 0_u32);
    let mut held = 0;
    for step in 1..6_000_u64 {
        let after = step * 100;
        sim.run_until(at(now + after)).expect("avance");
        let registry = registry_ops(&sim, SMALL);
        // Au plus 15 par seconde, au-delà de l'amorçage : un envoi cadencé est en cours.
        let pacing = after > 100_000 && registry > held && registry - held <= 4;
        held = registry;
        if pacing {
            paced += 1;
            if paced % 20 == 1 {
                let entity = format!("/t1/c42/obs/alert/{paced}");
                let write = LocalWrite {
                    entity: entity.parse().expect("nom"),
                    priority: Priority::Flash,
                    payload: vec![7; 40],
                };
                sim.write(WRITER, write).expect("écriture");
                waiting.push((entity, after));
            }
        }
        let store = sim.engine(SMALL).expect("nœud").store();
        waiting.retain(|(entity, written)| {
            let name = entity.parse().expect("nom");
            let arrived = store.latest_obs(&name).expect("lu").is_some();
            if arrived {
                delays.push(after - written);
            }
            !arrived
        });
        if registry >= want && waiting.is_empty() {
            break;
        }
    }

    assert!(
        delays.len() >= 3,
        "montage : {delays:?}, en attente {waiting:?}"
    );

    assert!(waiting.is_empty(), "{waiting:?}");
    assert!(delays.iter().all(|&delay| delay <= 2_000), "{delays:?}");
}

#[test]
fn a_registry_larger_than_the_default_burst_reaches_a_new_node_at_unlimited_rate() {
    new_node(101, 400, EngineConfig::default(), None, 40_000);
}

#[test]
fn a_registry_of_512_operations_reaches_a_new_node_at_ten_megabits() {
    new_node(101, 512, EngineConfig::default(), Some(10_000_000), 40_000);
}
