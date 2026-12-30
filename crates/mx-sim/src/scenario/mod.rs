//! Scénarios déclaratifs : un fichier TOML décrit les nœuds et leurs horloges, les liens (un ou
//! plusieurs par paire, un profil par sens), la configuration du moteur et des événements datés
//! (coupure, rétablissement, écritures). [`Scenario::parse`] le lit une fois pour toutes en types
//! du dépôt ; [`Scenario::run`] l'exécute pour une graine.
//!
//! Format, version 1. Les unités sont dans les noms de champ : `_ms`, `_bps`, `_o` (octets),
//! `_permille`, `_ppm`. Tous les instants (`at_ms`, `start_ms`, `end_ms`) se comptent depuis le
//! début de la simulation, et `t_converge` a pour résolution `probe_ms`. Un champ inconnu est
//! refusé.
//!
//! ```toml
//! format_version = 1
//! name = "exemple"
//! seeds = [1, 2, 3]          # graines à rejouer, au moins une
//! duration_ms = 1_800_000    # horizon de la simulation
//! probe_ms = 1_000           # pas de la mesure de convergence (défaut 1 000)
//! administrators = 1         # les premiers nœuds portent l'ancre (défaut 1) : ils reçoivent et
//!                            # relaient, mais n'écrivent aucune donnée
//! fail_closed = false        # `true` : politique d'accès du registre (défaut : tout est permis)
//!
//! [engine]                   # tous les champs sont facultatifs
//! reconcile = true
//! sync_period_ms = 30_000
//! sync_period_max_ms = 3_600_000
//! sync_messages_per_tick = 16
//! sync_resend_min_ms = 500   # voir `EngineConfig::sync_resend_min` ; non nulle
//! sync_resend_max_backoff = 4 # voir `EngineConfig::sync_resend_max_backoff` ; non nul
//! frame_budget_o = 200
//! custody_ack_delay_ms = 1_000 # attente d'un accusé de garde, nulle permise (défaut 0)
//!
//! [[channels]]               # facultatif : fait d'un canal une radio LoRa Meshtastic
//! name = "radio"             # nom que les liens citent
//! preset = "short_fast"      # ou "long_fast"
//! hop_limit = 3              # rediffusions au plus, de 0 à 7 (défaut 3)
//! encryption_o = 0           # surcoût de chiffrement par trame, au plus 33 (défaut 0) : le
//!                            # budget de trame de ses liens est de 233 moins ce surcoût, et
//!                            # prime sur `frame_budget_o`
//!
//! [[nodes]]                  # `engine` et `clock` facultatifs, `engine` prime sur le global
//! name = "a"
//! clock = { offset_ms = 0, drift_ppm = 0, jumps = [], sleeps = [] }
//!
//! [[links]]                  # `forward` va de `a` vers `b`, `backward` en sens inverse
//! name = "ab"
//! a = "a"
//! b = "b"
//! latency_ms = 20
//! channel = "radio"          # facultatif : les liens de même nom de canal n'émettent qu'une
//!                            # trame à la fois à eux tous, chaque nœud à son tour ; sans lui,
//!                            # chaque sens a son débit. `rate_bps` exigé des deux sens,
//!                            # `cross_traffic` refusé. Si le canal est déclaré dans
//!                            # `[[channels]]`, temps d'antenne, quota de 10 % par heure
//!                            # glissante et rediffusion sont ceux de
//!                            # `mx_transport_sim::LoraChannel`, et `rate_bps` est refusé
//! loss_permille = 0          # perte de Bernoulli, les deux sens
//! forward = { rate_bps = 1000, queue_o = 4096, windows = [{ start_ms = 0, end_ms = 600_000 }] }
//! # burst = { mean_good_ms, mean_bad_ms, loss_good_permille, loss_bad_permille } remplace
//! # la perte de Bernoulli du sens ; cross_traffic = { bytes_o, period_ms } charge la file.
//!
//! [[events]]
//! kind = "cut"               # ou "restore", "write", "lose", "revoke"
//! at_ms = 60_000
//! link = "ab"
//! ```
//!
//! `kind = "lose"` avec `node` : le nœud disparaît pour toujours. Ses liens actifs sont coupés,
//! et plus aucun événement ne peut le faire écrire ni rétablir un de ses liens.
//!
//! `kind = "revoke"` avec `node` (un administrateur, qui écrit la révocation), `target` (un nœud
//! sans ancre) et `horizon_ms` : les écritures de `target` datées jusqu'à `horizon_ms` compris
//! restent valides.
//!
//! La convergence se juge entre les nœuds ni perdus ni révoqués. Leurs journaux sont comparés sans
//! les opérations d'un nœud révoqué postérieures à son horizon : l'un peut les détenir sans
//! qu'aucun les redonne aux autres.
//!
//! Une écriture (`kind = "write"`) porte `node`, `entity` (nom complet : sa classe, `obs` ou
//! `state`, se lit dans le nom ; `order` est refusée), `priority` (`flash`, `immediate` ou
//! `routine`), `payload_o`, et facultativement `count` et `every_ms` pour la répéter. Une
//! écriture `state` est un `Set` de registre, dont le contenu est `payload_o` octets.

