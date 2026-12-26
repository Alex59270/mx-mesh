use std::num::NonZeroU64;

use mx_core::{EntityName, Millis, Priority, UnixMillis};
use mx_engine::EngineConfig;
use mx_ports::LocalWrite;
use mx_sim::scenario::Scenario;
use mx_sim::{Direction, Simulation};
use mx_transport_sim::{LinkParams, LinkProfile, Permille};

const REVUE_EXTERNE: [(&str, &str); 5] = [
    (
        "1-concurrent-writes",
        include_str!("../scenarios/revue-externe/1-concurrent-writes.toml"),
    ),
    (
        "2-flapping-asymmetric",
        include_str!("../scenarios/revue-externe/2-flapping-asymmetric.toml"),
    ),
    (
        "3-loop-star-5nodes",
        include_str!("../scenarios/revue-externe/3-loop-star-5nodes.toml"),
    ),
    (
        "4-clock-jump-and-sleep",
        include_str!("../scenarios/revue-externe/4-clock-jump-and-sleep.toml"),
    ),
    (
        "5-fast-tick-host",
        include_str!("../scenarios/revue-externe/5-fast-tick-host.toml"),
    ),
];

#[test]
fn all_five_revue_externe_scenarios_converge() {
    for (label, text) in REVUE_EXTERNE {
        let scenario = Scenario::parse(text).unwrap_or_else(|err| panic!("{label}: {err}"));
        let seed = scenario.seeds()[0];
        let run = scenario
            .run(seed)
            .unwrap_or_else(|err| panic!("{label} (graine {seed}): {err}"));
        assert!(
            run.outcome.t_converge.is_some()
                && run.outcome.identical_journals
                && run.outcome.identical_states,
            "{label} (graine {seed}) doit converger : {:?}",
            run.outcome
        );
    }
}

#[test]
fn flash_under_9600bps_saturation_keeps_p99_under_2s_zero_drop_and_coalesces_obs() {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    let mut sim = Simulation::with_config(1, 2, config).expect("simulation");
    let profile = LinkProfile::default()
        .rate_bps(NonZeroU64::new(9_600).expect("non nul"))
        .queue_bytes(4_096);
    let link_id = sim
        .connect_with_profiles(
            0,
            1,
            LinkParams {
                latency: Millis(20),
                loss: Permille::try_from(0).expect("valide"),
            },
            profile.clone(),
            profile,
        )
        .expect("lien");
    sim.run_until_idle().expect("amorçage");

    let base = sim.now().0;
    let obs_entity: EntityName = "/t1/c42/obs/track/pos0".parse().expect("nom");
    let flash_entity: EntityName = "/t1/c42/obs/alert/flsh".parse().expect("nom");

    // 30 s de charge saturante : 400 Routine state (dépasse largement 9,6 kbit/s = 1 200 o/s)
    // + 300 obs Routine (10 Hz) + 15 alertes Flash (toutes les 2 s).
    let mut obs_written = 0_u64;
    let mut last_obs_payload = Vec::new();
    let mut flash_sent_at: Vec<(u8, u64)> = Vec::new();
    let mut flash_seq = 0_u8;

    // Pré-charge la file Routine pour saturer le lien dès t = 0.
    for k in 0..400_u16 {
        let entity: EntityName = format!("/t1/c42/state/track/r{k:03}").parse().expect("nom");
        let payload = mx_crdt::Mutation::Set(vec![u8::try_from(k & 0xFF).unwrap_or(0); 40])
            .encode()
            .expect("encodable");
        sim.write(
            0,
            LocalWrite {
                entity,
                priority: Priority::Routine,
                payload,
            },
        )
        .expect("écriture Routine");
    }

    for step in 0..300_u64 {
        let target = UnixMillis(base + step * 100);
        sim.run_until(target).expect("avance");
        let payload = vec![u8::try_from(step & 0xFF).unwrap_or(0); 32];
        last_obs_payload = payload.clone();
        sim.write(
            0,
            LocalWrite {
                entity: obs_entity.clone(),
                priority: Priority::Routine,
                payload,
            },
        )
        .expect("obs 10 Hz");
        obs_written += 1;

        if step % 20 == 0 {
            flash_seq = flash_seq.wrapping_add(1);
            sim.write(
                0,
                LocalWrite {
                    entity: flash_entity.clone(),
                    priority: Priority::Flash,
                    payload: vec![flash_seq; 24],
                },
            )
            .expect("alerte Flash");
            flash_sent_at.push((flash_seq, target.0));
        }
    }
    sim.run_until_idle().expect("vidange complète");

    let counts = sim
        .link_counts(link_id, Direction::Forward)
        .expect("compteurs");
    assert_eq!(
        counts.dropped.frames, 0,
        "zéro drop attendu sur la file 4 096 o"
    );

    assert_eq!(flash_sent_at.len(), 15, "15 alertes Flash émises");
    let mut latencies_ms = Vec::new();
    for (seq, sent_at) in &flash_sent_at {
        let received_at = sim
            .published(1)
            .iter()
            .find(|u| u.entity == flash_entity && u.value.first() == Some(seq))
            .map(|u| {
                sim.trace()
                    .iter()
                    .find_map(|entry| match entry {
                        mx_sim::TraceEntry::Published {
                            at,
                            node: 1,
                            entity,
                            hlc,
                        } if entity == &flash_entity && *hlc == u.hlc => Some(at.0),
                        _ => None,
                    })
                    .expect("trace publication")
            })
            .unwrap_or_else(|| panic!("alerte Flash {seq} non reçue"));
        latencies_ms.push(received_at.saturating_sub(*sent_at));
    }
    latencies_ms.sort_unstable();
    let p99 = latencies_ms[(latencies_ms.len() * 99) / 100];
    assert!(
        p99 < 2_000,
        "p99 Flash sous saturation doit être < 2 000 ms, obtenu {p99} ms ({latencies_ms:?})"
    );

    let obs_delivered = u64::try_from(
        sim.published(1)
            .iter()
            .filter(|u| u.entity == obs_entity)
            .count(),
    )
    .unwrap_or(u64::MAX);
    assert!(
        obs_delivered >= 1,
        "les obs doivent être effectivement livrées (pas de famine)"
    );
    assert_eq!(
        sim.published_state(1, &obs_entity),
        Some(last_obs_payload.as_slice()),
        "la dernière valeur obs doit être livrée au récepteur"
    );
    let coalesced_pct = (obs_written.saturating_sub(obs_delivered)) * 100 / obs_written;
    assert!(
        coalesced_pct > 90,
        "> 90 % d'obs coalescées attendu, obtenu {coalesced_pct} % ({obs_delivered}/{obs_written} livrées)"
    );
}
