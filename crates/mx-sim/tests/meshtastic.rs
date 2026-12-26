//! Profils radio Meshtastic : temps d'antenne, budget de lien, rediffusion et quota par nœud.

use mx_core::{EntityName, Millis, Priority, UnixMillis};
use mx_engine::EngineConfig;
use mx_ports::LocalWrite;
use mx_sim::clock::NodeClock;
use mx_sim::scenario::{Scenario, ScenarioError};
use mx_sim::SimError;
use mx_sim::{Direction, SimChannelId, SimLinkId, Simulation, SimulationSetup, TraceEntry, START};
use mx_transport_sim::{
    ChannelError, HopLimit, LinkParams, LinkProfile, Lora, LoraPreset, Micros, Permille,
    QUOTA_PER_HOUR,
};
use proptest::prelude::*;

const LATENCY: u64 = 5;
const SHORT: Lora = Lora::new(LoraPreset::ShortFast);

fn params(loss: u16) -> LinkParams {
    LinkParams {
        latency: Millis(LATENCY),
        loss: Permille::try_from(loss).expect("au plus 1000"),
    }
}

fn obs(number: u16, payload: usize) -> LocalWrite {
    LocalWrite {
        entity: format!("/t1/c42/obs/track/{number:04x}")
            .parse::<EntityName>()
            .expect("nom"),
        priority: Priority::Routine,
        payload: vec![7; payload],
    }
}

fn config() -> EngineConfig {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    config
}

fn setup(nodes: usize) -> SimulationSetup {
    SimulationSetup::new(1, nodes, 1)
        .with_fail_closed(false)
        .with_engine_config(config())
}

/// Liens radio `(a, b, perte)`, la même perte dans les deux sens.
fn radio(
    sim: &mut Simulation,
    radio: Lora,
    pairs: &[(usize, usize, u16)],
) -> (SimChannelId, Vec<SimLinkId>) {
    let channel = sim.add_radio_channel(radio, HopLimit::default());
    let ids = pairs
        .iter()
        .map(|&(a, b, loss)| {
            sim.connect_on_channel(
                channel,
                a,
                b,
                params(loss),
                LinkProfile::default(),
                LinkProfile::default(),
            )
            .expect("lien")
        })
        .collect();
    sim.run_until_idle().expect("trames de LinkUp");
    (channel, ids)
}

fn write(sim: &mut Simulation, node: usize, number: u16, payload: usize) {
    sim.write(node, obs(number, payload)).expect("écriture");
    sim.tick(node).expect("tick");
}

/// Instants, depuis `from`, des trames livrées à `node` après `mark`, avec leur taille.
fn deliveries(sim: &Simulation, mark: usize, from: UnixMillis, node: usize) -> Vec<(u64, usize)> {
    sim.trace()[mark..]
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Delivered {
                at, node: to, len, ..
            } if *to == node => Some((at.0 - from.0, *len)),
            _ => None,
        })
        .collect()
}

fn repetitions(sim: &Simulation, mark: usize) -> Vec<usize> {
    sim.trace()[mark..]
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Repeated { node, .. } => Some(*node),
            _ => None,
        })
        .collect()
}

#[test]
fn a_frame_on_a_radio_link_lasts_the_airtime_of_its_packet() {
    let mut sim = Simulation::from_setup(setup(2)).expect("simulation");
    radio(&mut sim, SHORT, &[(0, 1, 0)]);
    let (mark, from) = (sim.trace().len(), sim.now());
    write(&mut sim, 1, 1, 32);
    sim.run_until_idle().expect("exécution");
    let got = deliveries(&sim, mark, from, 0);
    let (at, len) = got[0];
    assert_eq!(got.len(), 1);
    assert_eq!(at, SHORT.airtime(len).0.div_ceil(1_000) + LATENCY);
}