mod error;
mod raw;
mod run;
pub mod trace;

use std::collections::BTreeSet;
use std::num::{NonZeroU32, NonZeroU64, NonZeroUsize};

use mx_core::{DataClass, EntityName, Millis, Priority, UnixMillis};
use mx_custody::{GuardFactor, RetransmitConfig};
use mx_engine::{EngineConfig, FrameBudget};
use mx_transport_sim::{
    ChannelError, CrossTraffic, GilbertElliott, HopLimit, LinkParams, LinkProfile, Lora,
    LoraPreset, Permille, ProfileError, Window,
};

use crate::clock::NodeClock;
use crate::preload::Plan;
use crate::{ReconcilerKind, START};
pub use error::{FieldPath, Label, RunError, ScenarioError};
use raw::{
    RawChannel, RawClock, RawCustody, RawDirection, RawEngine, RawEvent, RawLink, RawPreset,
    RawPriority, RawScenario, RawSpan,
};
pub use run::{AtConvergence, NodeOutcome, Outcome, Run};

const FORMAT_VERSION: u32 = 1;

/// Charge utile la plus grande qu'une écriture accepte : au-delà, la trame dépasse tout budget
/// que le moteur sait émettre. Elle doit en outre tenir dans `frame_budget_o` (104 octets de
/// moins avec le budget par défaut) : seul `run` le juge.
const MAX_PAYLOAD_O: usize = 236;
/// Écritures d'un scénario, répétitions comprises.
const MAX_WRITES: u64 = 100_000;
/// Sondes de convergence : laisse passer 24 h à 1 s.
const MAX_PROBES: u64 = 100_000;
const MAX_CROSS_BYTES_O: usize = 1_000_000;
/// Plus petit budget de trame d'un lien.
const MIN_FRAME_BUDGET_O: usize = 200;
/// Trames de charge concurrente injectées sur la durée, par sens de lien.
const MAX_CROSS_FRAMES: u64 = 100_000;

/// Scénario lu et validé.
#[derive(Debug, Clone)]
pub struct Scenario {
    name: Label,
    seeds: Vec<u64>,
    duration: Millis,
    probe: Millis,
    administrators: usize,
    fail_closed: bool,
    engine: EngineSettings,
    custody: Option<CustodySpec>,
    radios: Vec<RadioSpec>,
    nodes: Vec<NodeSpec>,
    links: Vec<LinkSpec>,
    events: Vec<Event>,
    reconciler: ReconcilerKind,
    preload: Option<Plan>,
    tail: Option<Millis>,
}

#[derive(Debug, Clone, Copy, Default)]
struct EngineSettings {
    reconcile: Option<bool>,
    sync_period: Option<Millis>,
    sync_period_max: Option<Millis>,
    sync_messages_per_tick: Option<NonZeroUsize>,
    sync_resend_min: Option<Millis>,
    sync_resend_max_backoff: Option<NonZeroU32>,
    frame_budget: Option<FrameBudget>,
    custody_ack_delay: Option<Millis>,
}

impl EngineSettings {
    fn apply(self, config: &mut EngineConfig) {
        if let Some(reconcile) = self.reconcile {
            config.reconcile = reconcile;
        }
        if let Some(period) = self.sync_period {
            config.sync_period = period;
        }
        if let Some(period) = self.sync_period_max {
            config.sync_period_max = period;
        }
        if let Some(cap) = self.sync_messages_per_tick {
            config.sync_messages_per_tick = cap;
        }
        if let Some(delay) = self.sync_resend_min {
            config.sync_resend_min = delay;
        }
        if let Some(factor) = self.sync_resend_max_backoff {
            config.sync_resend_max_backoff = factor;
        }
        if let Some(budget) = self.frame_budget {
            config.frame_budget = budget;
        }
        if let Some(delay) = self.custody_ack_delay {
            config.custody_ack_delay = delay;
        }
    }
}

