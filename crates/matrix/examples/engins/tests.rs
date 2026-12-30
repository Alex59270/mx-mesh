//! Les critères de l'exemple, un essai chacun. Linux : l'aléa vient de `/dev/urandom`.

use std::collections::BTreeSet;
use std::path::Path;

use matrix::mx_core::{NodeId, PublicKey};
use matrix::ports::Store;
use mx_store_redb::RedbStore;

use crate::bench::{Bench, Wire, PERIOD_MS, UNLIMITED};
use crate::fleet_node::Trace;
use crate::network::{AppResult, THEATRE};

const TRACE: Trace = Trace {
    positions_per_segment: 50,
    ring: 240,
};

#[test]
fn after_a_cut_the_station_has_every_alert_and_each_current_position() -> AppResult<()> {
    let mut bench = Bench::new("alertes", UNLIMITED, TRACE)?;
    bench.advance(2_000)?;
    bench.cut.set(true);
    for i in 0..3 {
        bench.vehicle_mut(0).alert("obstacle")?;
        bench.vehicle_mut(1).alert("batterie")?;
        bench.advance(1_000 + i * 100)?;
    }
    assert!(
        bench.station().view().alerts.is_empty(),
        "le lien est coupé"
    );
    bench.restore()?;
    bench.advance(1_000)?;
    let view = bench.station().view();
    assert_eq!(view.alerts.len(), 6, "{:?}", view.alerts);
    for vehicle in ["a", "b"] {
        let age = bench.wall_ms() - view.positions[vehicle].t;
        assert!(age <= 500, "position de {vehicle} vieille de {age} ms");
    }
    Ok(())
}

#[test]
fn an_engine_restarted_during_the_cut_loses_no_recorded_alert() -> AppResult<()> {
    let mut bench = Bench::new("redemarrage", UNLIMITED, TRACE)?;
    bench.advance(2_000)?;
    bench.cut.set(true);
    let raised = bench.vehicle_mut(0).alert("obstacle")?;
    // Le pas qui écrit l'alerte la valide ; l'engin s'éteint ensuite sans arrêt propre.
    bench.advance(20)?;
    bench.vehicles[0] = None;
    bench.advance(2_000)?;
    bench.vehicles[0] = Some(bench.vehicle(0)?);
    bench.advance(2_000)?;
    bench.restore()?;
    bench.advance(1_000)?;
    let alerts = bench.station().view().alerts.clone();
    assert_eq!(alerts, [raised].into(), "{alerts:?}");
    Ok(())
}

/// Ce qu'une coupure de 10 min à 10 Hz devient sur `wire`.
#[derive(Debug)]
struct Measurement {
    emitted: usize,
    returned: usize,
    /// Après le retour, jusqu'à la première position courante de moins de 5 s.
    fresh_ms: u64,
    /// Pire âge de la position courante ensuite.
    worst_age_ms: u64,
    /// Après le retour, jusqu'à la dernière position de la coupure.
    catch_up_ms: Option<u64>,
    /// Octets mis sur les fils des deux engins après le retour : vers le poste, puis depuis lui.
    bytes: [u64; 2],
    /// Pire délai jusqu'au poste d'une alerte levée après le retour ; `None` sans alerte levée.
    worst_alert_ms: Option<u64>,
}

const TEN_MINUTES: u64 = 600_000;

/// Une coupure à observer.
#[derive(Debug, Clone, Copy)]
struct Cut {
    wire: Wire,
    trace: Trace,
    duration_ms: u64,
    /// Après le retour, chaque engin lève une alerte par seconde.
    alerts: bool,
}

impl Cut {
    fn of_ten_minutes(wire: Wire) -> Self {
        Self {
            wire,
            trace: TRACE,
            duration_ms: TEN_MINUTES,
            alerts: false,
        }
    }
}

fn ten_minute_cut(name: &str, wire: Wire) -> AppResult<Measurement> {
    cut_with(name, Cut::of_ten_minutes(wire))
}