#[test]
fn a_radio_link_carries_frames_of_233_bytes_less_its_sealing() {
    let largest = |link: Option<Lora>, payload: usize| {
        let mut sim = Simulation::from_setup(setup(2)).expect("simulation");
        match link {
            Some(lora) => {
                radio(&mut sim, lora, &[(0, 1, 0)]);
            }
            None => {
                sim.connect(0, 1, params(0)).expect("lien");
                sim.run_until_idle().expect("trames de LinkUp");
            }
        }
        let mark = sim.trace().len();
        sim.write(1, obs(1, payload)).ok();
        sim.tick(1).expect("tick");
        sim.run_until_idle().expect("exécution");
        deliveries(&sim, mark, START, 0).first().map(|got| got.1)
    };
    // Charge dont la trame dépasse le budget par défaut de 200 o et tient dans 233 o.
    let payload = (1..=236)
        .rev()
        .find(|&payload| largest(Some(SHORT), payload).is_some())
        .expect("une charge tient");
    let len = largest(Some(SHORT), payload).expect("livrée");
    assert!((201..=233).contains(&len), "trame de {len} o");
    assert_eq!(largest(Some(SHORT), payload + 1), None);
    assert_eq!(largest(None, payload), None);
    let sealed = SHORT.sealed(29).expect("tient");
    assert_eq!(largest(Some(sealed), payload), None);
    assert_eq!(largest(Some(sealed), payload - 29), Some(len - 29));
}

#[test]
fn a_third_node_repeats_and_the_addressee_gets_the_frame_it_missed() {
    let mut sim = Simulation::from_setup(setup(3)).expect("simulation");
    let (channel, ids) = radio(&mut sim, SHORT, &[(1, 0, 1_000), (1, 2, 0), (2, 0, 0)]);
    let mark = sim.trace().len();
    let before = sim.link_counts(ids[0], Direction::Forward).expect("lien");
    let earlier = sim.radio_usage(2)[0].1.repetitions;
    write(&mut sim, 1, 1, 32);
    sim.run_until_idle().expect("exécution");
    let from_one = sim.link_of(ids[0], 0).expect("lien");
    let second_chance = sim.trace()[mark..].iter().any(
        |entry| matches!(entry, TraceEntry::Delivered { node: 0, link, .. } if *link == from_one),
    );
    assert!(
        second_chance,
        "la trame directe est perdue, la répétition arrive"
    );
    assert!(repetitions(&sim, mark).contains(&2));
    assert!(
        !repetitions(&sim, mark).contains(&0),
        "le destinataire ne répète pas"
    );
    let after = sim.link_counts(ids[0], Direction::Forward).expect("lien");
    // Chaque trame que le nœud 2 entend arrive par lui, comptée une fois.
    let emitted = after.emitted.frames - before.emitted.frames;
    assert!(emitted > 0);
    assert_eq!(after.delivered.frames - before.delivered.frames, emitted);
    assert_eq!(after.lost.frames, before.lost.frames);
    assert_eq!(after.in_flight().frames, 0);
    let usage = sim.radio_usage(2);
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].0, channel);
    assert_eq!(
        usage[0].1.repetitions - earlier,
        u64::try_from(repetitions(&sim, mark).iter().filter(|&&n| n == 2).count()).expect("petit")
    );
}

#[test]
fn a_frame_nobody_can_repeat_is_counted_lost() {
    let mut sim = Simulation::from_setup(setup(2)).expect("simulation");
    let (_, ids) = radio(&mut sim, SHORT, &[(1, 0, 1_000)]);
    let mark = sim.trace().len();
    let before = sim.link_counts(ids[0], Direction::Forward).expect("lien");
    write(&mut sim, 1, 1, 32);
    sim.run_until_idle().expect("exécution");
    let after = sim.link_counts(ids[0], Direction::Forward).expect("lien");
    assert_eq!(after.lost.frames - before.lost.frames, 1);
    assert_eq!(after.delivered, before.delivered);
    assert_eq!(after.in_flight().frames, 0);
    assert!(repetitions(&sim, mark).is_empty());
    assert!(sim.trace()[mark..]
        .iter()
        .any(|entry| matches!(entry, TraceEntry::Lost { node: 1, .. })));
}