#[derive(Debug, Clone)]
struct CustodySpec {
    guardians: Vec<usize>,
    factor: GuardFactor,
    retransmit_after: Millis,
    retransmit_max: Millis,
}

#[derive(Debug, Clone)]
struct RadioSpec {
    name: Label,
    radio: Lora,
    hops: HopLimit,
}

#[derive(Debug, Clone)]
struct NodeSpec {
    name: Label,
    engine: Option<EngineSettings>,
    clock: NodeClock,
}

#[derive(Debug, Clone)]
struct LinkSpec {
    name: Label,
    a: usize,
    b: usize,
    channel: Option<Label>,
    params: LinkParams,
    forward: DirectionSpec,
    backward: DirectionSpec,
}

#[derive(Debug, Clone)]
struct DirectionSpec {
    base: LinkProfile,
    rate_bps: Option<u64>,
    burst: Option<GilbertElliott>,
}

impl DirectionSpec {
    fn profile(&self, burst_seed: u64) -> LinkProfile {
        match self.burst {
            Some(channel) => self.base.clone().burst_loss(channel, burst_seed),
            None => self.base.clone(),
        }
    }
}

#[derive(Debug, Clone)]
enum Event {
    Cut {
        at: Millis,
        link: usize,
    },
    Restore {
        at: Millis,
        link: usize,
    },
    Write {
        at: Millis,
        node: usize,
        entity: EntityName,
        priority: Priority,
        payload_len: usize,
        count: u32,
        every: Millis,
    },
    Lose {
        at: Millis,
        node: usize,
    },
    Revoke {
        at: Millis,
        writer: usize,
        target: usize,
        horizon: Millis,
    },
}

impl Event {
    fn at(&self) -> Millis {
        match self {
            Self::Cut { at, .. }
            | Self::Restore { at, .. }
            | Self::Write { at, .. }
            | Self::Lose { at, .. }
            | Self::Revoke { at, .. } => *at,
        }
    }
}

fn global(at: Millis) -> UnixMillis {
    UnixMillis(START.0.saturating_add(at.0))
}

fn nonzero(value: u64, field: FieldPath) -> Result<Millis, ScenarioError> {
    if value == 0 {
        return Err(ScenarioError::Zero { field });
    }
    Ok(Millis(value))
}

fn permille(value: u16, field: FieldPath) -> Result<Permille, ScenarioError> {
    Permille::try_from(value).map_err(|source| ScenarioError::Permille { field, source })
}

fn span(raw: &RawSpan, field: FieldPath) -> Result<Window, ScenarioError> {
    Window::new(Millis(raw.start_ms), Millis(raw.end_ms))
        .map_err(|source| ScenarioError::Profile { field, source })
}

fn engine_settings(raw: &RawEngine, section: FieldPath) -> Result<EngineSettings, ScenarioError> {
    let period = |value: Option<u64>, field: &'static str| {
        value
            .map(|ms| nonzero(ms, section.named(field)))
            .transpose()
    };
    let sync_messages_per_tick = raw
        .sync_messages_per_tick
        .map(|cap| {
            NonZeroUsize::new(cap).ok_or(ScenarioError::Zero {
                field: section.named("sync_messages_per_tick"),
            })
        })
        .transpose()?;
    let sync_resend_max_backoff = raw
        .sync_resend_max_backoff
        .map(|factor| {
            NonZeroU32::new(factor).ok_or(ScenarioError::Zero {
                field: section.named("sync_resend_max_backoff"),
            })
        })
        .transpose()?;
    Ok(EngineSettings {
        reconcile: raw.reconcile,
        sync_resend_min: period(raw.sync_resend_min_ms, "sync_resend_min_ms")?,
        sync_resend_max_backoff,
        sync_period: period(raw.sync_period_ms, "sync_period_ms")?,
        sync_period_max: period(raw.sync_period_max_ms, "sync_period_max_ms")?,
        sync_messages_per_tick,
        frame_budget: raw
            .frame_budget_o
            .map(|budget| {
                if budget == 0 {
                    return Err(ScenarioError::Zero {
                        field: section.named("frame_budget_o"),
                    });
                }
                Ok(FrameBudget(budget))
            })
            .transpose()?,
        custody_ack_delay: raw.custody_ack_delay_ms.map(Millis),
    })
}