fn cut_with(name: &str, cut: Cut) -> AppResult<Measurement> {
    let mut bench = Bench::new(name, cut.wire, cut.trace)?;
    bench.advance(5_000)?;
    bench.cut.set(true);
    let begin = bench.wall_ms();
    bench.advance(cut.duration_ms)?;
    let end = bench.wall_ms();
    let during = |t: u64| t > begin && t <= end;
    let emitted = 2 * (end - begin) / PERIOD_MS;
    bench.restore()?;
    let (mut fresh_ms, mut worst_age_ms, mut catch_up_ms) = (None, 0, None);
    let mut returned = 0;
    let before = bench.bytes();
    // Alertes levées et pas encore au poste, avec leur date.
    let mut awaited = Vec::new();
    let mut worst_alert_ms = None;
    for tick in 0..1_500 {
        // Les dix dernières secondes n'en lèvent plus : toutes ont le temps d'arriver.
        if cut.alerts && tick % 10 == 0 && tick < 1_400 {
            for i in 0..2 {
                let alert = bench.vehicle_mut(i).alert("obstacle")?;
                awaited.push((alert, bench.wall_ms()));
            }
        }
        for _ in 0..5 {
            bench.advance(20)?;
            let now = bench.wall_ms();
            let view = bench.station().view();
            awaited.retain(|(alert, raised)| {
                let arrived = view.alerts.contains(alert);
                if arrived {
                    worst_alert_ms = worst_alert_ms.max(Some(now - raised));
                }
                !arrived
            });
        }
        let elapsed = bench.wall_ms() - end;
        let view = bench.station().view();
        let age = ["a", "b"]
            .iter()
            .map(|vehicle| bench.wall_ms() - view.positions[*vehicle].t)
            .max()
            .unwrap_or(u64::MAX);
        if age < 5_000 {
            fresh_ms.get_or_insert(elapsed);
        }
        if fresh_ms.is_some() {
            worst_age_ms = worst_age_ms.max(age);
        }
        let seen = view.trace.iter().filter(|(_, t)| during(*t)).count();
        if seen > returned {
            returned = seen;
            catch_up_ms = Some(elapsed);
        }
    }
    assert!(awaited.is_empty(), "alertes jamais arrivées : {awaited:?}");
    let measurement = Measurement {
        emitted: usize::try_from(emitted)?,
        returned,
        fresh_ms: fresh_ms.unwrap_or(u64::MAX),
        worst_age_ms,
        catch_up_ms,
        bytes: [0, 1].map(|direction| bench.bytes()[direction] - before[direction]),
        worst_alert_ms,
    };
    println!("{name} {cut:?} : {measurement:?}");
    Ok(measurement)
}

fn check(measurement: &Measurement) {
    assert!(
        measurement.returned * 100 >= measurement.emitted * 99,
        "{measurement:?}"
    );
    assert!(measurement.fresh_ms <= 5_000, "{measurement:?}");
    assert!(measurement.worst_age_ms <= 5_000, "{measurement:?}");
}

#[test]
fn a_restarted_engine_writes_after_the_segments_of_its_journal() -> AppResult<()> {
    let mut bench = Bench::new("numeros", UNLIMITED, TRACE)?;
    bench.advance(2_000)?;
    bench.cut.set(true);
    let begin = bench.wall_ms();
    bench.advance(12_000)?;
    let stopped_at = bench.wall_ms();
    bench.power_off(0)?;
    bench.advance(1_000)?;
    bench.vehicles[0] = Some(bench.vehicle(0)?);
    bench.advance(12_000)?;
    bench.restore()?;
    bench.advance(5_000)?;
    let view = bench.station().view();
    let before = view
        .trace
        .iter()
        .filter(|(vehicle, t)| vehicle == "a" && *t > begin && *t <= stopped_at)
        .count();
    assert_eq!(before, usize::try_from((stopped_at - begin) / PERIOD_MS)?);
    Ok(())
}

