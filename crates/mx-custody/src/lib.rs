//! Implémentation du port `CustodyPolicy` : garde des opérations `state` jusqu'à
//! acquittement, réémission à échéance ; `StaticPolicy` compte les accusés de garde des
//! gardiens déclarés et rend l'état « sécurisée ».
#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::unreachable,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::as_conversions
    )
)]

extern crate alloc;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use mx_core::{DataClass, Hlc, Millis, NodeId, OpId, OpMeta, PublicKey};
use mx_ports::CustodyPolicy;

/// Graine de l'aléa de réémission, fournie par l'appelant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RetransmitSeed(pub u64);

/// Réglages de la réémission de garde : attente initiale, plafond de classe et graine de
/// l'aléa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RetransmitConfig {
    /// Attente avant la première réémission d'une opération non sécurisée.
    pub after: Millis,
    /// Plafond de l'attente entre deux réémissions.
    pub max_backoff: Millis,
    /// Graine de l'aléa, combinée à l'identifiant de l'opération.
    pub seed: RetransmitSeed,
}

impl Default for RetransmitConfig {
    fn default() -> Self {
        Self {
            after: Millis(5_000),
            max_backoff: Millis(300_000),
            seed: RetransmitSeed(0),
        }
    }
}

impl RetransmitConfig {
    /// Réglages explicites.
    #[must_use]
    pub const fn new(after: Millis, max_backoff: Millis, seed: RetransmitSeed) -> Self {
        Self {
            after,
            max_backoff,
            seed,
        }
    }
}

/// Facteur de garde `k` : nombre de gardiens distincts de l'auteur requis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuardFactor(u32);

impl GuardFactor {
    /// Facteur par défaut des opérations `state` et `_mx` : 2.
    pub const DEFAULT: Self = Self(2);
    /// Garde désactivée : aucune opération n'est sécurisée.
    pub const NONE: Self = Self(0);