/// Contrôle la configuration effective : `base` surchargée par `own`. Le champ nommé est celui
/// que `own` règle, sinon celui du global.
fn check_periods(
    base: &EngineSettings,
    section: FieldPath,
    own: Option<EngineSettings>,
) -> Result<(), ScenarioError> {
    let mut config = EngineConfig::default();
    base.apply(&mut config);
    if let Some(own) = own {
        own.apply(&mut config);
    }
    if config.sync_period_max.0 >= config.sync_period.0 {
        return Ok(());
    }
    let settings = own.unwrap_or(*base);
    let name = if settings.sync_period_max.is_some() {
        "sync_period_max_ms"
    } else {
        "sync_period_ms"
    };
    Err(ScenarioError::PeriodMaxBelowPeriod {
        field: section.named(name),
        max: config.sync_period_max,
        period: config.sync_period,
    })
}

fn clock(raw: &RawClock, index: usize, duration: Millis) -> Result<NodeClock, ScenarioError> {
    let field = |name| FieldPath::item("nodes", index, name).within("clock");
    let mut clock = NodeClock::identity()
        .with_offset(raw.offset_ms)
        .with_drift_ppm(raw.drift_ppm)
        .map_err(|source| ScenarioError::Clock {
            field: field("drift_ppm"),
            source,
        })?;
    for jump in &raw.jumps {
        within(jump.at_ms, duration, field("jumps"))?;
        clock = clock.with_jump(global(Millis(jump.at_ms)), jump.delta_ms);
    }
    for sleep in &raw.sleeps {
        within(sleep.end_ms, duration, field("sleeps"))?;
        clock = clock
            .with_sleep(global(Millis(sleep.start_ms)), global(Millis(sleep.end_ms)))
            .map_err(|source| ScenarioError::Clock {
                field: field("sleeps"),
                source,
            })?;
    }
    Ok(clock)
}

fn within(at_ms: u64, duration: Millis, field: FieldPath) -> Result<Millis, ScenarioError> {
    if at_ms > duration.0 {
        return Err(ScenarioError::AfterEnd {
            field,
            at: Millis(at_ms),
            duration,
        });
    }
    Ok(Millis(at_ms))
}

fn too_large(value: usize, max: usize, field: FieldPath) -> ScenarioError {
    ScenarioError::TooLarge {
        field,
        value: u64::try_from(value).unwrap_or(u64::MAX),
        max: u64::try_from(max).unwrap_or(u64::MAX),
    }
}

fn direction(
    raw: &RawDirection,
    index: usize,
    part: &'static str,
    duration: Millis,
) -> Result<DirectionSpec, ScenarioError> {
    let field = |name| FieldPath::item("links", index, name).within(part);
    let mut base = LinkProfile::default();
    if let Some(rate) = raw.rate_bps {
        let rate = NonZeroU64::new(rate).ok_or(ScenarioError::Zero {
            field: field("rate_bps"),
        })?;
        base = base.rate_bps(rate);
    }
    if let Some(limit) = raw.queue_o {
        base = base.queue_bytes(limit);
    }
    let windows = raw
        .windows
        .iter()
        .map(|window| span(window, field("windows")))
        .collect::<Result<Vec<_>, _>>()?;
    if !windows.is_empty() {
        base = base
            .windows(windows)
            .map_err(|source| ScenarioError::Profile {
                field: field("windows"),
                source,
            })?;
    }
    if let Some(cross) = &raw.cross_traffic {
        let cross_field = field("cross_traffic");
        if cross.bytes_o > MAX_CROSS_BYTES_O {
            return Err(too_large(cross.bytes_o, MAX_CROSS_BYTES_O, cross_field));
        }
        let period = nonzero(cross.period_ms, cross_field)?;
        let frames = duration.0 / period.0;
        if frames > MAX_CROSS_FRAMES {
            return Err(ScenarioError::TooLarge {
                field: cross_field,
                value: frames,
                max: MAX_CROSS_FRAMES,
            });
        }
        let cross = CrossTraffic {
            bytes: cross.bytes_o,
            period: Millis(cross.period_ms),
        };
        base = base.cross_traffic(cross).map_err(|source| match source {
            ProfileError::ZeroPeriod => ScenarioError::Zero {
                field: field("cross_traffic"),
            },
            other => ScenarioError::Profile {
                field: field("cross_traffic"),
                source: other,
            },
        })?;
    }
    let burst = raw
        .burst
        .as_ref()
        .map(|burst| {
            Ok::<_, ScenarioError>(GilbertElliott {
                mean_good: nonzero(burst.mean_good_ms, field("burst"))?,
                mean_bad: nonzero(burst.mean_bad_ms, field("burst"))?,
                loss_good: permille(burst.loss_good_permille, field("burst"))?,
                loss_bad: permille(burst.loss_bad_permille, field("burst"))?,
            })
        })
        .transpose()?;
    Ok(DirectionSpec {
        base,
        rate_bps: raw.rate_bps,
        burst,
    })
}