#[test]
fn a_sleeping_neighbour_does_not_repeat() {
    let start = START.0;
    let clock = NodeClock::identity()
        .with_sleep(UnixMillis(start + 60_000), UnixMillis(start + 120_000))
        .expect("veille");
    let mut sim = Simulation::from_setup(setup(3).with_node_clock(2, clock)).expect("simulation");
    radio(&mut sim, SHORT, &[(1, 0, 0), (1, 2, 0), (2, 0, 0)]);
    let repeated = |sim: &mut Simulation, number| {
        let mark = sim.trace().len();
        write(sim, 1, number, 32);
        sim.run_until_idle().expect("exécution");
        repetitions(sim, mark)
    };
    assert!(repeated(&mut sim, 1).contains(&2));
    sim.run_until(UnixMillis(start + 60_000)).expect("avance");
    assert!(!repeated(&mut sim, 2).contains(&2));
}

#[test]
fn a_cut_discards_the_frames_still_to_be_repeated() {
    let mut sim = Simulation::from_setup(setup(3)).expect("simulation");
    let (_, ids) = radio(&mut sim, SHORT, &[(1, 0, 1_000), (1, 2, 0), (2, 0, 0)]);
    let (mark, from) = (sim.trace().len(), sim.now());
    let before = sim.link_counts(ids[0], Direction::Forward).expect("lien");
    write(&mut sim, 1, 1, 32);
    // La trame vers 0 a commencé, sa répétition pas encore.
    sim.run_until(from).expect("première émission");
    sim.disconnect_link(ids[0]).expect("coupure");
    let after = sim.link_counts(ids[0], Direction::Forward).expect("lien");
    assert_eq!(after.discarded.frames - before.discarded.frames, 1);
    assert_eq!(after.in_flight().frames, 0);
    sim.run_until_idle().expect("exécution");
    let cut = sim.link_of(ids[0], 0).expect("lien");
    assert!(!sim.trace()[mark..].iter().any(|entry| {
        matches!(entry, TraceEntry::Delivered { node: 0, link, .. } if *link == cut)
    }));
    assert_eq!(
        sim.link_counts(ids[0], Direction::Forward).expect("lien"),
        after
    );
}

#[test]
fn a_node_at_its_quota_stops_emitting_until_the_rolling_hour_allows_it() {
    let long = Lora::new(LoraPreset::LongFast);
    let mut sim = Simulation::from_setup(setup(2)).expect("simulation");
    let (channel, _) = radio(&mut sim, long, &[(1, 0, 0)]);
    let from = sim.now();
    let mark = sim.trace().len();
    for number in 0..250 {
        write(&mut sim, 1, number, 100);
        let next = UnixMillis(from.0 + u64::from(number + 1) * 2_000);
        sim.run_until(next).expect("exécution");
    }
    let sent = |sim: &Simulation, since: u64, until: u64| -> u64 {
        sim.trace()[mark..]
            .iter()
            .filter_map(|entry| match entry {
                TraceEntry::Sent {
                    at, node: 1, len, ..
                } if (since..until).contains(&(at.0 - from.0)) => Some(long.airtime(*len).0),
                _ => None,
            })
            .sum()
    };
    sim.run_until(UnixMillis(from.0 + 3_000_000))
        .expect("exécution");
    let held = sent(&sim, 0, 3_000_000);
    assert!(held <= QUOTA_PER_HOUR.0, "{held}");
    assert!(
        held > QUOTA_PER_HOUR.0 - 3_000_000,
        "quota atteint : {held}"
    );
    assert_eq!(sent(&sim, 500_000, 3_000_000), 0, "plus rien au quota");
    sim.run_until(UnixMillis(from.0 + 4_000_000))
        .expect("exécution");
    assert!(sent(&sim, 3_600_000, 4_000_000) > 0, "l'heure a glissé");
    let usage = sim.radio_usage(1);
    assert_eq!(usage[0].0, channel);
    assert!(usage[0].1.peak_hour <= QUOTA_PER_HOUR);
    assert!(usage[0].1.total > QUOTA_PER_HOUR);
    assert!(usage[0].1.peak_hour > Micros(0));
}