    #[must_use]
    pub const fn new(k: u32) -> Self {
        Self(k)
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Refus d'assemblage d'une politique de garde.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CustodyError {
    #[error("moins de gardiens déclarés ({declared}) que le facteur de garde k ({required})")]
    TooFewGuardians {
        /// Nombre de gardiens déclarés distincts.
        declared: usize,
        /// Nombre requis par le facteur de garde.
        required: usize,
    },
}

#[derive(Debug, Clone)]
struct TrackedOp {
    author: PublicKey,
    acked: BTreeSet<PublicKey>,
    retransmit: Option<Retransmit>,
}

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

fn splitmix64(state: u64) -> u64 {
    let mut mixed = state.wrapping_add(GOLDEN);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    mixed ^ (mixed >> 31)
}

fn initial_stream(seed: RetransmitSeed, op: &OpId) -> u64 {
    let mut state = seed.0 ^ GOLDEN;
    for byte in op.0 {
        state = splitmix64(state ^ u64::from(byte));
    }
    state
}

#[derive(Debug, Clone)]
struct Retransmit {
    initial_stream: u64,
    stream: u64,
    delay: Millis,
    due: Millis,
}

impl Retransmit {
    fn armed(id: &OpId, config: RetransmitConfig, now: Millis) -> Self {
        let initial_stream = initial_stream(config.seed, id);
        let mut retransmit = Self {
            initial_stream,
            stream: initial_stream,
            delay: config.after,
            due: now,
        };
        retransmit.schedule(now);
        retransmit
    }

    fn schedule(&mut self, now: Millis) {
        self.stream = splitmix64(self.stream);
        let span = (self.delay.0 / 2).saturating_add(1);
        let jitter = self.stream.checked_rem(span).unwrap_or(0);
        self.due = Millis(now.0.saturating_add(self.delay.0).saturating_add(jitter));
    }

    fn next(&mut self, config: RetransmitConfig, now: Millis) {
        let cap = config.max_backoff.0.max(config.after.0);
        self.delay = Millis(self.delay.0.saturating_mul(2).min(cap));
        self.schedule(now);
    }

    fn rearm(&mut self, config: RetransmitConfig, now: Millis) {
        self.delay = config.after;
        self.stream = self.initial_stream;
        self.schedule(now);
    }
}

/// Politique statique : gardiens déclarés par configuration, facteur `k` fixe.
#[derive(Debug, Clone)]
pub struct StaticPolicy {
    local: PublicKey,
    local_is_guardian: bool,
    guardians: BTreeSet<PublicKey>,
    factor: GuardFactor,
    retransmit: RetransmitConfig,
    ops: BTreeMap<OpId, TrackedOp>,
}

impl StaticPolicy {
    /// Politique sans garde : `k = 0` et aucun gardien.
    #[must_use]
    pub fn unsecured() -> Self {
        Self {
            local: PublicKey([0; 32]),
            local_is_guardian: false,
            guardians: BTreeSet::new(),
            factor: GuardFactor::NONE,
            retransmit: RetransmitConfig::default(),
            ops: BTreeMap::new(),
        }
    }

    /// Politique de facteur par défaut ([`GuardFactor::DEFAULT`]).
    ///
    /// # Errors
    ///
    /// [`CustodyError::TooFewGuardians`] si moins de `k` gardiens sont déclarés.
    pub fn new(
        local: PublicKey,
        guardians: impl IntoIterator<Item = PublicKey>,
    ) -> Result<Self, CustodyError> {
        Self::with_factor(local, guardians, GuardFactor::DEFAULT)
    }

    /// Politique de facteur explicite `k`.
    ///
    /// # Errors
    ///
    /// [`CustodyError::TooFewGuardians`] si moins de `k` gardiens sont déclarés.
    pub fn with_factor(
        local: PublicKey,
        guardians: impl IntoIterator<Item = PublicKey>,
        factor: GuardFactor,
    ) -> Result<Self, CustodyError> {
        Self::with_retransmit(local, guardians, factor, RetransmitConfig::default())
    }

    /// Politique de facteur explicite `k` et de réémission réglée.
    ///
    /// # Errors
    ///
    /// [`CustodyError::TooFewGuardians`] si moins de `k` gardiens sont déclarés.
    pub fn with_retransmit(
        local: PublicKey,
        guardians: impl IntoIterator<Item = PublicKey>,
        factor: GuardFactor,
        retransmit: RetransmitConfig,
    ) -> Result<Self, CustodyError> {
        let mut guardians: BTreeSet<PublicKey> = guardians.into_iter().collect();
        let local_is_guardian = guardians.remove(&local);
        let declared = guardians.len();
        let required = usize::try_from(factor.get()).unwrap_or(usize::MAX);
        if declared < required {
            return Err(CustodyError::TooFewGuardians { declared, required });
        }
        Ok(Self {
            local,
            local_is_guardian,
            guardians,
            factor,
            retransmit,
            ops: BTreeMap::new(),
        })
    }
}

impl CustodyPolicy for StaticPolicy {
    fn take_custody(&mut self, op: &OpMeta, _from: &NodeId, now: Millis) -> bool {
        if op.class != DataClass::State || self.factor.get() == 0 {
            return false;
        }
        let config = self.retransmit;
        let local_author = op.author == self.local;
        let required = usize::try_from(self.factor.get()).unwrap_or(usize::MAX);
        match self.ops.get_mut(&op.id) {
            Some(tracked) => {
                if local_author && tracked.acked.len() < required {
                    tracked.retransmit = Some(Retransmit::armed(&op.id, config, now));
                }
            }
            None => {
                let retransmit = local_author.then(|| Retransmit::armed(&op.id, config, now));
                self.ops.insert(
                    op.id,
                    TrackedOp {
                        author: op.author,
                        acked: BTreeSet::new(),
                        retransmit,
                    },
                );
            }
        }
        op.author == self.local || self.local_is_guardian
    }

    fn on_ack(&mut self, _op: &OpId, _by: &NodeId) {}

    fn is_secured(&self, op: &OpId) -> bool {
        let Some(tracked) = self.ops.get(op) else {
            return false;
        };
        let required = usize::try_from(self.factor.get()).unwrap_or(usize::MAX);
        tracked.acked.len() >= required
    }

    fn on_custody_ack(&mut self, op: &OpId, guardian: &NodeId, _hlc: Hlc) {
        let guardian = PublicKey(guardian.0);
        if !self.guardians.contains(&guardian) {
            return;
        }
        let required = usize::try_from(self.factor.get()).unwrap_or(usize::MAX);
        let Some(tracked) = self.ops.get_mut(op) else {
            return;
        };
        if tracked.author == guardian {
            return;
        }
        tracked.acked.insert(guardian);
        if tracked.acked.len() >= required {
            tracked.retransmit = None;
        }
    }

    fn on_guardian_revoked(&mut self, _guardian: &NodeId, _horizon: Hlc) -> Vec<OpId> {
        Vec::new()
    }

    fn due_for_retransmit(&mut self, now: Millis) -> Vec<OpId> {
        let config = self.retransmit;
        let mut due = Vec::new();
        for (id, tracked) in &mut self.ops {
            let Some(retransmit) = tracked.retransmit.as_mut() else {
                continue;
            };
            if retransmit.due > now {
                continue;
            }
            due.push(*id);
            retransmit.next(config, now);
        }
        due
    }

    fn pending_guardians(&self, op: &OpId) -> Vec<NodeId> {
        let Some(tracked) = self.ops.get(op) else {
            return Vec::new();
        };
        let required = usize::try_from(self.factor.get()).unwrap_or(usize::MAX);
        if tracked.acked.len() >= required {
            return Vec::new();
        }
        self.guardians
            .iter()
            .copied()
            .filter(|guardian| *guardian != tracked.author && !tracked.acked.contains(guardian))
            .map(|guardian| NodeId(guardian.0))
            .collect()
    }

    fn on_link_up(&mut self, peer: &NodeId, now: Millis) {
        let key = PublicKey(peer.0);
        if !self.guardians.contains(&key) {
            return;
        }
        let config = self.retransmit;
        let local = self.local;
        for tracked in self.ops.values_mut() {
            if tracked.author != local || tracked.acked.contains(&key) {
                continue;
            }
            if let Some(retransmit) = tracked.retransmit.as_mut() {
                retransmit.rearm(config, now);
            }
        }
    }
}