fn node_index(nodes: &[NodeSpec], name: &str, field: FieldPath) -> Result<usize, ScenarioError> {
    nodes
        .iter()
        .position(|node| node.name.as_str() == name)
        .ok_or_else(|| ScenarioError::UnknownNode {
            field,
            name: Label::new(name),
        })
}

fn custody_spec(raw: &RawCustody, nodes: &[NodeSpec]) -> Result<CustodySpec, ScenarioError> {
    let mut guardians = Vec::with_capacity(raw.guardians.len());
    for (index, name) in raw.guardians.iter().enumerate() {
        let field = FieldPath::element("custody.guardians", index);
        let node = node_index(nodes, name, field)?;
        if guardians.contains(&node) {
            return Err(ScenarioError::Duplicate {
                field,
                name: Label::new(name),
            });
        }
        guardians.push(node);
    }
    let defaults = RetransmitConfig::default();
    let retransmit_after = match raw.retransmit_after_ms {
        Some(ms) => nonzero(ms, FieldPath::section("custody", "retransmit_after_ms"))?,
        None => defaults.after(),
    };
    let retransmit_max = match raw.retransmit_max_ms {
        Some(ms) => nonzero(ms, FieldPath::section("custody", "retransmit_max_ms"))?,
        None => defaults.max_backoff(),
    };
    Ok(CustodySpec {
        guardians,
        factor: GuardFactor::new(raw.k),
        retransmit_after,
        retransmit_max,
    })
}

fn radios(raw: &[RawChannel]) -> Result<Vec<RadioSpec>, ScenarioError> {
    let mut radios: Vec<RadioSpec> = Vec::with_capacity(raw.len());
    for (index, channel) in raw.iter().enumerate() {
        let field = |name| FieldPath::item("channels", index, name);
        let name = Label::new(&channel.name);
        if radios.iter().any(|held| held.name == name) {
            return Err(ScenarioError::Duplicate {
                field: field("name"),
                name,
            });
        }
        let preset = match channel.preset {
            RawPreset::ShortFast => LoraPreset::ShortFast,
            RawPreset::LongFast => LoraPreset::LongFast,
        };
        let lora = Lora::new(preset);
        let max = lora.frame_budget().saturating_sub(MIN_FRAME_BUDGET_O);
        let too_much = || too_large(channel.encryption_o, max, field("encryption_o"));
        if channel.encryption_o > max {
            return Err(too_much());
        }
        let radio = lora.sealed(channel.encryption_o).map_err(|_| too_much())?;
        let hops = channel
            .hop_limit
            .map(HopLimit::try_from)
            .transpose()
            .map_err(|source| ScenarioError::HopLimit {
                field: field("hop_limit"),
                source,
            })?
            .unwrap_or_default();
        radios.push(RadioSpec { name, radio, hops });
    }
    Ok(radios)
}

fn link(
    raw: &RawLink,
    index: usize,
    nodes: &[NodeSpec],
    radios: &[RadioSpec],
    duration: Millis,
) -> Result<LinkSpec, ScenarioError> {
    let field = |name| FieldPath::item("links", index, name);
    let a = node_index(nodes, &raw.a, field("a"))?;
    let b = node_index(nodes, &raw.b, field("b"))?;
    if a == b {
        return Err(ScenarioError::SelfLink { field: field("b") });
    }
    let params = LinkParams {
        latency: within(raw.latency_ms, duration, field("latency_ms"))?,
        loss: permille(raw.loss_permille, field("loss_permille"))?,
    };
    let forward = direction(&raw.forward, index, "forward", duration)?;
    let backward = direction(&raw.backward, index, "backward", duration)?;
    if let Some(channel) = &raw.channel {
        let radio = radios.iter().any(|held| held.name.as_str() == channel);
        for (part, held) in [("forward", &forward), ("backward", &backward)] {
            let admitted = if radio {
                held.base.check_radio()
            } else {
                held.base.check_shared()
            };
            admitted.map_err(|source| ScenarioError::Channel {
                field: field(match source {
                    ChannelError::CrossTraffic => "cross_traffic",
                    _ => "rate_bps",
                })
                .within(part),
                source,
            })?;
        }
    }
    Ok(LinkSpec {
        name: Label::new(&raw.name),
        a,
        b,
        channel: raw.channel.as_deref().map(Label::new),
        params,
        forward,
        backward,
    })
}

