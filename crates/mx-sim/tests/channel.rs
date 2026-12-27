//! Liens placés sur un même canal radio : une seule émission à la fois, tourniquet par nœud.

use std::num::{NonZeroU64, NonZeroUsize};

use mx_core::{EntityName, Millis, Priority, UnixMillis};
use mx_engine::EngineConfig;
use mx_ports::LocalWrite;
use mx_sim::scenario::{Scenario, ScenarioError};
use mx_sim::{Direction, SimError, SimLinkId, Simulation, TraceEntry, START};
use mx_transport_sim::{ChannelError, LinkParams, LinkProfile, Permille};

const LATENCY: u64 = 5;

fn params(loss: u16) -> LinkParams {
    LinkParams {
        latency: Millis(LATENCY),
        loss: Permille::try_from(loss).expect("au plus 1000"),
    }
}

/// 8 000 bit/s : un octet par milliseconde.
fn radio() -> LinkProfile {
    LinkProfile::default().rate_bps(NonZeroU64::new(8_000).expect("non nul"))
}

fn obs(payload: u8) -> LocalWrite {
    LocalWrite {
        entity: format!("/t1/c42/obs/track/7f{payload:02x}")
            .parse::<EntityName>()
            .expect("nom"),
        priority: Priority::Routine,
        payload: vec![payload; 32],
    }
}

/// Écriture suivie du `Tick` qui l'émet.
fn write(sim: &mut Simulation, node: usize, payload: u8) {
    sim.write(node, obs(payload)).expect("écriture");
    sim.tick(node).expect("tick");
}

fn sim(nodes: usize) -> Simulation {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    config.link_credit_frames = NonZeroUsize::new(1);
    Simulation::with_config(1, nodes, config).expect("simulation")
}

/// Lien `a`-`b`, sur le canal partagé s'il y en a un.
fn connect(sim: &mut Simulation, shared: bool, pairs: &[(usize, usize)]) -> Vec<SimLinkId> {
    let channel = sim.add_channel();
    let ids = pairs
        .iter()
        .map(|&(a, b)| {
            if shared {
                sim.connect_on_channel(channel, a, b, params(0), radio(), radio())
            } else {
                sim.connect_with_profiles(a, b, params(0), radio(), radio())
            }
            .expect("lien")
        })
        .collect();
    sim.run_until_idle().expect("trames de LinkUp");
    ids
}

/// (instant depuis `from`, nœud, taille).
type Starts = Vec<(u64, usize, u64)>;
/// (instant depuis `from`, nœud).
type Arrivals = Vec<(u64, usize)>;

/// Trames dont l'émission commence après `mark`.
fn starts(sim: &Simulation, mark: usize, from: UnixMillis) -> Starts {
    sim.trace()[mark..]
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Sent { at, node, len, .. } | TraceEntry::Lost { at, node, len, .. } => {
                Some((at.0 - from.0, *node, u64::try_from(*len).expect("petit")))
            }
            _ => None,
        })
        .collect()
}

fn delivered(sim: &Simulation, mark: usize, from: UnixMillis) -> Arrivals {
    sim.trace()[mark..]
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Delivered { at, node, .. } => Some((at.0 - from.0, *node)),
            _ => None,
        })
        .collect()
}

fn both_write(shared: bool) -> (Starts, Arrivals) {
    let mut sim = sim(2);
    connect(&mut sim, shared, &[(0, 1)]);
    let (mark, from) = (sim.trace().len(), sim.now());
    write(&mut sim, 0, 1);
    write(&mut sim, 1, 2);
    sim.run_until_idle().expect("exécution");
    (starts(&sim, mark, from), delivered(&sim, mark, from))
}

#[test]
fn two_nodes_emitting_together_share_a_channel_and_keep_their_own_rate_on_separate_links() {
    let (sent, arrived) = both_write(false);
    let len = sent[0].2;
    assert_eq!(sent, [(0, 0, len), (0, 1, len)]);
    assert_eq!(arrived, [(len + LATENCY, 1), (len + LATENCY, 0)]);

    let (sent, arrived) = both_write(true);
    let first = sent[0].1;
    let second = 1 - first;
    assert_eq!(sent, [(0, first, len), (len, second, len)]);
    assert_eq!(
        arrived,
        [(len + LATENCY, second), (2 * len + LATENCY, first)]
    );
}

#[test]
fn a_frame_on_air_delays_the_other_node_and_link_ready_comes_at_the_real_end() {
    let mut sim = sim(2);
    connect(&mut sim, true, &[(0, 1)]);
    let (mark, from) = (sim.trace().len(), sim.now());
    write(&mut sim, 1, 9);
    sim.run_until(from).expect("le nœud 1 commence");
    sim.run_until(UnixMillis(from.0 + 1)).expect("avance");
    write(&mut sim, 0, 1);
    write(&mut sim, 0, 2);
    sim.run_until_idle().expect("exécution");
    let sent = starts(&sim, mark, from);
    let len = sent[0].2;
    // Crédit d'une trame : la seconde du nœud 0 ne part qu'au `LinkReady` de la première.
    assert_eq!(sent, [(0, 1, len), (len, 0, len), (2 * len, 0, len)]);
}