/// Noms de trace que garde le journal `journal`, par les seules API du journal.
fn journal_segments(journal: &Path, fleet_node: NodeId) -> AppResult<usize> {
    let store = RedbStore::open(journal, THEATRE, PublicKey(fleet_node.0))?;
    let mut names = BTreeSet::new();
    let mut after = None;
    loop {
        let page = store.sync_keys(after.as_ref(), 256)?;
        let Some(last) = page.last().copied() else {
            return Ok(names.len());
        };
        for key in page {
            if let Some(op) = store.get(&key.id)? {
                let name = op.op().id().as_str().to_owned();
                if name.starts_with("/t1/c42/obs/trace/a-") {
                    names.insert(name);
                }
            }
        }
        after = Some(last);
    }
}

#[test]
fn after_two_turns_the_journals_keep_no_more_segments_than_the_ring() -> AppResult<()> {
    // L'anneau de l'exemple, avec des segments de 0,5 s pour en faire deux tours en 4 min.
    let short = Trace {
        positions_per_segment: 5,
        ..TRACE
    };
    let mut bench = Bench::new("anneau", UNLIMITED, short)?;
    bench.advance(2 * short.ring * 500 + 5_000)?;
    let [a, station] = [&bench.fleet.vehicles[0], &bench.fleet.station].map(Clone::clone);
    bench.power_off(0)?;
    bench.station = None;
    for me in [a, station] {
        let names = journal_segments(&me.journal, me.id)?;
        assert_eq!(
            names,
            usize::try_from(short.ring)?,
            "journal de {}",
            me.name
        );
    }
    Ok(())
}