fn priority(raw: RawPriority) -> Priority {
    match raw {
        RawPriority::Flash => Priority::Flash,
        RawPriority::Immediate => Priority::Immediate,
        RawPriority::Routine => Priority::Routine,
    }
}

fn link_index(links: &[LinkSpec], name: &str, field: FieldPath) -> Result<usize, ScenarioError> {
    links
        .iter()
        .position(|link| link.name.as_str() == name)
        .ok_or_else(|| ScenarioError::UnknownLink {
            field,
            name: Label::new(name),
        })
}

fn event(
    raw: &RawEvent,
    index: usize,
    duration: Millis,
    nodes: &[NodeSpec],
    links: &[LinkSpec],
    administrators: usize,
    writes: &mut u64,
) -> Result<Event, ScenarioError> {
    let field = |name| FieldPath::item("events", index, name);
    match raw {
        RawEvent::Cut { at_ms, link } => Ok(Event::Cut {
            at: within(*at_ms, duration, field("at_ms"))?,
            link: link_index(links, link, field("link"))?,
        }),
        RawEvent::Restore { at_ms, link } => Ok(Event::Restore {
            at: within(*at_ms, duration, field("at_ms"))?,
            link: link_index(links, link, field("link"))?,
        }),
        RawEvent::Write {
            at_ms,
            node,
            entity,
            priority: raw_priority,
            payload_o,
            count,
            every_ms,
        } => {
            let at = within(*at_ms, duration, field("at_ms"))?;
            let entity: EntityName = entity.parse().map_err(|source| ScenarioError::Entity {
                field: field("entity"),
                source,
            })?;
            if entity.class() == DataClass::Order {
                return Err(ScenarioError::OrderClass {
                    field: field("entity"),
                });
            }
            let writer = node_index(nodes, node, field("node"))?;
            if writer < administrators {
                return Err(ScenarioError::AnchorWrite {
                    field: field("node"),
                    name: Label::new(node),
                });
            }
            if *payload_o > MAX_PAYLOAD_O {
                return Err(too_large(*payload_o, MAX_PAYLOAD_O, field("payload_o")));
            }
            let count = count.unwrap_or(1);
            let every = Millis(every_ms.unwrap_or(0));
            if count == 0 {
                return Err(ScenarioError::Zero {
                    field: field("count"),
                });
            }
            if count > 1 {
                nonzero(every.0, field("every_ms"))?;
            }
            let last = every.0.saturating_mul(u64::from(count - 1));
            within(at.0.saturating_add(last), duration, field("count"))?;
            *writes = writes.saturating_add(u64::from(count));
            if *writes > MAX_WRITES {
                return Err(ScenarioError::TooLarge {
                    field: field("count"),
                    value: *writes,
                    max: MAX_WRITES,
                });
            }
            Ok(Event::Write {
                at,
                node: writer,
                entity,
                priority: priority(*raw_priority),
                payload_len: *payload_o,
                count,
                every,
            })
        }
        RawEvent::Lose { at_ms, node } => Ok(Event::Lose {
            at: within(*at_ms, duration, field("at_ms"))?,
            node: node_index(nodes, node, field("node"))?,
        }),
        RawEvent::Revoke {
            at_ms,
            node,
            target,
            horizon_ms,
        } => {
            let at = within(*at_ms, duration, field("at_ms"))?;
            let writer = node_index(nodes, node, field("node"))?;
            if writer >= administrators {
                return Err(ScenarioError::NotAdministrator {
                    field: field("node"),
                    name: Label::new(node),
                });
            }
            let revoked = node_index(nodes, target, field("target"))?;
            if revoked < administrators {
                return Err(ScenarioError::AnchorTarget {
                    field: field("target"),
                    name: Label::new(target),
                });
            }
            Ok(Event::Revoke {
                at,
                writer,
                target: revoked,
                horizon: within(*horizon_ms, duration, field("horizon_ms"))?,
            })
        }
    }
}