#[test]
fn a_node_with_two_links_takes_one_turn_like_a_node_with_one() {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    let mut sim = Simulation::with_config(1, 3, config).expect("simulation");
    connect(&mut sim, true, &[(0, 1), (0, 2)]);
    let (mark, from) = (sim.trace().len(), sim.now());
    for (node, payload) in [(0, 1), (0, 2), (1, 3), (1, 4)] {
        write(&mut sim, node, payload);
    }
    sim.run_until_idle().expect("exécution");
    let nodes: Vec<usize> = starts(&sim, mark, from)
        .iter()
        .take(4)
        .map(|(_, node, _)| *node)
        .collect();
    assert!(nodes.windows(2).all(|pair| pair[0] != pair[1]), "{nodes:?}");
}

#[test]
fn a_frame_lost_on_the_channel_is_counted_and_traced_at_its_start() {
    let mut sim = sim(2);
    let channel = sim.add_channel();
    let id = sim
        .connect_on_channel(channel, 0, 1, params(1_000), radio(), radio())
        .expect("lien");
    sim.run_until_idle().expect("trames de LinkUp");
    let (mark, from) = (sim.trace().len(), sim.now());
    write(&mut sim, 0, 1);
    write(&mut sim, 1, 2);
    sim.run_until_idle().expect("exécution");
    let sent = starts(&sim, mark, from);
    assert_eq!(sent[1].0, sent[0].2, "{sent:?}");
    assert!(sim.trace()[mark..]
        .iter()
        .all(|entry| !matches!(entry, TraceEntry::Sent { .. })));
    let counts = sim.link_counts(id, Direction::Forward).expect("lien");
    assert!(counts.emitted.frames >= 2);
    assert_eq!(counts.lost, counts.emitted);
    assert_eq!(counts.queued.frames, 0);
    assert_eq!(counts.in_flight().bytes, 0);
}

#[test]
fn cutting_a_link_discards_its_frames_and_the_one_on_air_keeps_the_channel_busy() {
    let mut sim = sim(3);
    let ids = connect(&mut sim, true, &[(0, 1), (2, 1)]);
    let before = sim.link_counts(ids[0], Direction::Forward).expect("lien");
    let (mark, from) = (sim.trace().len(), sim.now());
    write(&mut sim, 0, 1);
    sim.run_until(from).expect("le nœud 0 commence");
    sim.run_until(UnixMillis(from.0 + 1)).expect("avance");
    write(&mut sim, 2, 2);
    let len = starts(&sim, mark, from)[0].2;
    sim.disconnect_link(ids[0])
        .expect("coupure de la trame à l'antenne");
    sim.run_until_idle().expect("exécution");
    let after = sim.link_counts(ids[0], Direction::Forward).expect("lien");
    assert_eq!(after.discarded.frames - before.discarded.frames, 1);
    assert_eq!(after.delivered, before.delivered);
    assert!(starts(&sim, mark, from).contains(&(len, 2, len)));
}

#[test]
fn cutting_a_link_discards_its_waiting_frames_which_never_take_the_channel() {
    let mut sim = sim(3);
    let ids = connect(&mut sim, true, &[(0, 1), (2, 1)]);
    let before = sim.link_counts(ids[1], Direction::Forward).expect("lien");
    let (mark, from) = (sim.trace().len(), sim.now());
    write(&mut sim, 0, 1);
    sim.run_until(from).expect("le nœud 0 commence");
    write(&mut sim, 2, 2);
    sim.run_until(UnixMillis(from.0 + 1)).expect("avance");
    sim.disconnect_link(ids[1])
        .expect("coupure de la trame en attente");
    sim.run_until_idle().expect("exécution");
    let after = sim.link_counts(ids[1], Direction::Forward).expect("lien");
    assert_eq!(after.discarded.frames - before.discarded.frames, 1);
    assert!(starts(&sim, mark, from)
        .iter()
        .all(|(_, node, _)| *node != 2));
}

#[test]
fn a_reconnected_link_stays_on_its_channel() {
    let mut sim = sim(2);
    let ids = connect(&mut sim, true, &[(0, 1)]);
    sim.disconnect_link(ids[0]).expect("coupure");
    assert_eq!(
        sim.reconnect_link(ids[0], params(0)),
        Err(SimError::Channel(ChannelError::NoRate))
    );
    sim.reconnect_link_with_profiles(ids[0], params(0), radio(), radio())
        .expect("rétablissement");
    sim.run_until_idle().expect("trames de LinkUp");
    let (mark, from) = (sim.trace().len(), sim.now());
    write(&mut sim, 0, 1);
    write(&mut sim, 1, 2);
    sim.run_until_idle().expect("exécution");
    let sent = starts(&sim, mark, from);
    assert_eq!(sent[1].0, sent[0].2, "{sent:?}");
}