#[test]
fn the_real_run_over_udp_keeps_alerts_and_positions_through_a_cut_and_a_restart() -> AppResult<()> {
    let dir = std::env::temp_dir().join(format!("mx-engins-{}-reel", std::process::id()));
    let report = crate::demo::run(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    let report = report?;
    println!("{report}");
    assert_eq!(report.alerts, [2, 2], "{report}");
    assert!(report.age_ms.iter().all(|age| *age < 2_000), "{report}");
    let [returned, emitted] = report.trace;
    // L'engin redémarré perd au plus ce qu'il n'avait pas encore mis sur disque.
    assert!(emitted >= 40 && returned * 3 >= emitted * 2, "{report}");
    assert_eq!(report.rejected, 0, "{report}");
    Ok(())
}

fn radio(kbits: u64) -> Wire {
    Wire {
        bits_per_second: kbits * 1_000,
        latency_ms: 20,
    }
}

#[test]
fn ten_minutes_of_positions_come_back_at_384_kbits_without_delaying_the_current_one(
) -> AppResult<()> {
    check(&ten_minute_cut("trace384", radio(384))?);
    Ok(())
}

#[test]
fn ten_minutes_of_positions_come_back_at_512_kbits_without_delaying_the_current_one(
) -> AppResult<()> {
    check(&ten_minute_cut("trace512", radio(512))?);
    Ok(())
}

/// Limite connue, figée : un progrès fera échouer cet essai, et le guide sera à reprendre.
#[test]
fn at_256_kbits_the_trace_still_delays_the_current_position_more_than_5_s() -> AppResult<()> {
    let measurement = ten_minute_cut("limite256", radio(256))?;
    assert!(
        measurement.returned * 100 >= measurement.emitted * 99,
        "{measurement:?}"
    );
    assert!(measurement.worst_age_ms > 5_000, "{measurement:?}");
    Ok(())
}

/// Les alertes attendent aussi dans la file du lien, bien qu'elles soient `Flash`.
fn alerts_during_the_catch_up(name: &str, kbits: u64) -> AppResult<()> {
    let measurement = cut_with(
        name,
        Cut {
            alerts: true,
            ..Cut::of_ten_minutes(radio(kbits))
        },
    )?;
    assert!(
        measurement.worst_alert_ms.is_some_and(|ms| ms <= 5_000),
        "{measurement:?}"
    );
    Ok(())
}

#[test]
fn alerts_raised_during_the_catch_up_reach_the_station_within_5_s_at_384_kbits() -> AppResult<()> {
    alerts_during_the_catch_up("alerte384", 384)
}

#[test]
fn alerts_raised_during_the_catch_up_reach_the_station_within_5_s_at_512_kbits() -> AppResult<()> {
    alerts_during_the_catch_up("alerte512", 512)
}

/// Les tables du guide d'intégration : 10 min avec et sans trace, puis 15 min.
#[test]
#[ignore = "mesure : à lancer à la main avec --ignored --nocapture"]
fn print_the_delay_table_from_64_to_512_kbits() -> AppResult<()> {
    let no_trace = Trace {
        positions_per_segment: usize::MAX,
        ..TRACE
    };
    for kbits in [64, 128, 256, 384, 512, 64_000] {
        for (label, trace) in [("avec", TRACE), ("sans", no_trace)] {
            for alerts in [false, true] {
                let cut = Cut {
                    trace,
                    alerts,
                    ..Cut::of_ten_minutes(radio(kbits))
                };
                let m = cut_with(&format!("table{kbits}-{label}-{alerts}"), cut)?;
                println!(
                    "10 min, {kbits} kbit/s, {label} trace, alertes {alerts} : {}/{}, pire âge {} \
                     ms, rattrapage {:?} ms, pire alerte {:?} ms, octets vers le poste {}, depuis {}",
                    m.returned,
                    m.emitted,
                    m.worst_age_ms,
                    m.catch_up_ms,
                    m.worst_alert_ms,
                    m.bytes[0],
                    m.bytes[1]
                );
            }
        }
    }
    for kbits in [384, 512] {
        for alerts in [false, true] {
            let cut = Cut {
                alerts,
                duration_ms: 900_000,
                ..Cut::of_ten_minutes(radio(kbits))
            };
            let m = cut_with(&format!("quart{kbits}-{alerts}"), cut)?;
            println!(
                "15 min, {kbits} kbit/s, alertes {alerts} : {}/{}, pire âge {} ms, rattrapage {:?} \
                 ms, pire alerte {:?} ms",
                m.returned, m.emitted, m.worst_age_ms, m.catch_up_ms, m.worst_alert_ms
            );
        }
    }
    Ok(())
}

#[test]
fn two_alerts_raised_in_the_same_step_both_reach_the_station() -> AppResult<()> {
    let mut bench = Bench::new("meme-instant", UNLIMITED, TRACE)?;
    bench.advance(2_000)?;
    bench.vehicle_mut(0).alert("obstacle")?;
    bench.vehicle_mut(0).alert("batterie")?;
    bench.advance(1_000)?;
    let alerts = bench.station().view().alerts.clone();
    assert_eq!(alerts.len(), 2, "{alerts:?}");
    Ok(())
}

/// Le cas le plus défavorable : l'horloge de l'engin est revenue à la date de la première alerte,
/// et le nœud n'a pas encore fait son premier pas, donc rien republié de son journal.
#[test]
fn an_alert_raised_after_a_restart_with_the_clock_back_replaces_no_older_one() -> AppResult<()> {
    let mut bench = Bench::new("horloge", UNLIMITED, TRACE)?;
    bench.advance(2_000)?;
    bench.vehicle_mut(0).alert("obstacle")?;
    bench.advance(1_000)?;
    bench.vehicles[0] = None;
    bench.vehicles[0] = Some(bench.vehicle(0)?);
    bench.clock_back_ms[0] = 1_000;
    bench.vehicle_mut(0).alert("batterie")?;
    bench.advance(1_000)?;
    let alerts = bench.station().view().alerts.clone();
    assert_eq!(alerts.len(), 2, "{alerts:?}");
    Ok(())
}