/// Contrôle, dans l'ordre du temps, qu'un lien n'est coupé ou rétabli que dans l'état inverse et
/// qu'un nœud perdu n'agit plus.
fn check_states(
    events: &[(usize, Event)],
    nodes: &[NodeSpec],
    links: &[LinkSpec],
) -> Result<(), ScenarioError> {
    let mut cut = vec![false; links.len()];
    let mut lost = BTreeSet::new();
    for (index, event) in events {
        let field = |name| FieldPath::item("events", *index, name);
        let alive = |node: usize, lost: &BTreeSet<usize>, name| match nodes.get(node) {
            Some(spec) if lost.contains(&node) => Err(ScenarioError::NodeLost {
                field: field(name),
                name: spec.name.clone(),
            }),
            _ => Ok(()),
        };
        let (link, now_cut) = match event {
            Event::Cut { link, .. } => (*link, true),
            Event::Restore { link, .. } => (*link, false),
            Event::Write { node, .. } => {
                alive(*node, &lost, "node")?;
                continue;
            }
            Event::Revoke { writer, .. } => {
                alive(*writer, &lost, "node")?;
                continue;
            }
            Event::Lose { node, .. } => {
                alive(*node, &lost, "node")?;
                lost.insert(*node);
                for (state, spec) in cut.iter_mut().zip(links) {
                    *state |= spec.a == *node || spec.b == *node;
                }
                continue;
            }
        };
        let (Some(state), Some(spec)) = (cut.get_mut(link), links.get(link)) else {
            continue;
        };
        if !now_cut {
            alive(spec.a, &lost, "link")?;
            alive(spec.b, &lost, "link")?;
        }
        if *state == now_cut {
            let label = spec.name.clone();
            let field = field("at_ms");
            return Err(if now_cut {
                ScenarioError::AlreadyCut { field, link: label }
            } else {
                ScenarioError::NotCut { field, link: label }
            });
        }
        *state = now_cut;
    }
    Ok(())
}

impl Scenario {
    /// Lit un scénario TOML.
    ///
    /// # Errors
    ///
    /// [`ScenarioError`], qui nomme le champ fautif : TOML illisible ou champ inconnu
    /// ([`ScenarioError::Syntax`]), version autre que 1, liste vide, valeur nulle, valeur au-delà
    /// de sa limite (charge utile, écritures, sondes, charge concurrente, surcoût de chiffrement),
    /// graine ou nom en double, plus de 7 sauts, débit sur un lien radio, plafond de période
    /// inférieur à la période, nœud ou lien inconnu, lien d'un nœud à lui-même, coupure d'un lien
    /// déjà coupé ou rétablissement d'un lien actif, action d'un nœud perdu ou rétablissement
    /// d'un de ses liens, révocation écrite par un nœud sans ancre ou visant un nœud qui la porte,
    /// événement ou horizon hors de la durée, nom d'entité
    /// invalide ou de classe `order`, fenêtre ou charge concurrente invalide, horloge refusée.
    pub fn parse(text: &str) -> Result<Self, ScenarioError> {
        let raw: RawScenario = toml::from_str(text)?;
        if raw.format_version != FORMAT_VERSION {
            return Err(ScenarioError::UnsupportedVersion {
                found: raw.format_version,
            });
        }
        if raw.seeds.is_empty() {
            return Err(ScenarioError::Empty {
                field: FieldPath::top("seeds"),
            });
        }
        if raw.nodes.is_empty() {
            return Err(ScenarioError::Empty {
                field: FieldPath::top("nodes"),
            });
        }
        for (index, seed) in raw.seeds.iter().enumerate() {
            if raw.seeds.iter().take(index).any(|held| held == seed) {
                return Err(ScenarioError::Duplicate {
                    field: FieldPath::element("seeds", index),
                    name: Label::new(&seed.to_string()),
                });
            }
        }
        let duration = nonzero(raw.duration_ms, FieldPath::top("duration_ms"))?;
        let probe = nonzero(raw.probe_ms, FieldPath::top("probe_ms"))?;
        let probes = duration.0 / probe.0;
        if probes > MAX_PROBES {
            return Err(ScenarioError::TooLarge {
                field: FieldPath::top("probe_ms"),
                value: probes,
                max: MAX_PROBES,
            });
        }
        if raw.administrators == 0 {
            return Err(ScenarioError::Zero {
                field: FieldPath::top("administrators"),
            });
        }
        if raw.administrators > raw.nodes.len() {
            return Err(ScenarioError::TooManyAdministrators {
                requested: raw.administrators,
                nodes: raw.nodes.len(),
            });
        }
        let engine = engine_settings(&raw.engine, FieldPath::section("engine", ""))?;
        let mut nodes: Vec<NodeSpec> = Vec::with_capacity(raw.nodes.len());
        for (index, node) in raw.nodes.iter().enumerate() {
            let field = FieldPath::item("nodes", index, "name");
            if nodes.iter().any(|held| held.name.as_str() == node.name) {
                return Err(ScenarioError::Duplicate {
                    field,
                    name: Label::new(&node.name),
                });
            }
            nodes.push(NodeSpec {
                name: Label::new(&node.name),
                engine: node
                    .engine
                    .as_ref()
                    .map(|raw| {
                        engine_settings(raw, FieldPath::item("nodes", index, "").within("engine"))
                    })
                    .transpose()?,
                clock: clock(&node.clock, index, duration)?,
            });
        }
        check_periods(&engine, FieldPath::section("engine", ""), None)?;
        for (index, node) in nodes.iter().enumerate() {
            if let Some(settings) = node.engine {
                let section = FieldPath::item("nodes", index, "").within("engine");
                check_periods(&engine, section, Some(settings))?;
            }
        }
        let custody = raw
            .custody
            .as_ref()
            .map(|raw| custody_spec(raw, &nodes))
            .transpose()?;
        let radios = radios(&raw.channels)?;
        let mut links: Vec<LinkSpec> = Vec::with_capacity(raw.links.len());
        for (index, raw_link) in raw.links.iter().enumerate() {
            let spec = link(raw_link, index, &nodes, &radios, duration)?;
            if links.iter().any(|held| held.name == spec.name) {
                return Err(ScenarioError::Duplicate {
                    field: FieldPath::item("links", index, "name"),
                    name: spec.name,
                });
            }
            links.push(spec);
        }
        let mut writes = 0;
        let mut indexed = raw
            .events
            .iter()
            .enumerate()
            .map(|(index, raw_event)| {
                Ok((
                    index,
                    event(
                        raw_event,
                        index,
                        duration,
                        &nodes,
                        &links,
                        raw.administrators,
                        &mut writes,
                    )?,
                ))
            })
            .collect::<Result<Vec<_>, ScenarioError>>()?;
        indexed.sort_by_key(|(_, event)| event.at());
        check_states(&indexed, &nodes, &links)?;
        let events = indexed.into_iter().map(|(_, event)| event).collect();
        Ok(Self {
            name: Label::new(&raw.name),
            seeds: raw.seeds,
            duration,
            probe,
            administrators: raw.administrators,
            fail_closed: raw.fail_closed,
            engine,
            custody,
            radios,
            nodes,
            links,
            events,
            reconciler: ReconcilerKind::default(),
            preload: None,
            tail: None,
        })
    }