#[test]
fn a_node_without_radio_has_no_radio_usage() {
    let mut sim = Simulation::from_setup(setup(2)).expect("simulation");
    sim.add_channel();
    sim.connect(0, 1, params(0)).expect("lien");
    assert_eq!(sim.radio_usage(0), []);
    assert_eq!(sim.radio_usage(9), []);
}

/// Deux nœuds sur le canal `radio`, réglé par `channel`, `a` écrivant une opération de 32 o.
fn scenario(channel: &str, forward: &str) -> String {
    format!(
        r#"
format_version = 1
name = "radio"
seeds = [1]
duration_ms = 60_000
administrators = 1

[[channels]]
name = "radio"
{channel}

[[nodes]]
name = "admin"

[[nodes]]
name = "a"

[[links]]
name = "admin-a"
a = "admin"
b = "a"
latency_ms = 5
channel = "radio"
forward = {{ {forward} }}

[[events]]
kind = "write"
at_ms = 1_000
node = "a"
entity = "/t1/c42/obs/track/o1"
priority = "routine"
payload_o = 32
"#
    )
}

fn refused(text: &str) -> String {
    Scenario::parse(text).expect_err("refusé").to_string()
}

/// Temps d'antenne total des deux nœuds et plus grand débit de trame émis.
fn run_radio(channel: &str) -> (u64, u64) {
    let run = Scenario::parse(&scenario(channel, ""))
        .expect("valide")
        .run(1)
        .expect("exécutable");
    assert!(run.outcome.converged());
    let usage: Vec<_> = (0..2)
        .map(|node| run.simulation.radio_usage(node)[0].1)
        .collect();
    (
        usage.iter().map(|held| held.total.0).sum(),
        usage.iter().map(|held| held.packets).sum(),
    )
}

#[test]
fn a_scenario_declares_the_preset_of_a_channel() {
    let (short, packets) = run_radio("preset = \"short_fast\"");
    let (long, _) = run_radio("preset = \"long_fast\"");
    assert!(packets > 0);
    assert!(long > 5 * short, "{long} µs contre {short} µs");
    let (sealed, sealed_packets) = run_radio("preset = \"short_fast\"\nencryption_o = 29");
    assert!(
        sealed * packets > short * sealed_packets,
        "le surcoût allonge les paquets"
    );
}

#[test]
fn a_scenario_sets_the_hop_limit_of_a_channel_3_by_default() {
    let parse =
        |hops: &str| Scenario::parse(&scenario(&format!("preset = \"short_fast\"\n{hops}"), ""));
    assert!(parse("").is_ok());
    assert!(parse("hop_limit = 0").is_ok());
    assert!(parse("hop_limit = 7").is_ok());
    assert_eq!(
        parse("hop_limit = 8").expect_err("refusé").to_string(),
        "channels[0].hop_limit : 8 sauts, au plus 7 permis"
    );
}