#[test]
fn a_channel_refuses_a_link_without_rate_in_either_direction_and_an_unknown_channel() {
    let mut sim = sim(2);
    let channel = sim.add_channel();
    for (forward, backward) in [
        (LinkProfile::default(), radio()),
        (radio(), LinkProfile::default()),
    ] {
        assert_eq!(
            sim.connect_on_channel(channel, 0, 1, params(0), forward, backward),
            Err(SimError::Channel(ChannelError::NoRate))
        );
    }
    let mut empty = self::sim(2);
    assert_eq!(
        empty.connect_on_channel(channel, 0, 1, params(0), radio(), radio()),
        Err(SimError::UnknownChannel(channel))
    );
}

const PAIR: &str = r#"
format_version = 1
name = "canal"
seeds = [1]
duration_ms = 60_000

[engine]
reconcile = false

[[nodes]]
name = "admin"

[[nodes]]
name = "b"

[[nodes]]
name = "c"

[[links]]
name = "bc"
a = "b"
b = "c"
latency_ms = 5
channel = "radio"
forward = { rate_bps = 8_000 }
backward = { rate_bps = 8_000 }

[[events]]
kind = "write"
at_ms = 10_000
node = "b"
entity = "/t1/c42/obs/track/o1"
priority = "routine"
payload_o = 24

[[events]]
kind = "write"
at_ms = 10_000
node = "c"
entity = "/t1/c42/obs/track/o2"
priority = "routine"
payload_o = 24
"#;

fn arrivals_after_writes(text: &str) -> Vec<u64> {
    let run = Scenario::parse(text)
        .expect("lu")
        .run(1)
        .expect("exécution");
    run.simulation
        .trace()
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Delivered { at, .. } if at.0 >= START.0 + 10_000 => Some(at.0 - START.0),
            _ => None,
        })
        .collect()
}

#[test]
fn a_scenario_places_links_on_a_shared_channel() {
    let separate = arrivals_after_writes(&PAIR.replace("channel = \"radio\"\n", ""));
    assert_eq!(separate[0], separate[1]);
    let shared = arrivals_after_writes(PAIR);
    assert_eq!(shared[0], separate[0]);
    assert!(shared[1] > separate[1], "{shared:?} contre {separate:?}");
}

#[test]
fn a_scenario_refuses_a_link_without_rate_on_a_channel() {
    let text = PAIR.replace("backward = { rate_bps = 8_000 }", "backward = {}");
    let error = Scenario::parse(&text).expect_err("refusé");
    assert!(
        matches!(
            error,
            ScenarioError::Channel {
                source: ChannelError::NoRate,
                ..
            }
        ),
        "{error}"
    );
    assert!(
        error.to_string().starts_with("links[0].backward.rate_bps"),
        "{error}"
    );
}

#[test]
fn a_scenario_refuses_cross_traffic_on_a_channel() {
    let text = PAIR.replace(
        "forward = { rate_bps = 8_000 }",
        "forward = { rate_bps = 8_000, cross_traffic = { bytes_o = 10, period_ms = 100 } }",
    );
    let error = Scenario::parse(&text).expect_err("refusé");
    assert!(
        error
            .to_string()
            .starts_with("links[0].forward.cross_traffic"),
        "{error}"
    );
}

#[test]
fn links_of_different_channel_names_do_not_wait_for_each_other() {
    let second = |channel: &str| {
        let link = format!(
            "[[links]]\nname = \"bc2\"\na = \"b\"\nb = \"c\"\nlatency_ms = 5\n\
             channel = \"{channel}\"\nforward = {{ rate_bps = 8_000 }}\n\
             backward = {{ rate_bps = 8_000 }}\n\n[[events]]"
        );
        arrivals_after_writes(&PAIR.replacen("[[events]]", &link, 1))
    };
    let together = second("radio");
    let apart = second("autre");
    assert!(
        apart.last() < together.last(),
        "{apart:?} contre {together:?}"
    );
}

const S2: &str = include_str!("../scenarios/S2-garde-k2-9k6-burst.toml");
const S2_CHANNEL: &str = include_str!("../scenarios/S2-garde-k2-9k6-burst-canal.toml");

fn directives(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter(|line| !line.starts_with("channel =") && !line.starts_with("name = \"S2-"))
        .collect()
}

#[test]
fn the_shared_variant_of_s2_differs_only_by_its_channel() {
    assert_eq!(directives(S2), directives(S2_CHANNEL));
    assert_eq!(S2_CHANNEL.matches("\nchannel = \"radio\"\n").count(), 4);
}