    /// Fixe pour tous les nœuds le plafond de messages de réconciliation traités entre deux `Tick`,
    /// quel que soit le réglage du fichier, y compris celui d'un nœud.
    #[must_use]
    pub fn with_sync_messages_per_tick(mut self, cap: NonZeroUsize) -> Self {
        self.engine.sync_messages_per_tick = Some(cap);
        for node in &mut self.nodes {
            if let Some(settings) = &mut node.engine {
                settings.sync_messages_per_tick = None;
            }
        }
        self
    }

    /// Réconciliation de tous les nœuds ; sans appel, `Range`, celle du moteur.
    #[must_use]
    pub fn with_reconciler(mut self, reconciler: ReconcilerKind) -> Self {
        self.reconciler = reconciler;
        self
    }

    /// Journaux préchargés avant l'exécution (voir [`crate::preload`]) : les liens ne sont
    /// connectés qu'après l'écriture de la dernière opération préchargée, et les durées du
    /// scénario (événements, `duration_ms`) restent comptées depuis le départ de la simulation.
    /// `t_converge` et les compteurs partent de ce moment.
    #[must_use]
    pub fn with_preload(mut self, plan: Plan) -> Self {
        self.preload = Some(plan);
        self
    }

    /// Arrête l'exécution `tail` après le premier accord au lieu d'aller jusqu'à `duration_ms` :
    /// les compteurs de fin couvrent alors la fin de la convergence et `tail` de
    /// réconciliation périodique. Sans accord, l'exécution va jusqu'à la durée.
    #[must_use]
    pub fn with_tail(mut self, tail: Millis) -> Self {
        self.tail = Some(tail);
        self
    }

    #[must_use]
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    /// Graines que le fichier demande de rejouer.
    #[must_use]
    pub fn seeds(&self) -> &[u64] {
        &self.seeds
    }

    #[must_use]
    pub fn duration(&self) -> Millis {
        self.duration
    }

    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }
}