#[test]
fn a_scenario_refuses_a_radio_channel_it_cannot_simulate() {
    let short = "preset = \"short_fast\"";
    assert!(matches!(
        Scenario::parse(&scenario("preset = \"medium_fast\"", "")),
        Err(ScenarioError::Syntax(_))
    ));
    assert_eq!(
        refused(&scenario(short, "rate_bps = 9600")),
        "links[0].forward.rate_bps : le débit d'un lien radio est celui de son préréglage"
    );
    assert_eq!(
        refused(&scenario(
            short,
            "cross_traffic = { bytes_o = 1, period_ms = 1000 }"
        )),
        "links[0].forward.cross_traffic : la charge concurrente n'est pas simulée sur un canal \
         partagé"
    );
    // Sous 200 o de budget, un lien ne s'ouvre pas : 233 moins 33.
    assert!(Scenario::parse(&scenario(&format!("{short}\nencryption_o = 33"), "")).is_ok());
    assert_eq!(
        refused(&scenario(&format!("{short}\nencryption_o = 34"), "")),
        "channels[0].encryption_o : 34 dépasse la limite de 33"
    );
    let twice = scenario(
        &format!("{short}\n[[channels]]\nname = \"radio\"\n{short}"),
        "",
    );
    assert_eq!(
        refused(&twice),
        "channels[1].name : le nom `radio` est déjà pris"
    );
}

#[test]
fn a_radio_link_keeps_its_radio_across_a_cut() {
    let mut sim = Simulation::from_setup(setup(2)).expect("simulation");
    let (_, ids) = radio(&mut sim, SHORT, &[(0, 1, 0)]);
    sim.disconnect_link(ids[0]).expect("coupure");
    sim.reconnect_link(ids[0], params(0))
        .expect("rétablissement");
    sim.run_until_idle().expect("trames de LinkUp");
    let (mark, from) = (sim.trace().len(), sim.now());
    write(&mut sim, 1, 1, 32);
    sim.run_until_idle().expect("exécution");
    let (at, len) = deliveries(&sim, mark, from, 0)[0];
    assert_eq!(at, SHORT.airtime(len).0.div_ceil(1_000) + LATENCY);
}

/// Toutes les graines du fichier : accord, quota tenu par chaque nœud, au moins une répétition.
fn shipped(text: &str, preset: LoraPreset) {
    let scenario = Scenario::parse(text).expect("valide");
    for &seed in scenario.seeds() {
        let run = scenario.run(seed).expect("exécutable");
        assert!(run.outcome.converged(), "graine {seed}");
        let mut repetitions = 0;
        for node in 0..scenario.node_count() {
            let usage = run.simulation.radio_usage(node)[0].1;
            assert!(
                usage.peak_hour < QUOTA_PER_HOUR,
                "graine {seed}, nœud {node}"
            );
            repetitions += usage.repetitions;
        }
        assert!(repetitions > 0, "graine {seed}");
        let longest = run
            .simulation
            .trace()
            .iter()
            .filter_map(|entry| match entry {
                TraceEntry::Sent { len, .. } => Some(*len),
                _ => None,
            })
            .max()
            .expect("trames");
        assert!(longest <= Lora::new(preset).frame_budget());
    }
}

#[test]
fn the_shipped_short_fast_scenario_converges_within_quota() {
    shipped(
        include_str!("../scenarios/meshtastic-shortfast.toml"),
        LoraPreset::ShortFast,
    );
}

#[test]
fn the_shipped_long_fast_scenario_converges_within_quota() {
    shipped(
        include_str!("../scenarios/meshtastic-longfast.toml"),
        LoraPreset::LongFast,
    );
}

#[test]
fn a_scenario_s_hop_limit_bounds_its_repetitions_and_is_3_when_omitted() {
    let text = include_str!("../scenarios/meshtastic-shortfast.toml");
    assert!(text.contains("hop_limit = 3\n"));
    let run = |text: String| {
        Scenario::parse(&text)
            .expect("valide")
            .run(1)
            .expect("exécutable")
    };
    let repetitions = |run: &mx_sim::scenario::Run| -> u64 {
        (0..4)
            .map(|node| run.simulation.radio_usage(node)[0].1.repetitions)
            .sum()
    };
    let three = run(text.to_owned());
    let omitted = run(text.replace("hop_limit = 3\n", ""));
    assert_eq!(three.outcome, omitted.outcome);
    assert_eq!(three.simulation.trace(), omitted.simulation.trace());
    assert!(repetitions(&three) > 0);
    assert_eq!(
        repetitions(&run(text.replace("hop_limit = 3\n", "hop_limit = 0\n"))),
        0
    );
}

