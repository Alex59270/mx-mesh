//! Forme brute du fichier TOML : lue par `serde`, jamais exposée. `Scenario::parse` la convertit
//! en types du dépôt et refuse tout champ inconnu.

use serde::Deserialize;

fn one() -> usize {
    1
}

fn default_probe_ms() -> u64 {
    1_000
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawScenario {
    pub(super) format_version: u32,
    pub(super) name: String,
    pub(super) seeds: Vec<u64>,
    pub(super) duration_ms: u64,
    #[serde(default = "default_probe_ms")]
    pub(super) probe_ms: u64,
    #[serde(default = "one")]
    pub(super) administrators: usize,
    #[serde(default)]
    pub(super) fail_closed: bool,
    #[serde(default)]
    pub(super) engine: RawEngine,
    pub(super) custody: Option<RawCustody>,
    #[serde(default)]
    pub(super) channels: Vec<RawChannel>,
    pub(super) nodes: Vec<RawNode>,
    #[serde(default)]
    pub(super) links: Vec<RawLink>,
    #[serde(default)]
    pub(super) events: Vec<RawEvent>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawEngine {
    pub(super) reconcile: Option<bool>,
    pub(super) sync_period_ms: Option<u64>,
    pub(super) sync_period_max_ms: Option<u64>,
    pub(super) sync_messages_per_tick: Option<usize>,
    pub(super) sync_resend_min_ms: Option<u64>,
    pub(super) sync_resend_max_backoff: Option<u32>,
    pub(super) frame_budget_o: Option<usize>,
    pub(super) custody_ack_delay_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawCustody {
    pub(super) guardians: Vec<String>,
    pub(super) k: u32,
    pub(super) retransmit_after_ms: Option<u64>,
    pub(super) retransmit_max_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawChannel {
    pub(super) name: String,
    pub(super) preset: RawPreset,
    pub(super) hop_limit: Option<u8>,
    #[serde(default)]
    pub(super) encryption_o: usize,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RawPreset {
    ShortFast,
    LongFast,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawNode {
    pub(super) name: String,
    pub(super) engine: Option<RawEngine>,
    #[serde(default)]
    pub(super) clock: RawClock,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawClock {
    #[serde(default)]
    pub(super) offset_ms: i64,
    #[serde(default)]
    pub(super) drift_ppm: i32,
    #[serde(default)]
    pub(super) jumps: Vec<RawJump>,
    #[serde(default)]
    pub(super) sleeps: Vec<RawSpan>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawJump {
    pub(super) at_ms: u64,
    pub(super) delta_ms: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawSpan {
    pub(super) start_ms: u64,
    pub(super) end_ms: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawLink {
    pub(super) name: String,
    pub(super) a: String,
    pub(super) b: String,
    pub(super) latency_ms: u64,
    pub(super) channel: Option<String>,
    #[serde(default)]
    pub(super) loss_permille: u16,
    #[serde(default)]
    pub(super) forward: RawDirection,
    #[serde(default)]
    pub(super) backward: RawDirection,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawDirection {
    pub(super) rate_bps: Option<u64>,
    pub(super) queue_o: Option<usize>,
    pub(super) burst: Option<RawBurst>,
    #[serde(default)]
    pub(super) windows: Vec<RawSpan>,
    pub(super) cross_traffic: Option<RawCross>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawBurst {
    pub(super) mean_good_ms: u64,
    pub(super) mean_bad_ms: u64,
    pub(super) loss_good_permille: u16,
    pub(super) loss_bad_permille: u16,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawCross {
    pub(super) bytes_o: usize,
    pub(super) period_ms: u64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum RawPriority {
    Flash,
    Immediate,
    Routine,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum RawEvent {
    Cut {
        at_ms: u64,
        link: String,
    },
    Restore {
        at_ms: u64,
        link: String,
    },
    Write {
        at_ms: u64,
        node: String,
        entity: String,
        priority: RawPriority,
        payload_o: usize,
        count: Option<u32>,
        every_ms: Option<u64>,
    },
    Lose {
        at_ms: u64,
        node: String,
    },
    Revoke {
        at_ms: u64,
        node: String,
        target: String,
        horizon_ms: u64,
    },
}