#[test]
fn a_radio_channel_refuses_a_link_with_a_rate() {
    let mut sim = Simulation::from_setup(setup(2)).expect("simulation");
    let channel = sim.add_radio_channel(SHORT, HopLimit::default());
    let rated = LinkProfile::default().rate_bps(std::num::NonZeroU64::new(1).expect("non nul"));
    assert_eq!(
        sim.connect_on_channel(channel, 0, 1, params(0), rated, LinkProfile::default()),
        Err(SimError::Channel(ChannelError::RateOnRadio))
    );
}

#[test]
fn a_direct_copy_reaching_a_sleeping_addressee_is_not_given_again() {
    let clock = NodeClock::identity()
        .with_sleep(UnixMillis(START.0 + 60_000), UnixMillis(START.0 + 120_000))
        .expect("veille");
    let mut sim = Simulation::from_setup(setup(3).with_node_clock(0, clock)).expect("simulation");
    let (_, ids) = radio(&mut sim, SHORT, &[(1, 0, 0), (1, 2, 0), (2, 0, 0)]);
    sim.run_until(UnixMillis(START.0 + 60_000)).expect("avance");
    let mark = sim.trace().len();
    let before = sim.link_counts(ids[0], Direction::Forward).expect("lien");
    write(&mut sim, 1, 1, 32);
    sim.run_until(UnixMillis(START.0 + 70_000))
        .expect("exécution");
    assert!(repetitions(&sim, mark).contains(&2));
    let after = sim.link_counts(ids[0], Direction::Forward).expect("lien");
    let emitted = after.emitted.frames - before.emitted.frames;
    assert!(emitted > 0);
    assert_eq!(
        after.lost_asleep.frames - before.lost_asleep.frames,
        emitted
    );
    assert_eq!(after.delivered, before.delivered);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn every_frame_on_a_radio_channel_ends_in_one_count(
        seed in 0u64..1_000_000,
        losses in (0u16..=1_000, 0u16..=1_000, 0u16..=1_000),
        steps in proptest::collection::vec((0u8..4, 0usize..3, 1u64..150), 1..30),
    ) {
        let setup = SimulationSetup::new(seed, 3, 1)
            .with_fail_closed(false)
            .with_engine_config(config());
        let mut sim = Simulation::from_setup(setup).expect("simulation");
        let pairs = [(1, 0, losses.0), (1, 2, losses.1), (2, 0, losses.2)];
        let (_, ids) = radio(&mut sim, SHORT, &pairs);
        let mut number = 0;
        for (step, which, wait) in steps {
            match step {
                0 | 1 => {
                    number += 1;
                    write(&mut sim, which, number, 32);
                }
                2 => {
                    let _ = sim.disconnect_link(ids[which]);
                }
                _ => {
                    let _ = sim.reconnect_link(ids[which], params(pairs[which].2));
                }
            }
            sim.run_until(UnixMillis(sim.now().0 + wait)).expect("exécution");
        }
        sim.run_until_idle().expect("tout se règle");
        for &id in &ids {
            for direction in [Direction::Forward, Direction::Backward] {
                let counts = sim.link_counts(id, direction).expect("lien");
                prop_assert_eq!(counts.in_flight().frames, 0);
                let settled = [
                    counts.delivered,
                    counts.lost,
                    counts.dropped,
                    counts.lost_asleep,
                    counts.discarded,
                    counts.refused_cut,
                ];
                prop_assert_eq!(
                    settled.iter().map(|flow| flow.frames).sum::<u64>(),
                    counts.emitted.frames
                );
                prop_assert_eq!(
                    settled.iter().map(|flow| flow.bytes).sum::<u64>(),
                    counts.emitted.bytes
                );
            }
        }
    }
}
