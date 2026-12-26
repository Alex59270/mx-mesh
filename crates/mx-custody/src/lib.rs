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

use alloc::boxed::Box;
use alloc::collections::btree_map::Entry;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use mx_core::{splitmix64, DataClass, Hlc, Millis, NodeId, OpId, OpMeta, PublicKey};
use mx_ports::CustodyPolicy;

/// Graine de l'aléa de réémission, fournie par l'appelant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RetransmitSeed(pub u64);

/// Réglages de la réémission de garde : attente initiale, plafond de classe et graine de
/// l'aléa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RetransmitConfig {
    after: Millis,
    max_backoff: Millis,
    seed: RetransmitSeed,
}

impl Default for RetransmitConfig {
    fn default() -> Self {
        Self::new(Millis(5_000), Millis(300_000), RetransmitSeed(0))
    }
}

impl RetransmitConfig {
    /// Construit des réglages explicites ; un plafond inférieur à l'attente est relevé à
    /// l'attente.
    #[must_use]
    pub fn new(after: Millis, max_backoff: Millis, seed: RetransmitSeed) -> Self {
        let max_backoff = Millis(after.0.max(max_backoff.0));
        Self {
            after,
            max_backoff,
            seed,
        }
    }

    /// Attente avant la première réémission d'une opération non sécurisée.
    #[must_use]
    pub const fn after(self) -> Millis {
        self.after
    }

    /// Plafond de l'attente entre deux réémissions, aléa compris.
    #[must_use]
    pub const fn max_backoff(self) -> Millis {
        self.max_backoff
    }

    /// Graine de l'aléa, combinée à l'identifiant de l'opération.
    #[must_use]
    pub const fn seed(self) -> RetransmitSeed {
        self.seed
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

/// Déclaration d'un gardien : sa clé publique et s'il est en mode feuille. Un gardien déclaré
/// en mode feuille ne compte ni pour `k` ni pour la garde : il ne reçoit pas de réémission et
/// son accusé est ignoré.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guardian {
    key: PublicKey,
    leaf: bool,
}

impl Guardian {
    /// Gardien complet : il garde les opérations qu'il reçoit et compte pour `k`.
    #[must_use]
    pub const fn new(key: PublicKey) -> Self {
        Self { key, leaf: false }
    }

    /// Gardien déclaré en mode feuille : il ne compte pas pour `k`.
    #[must_use]
    pub const fn leaf(key: PublicKey) -> Self {
        Self { key, leaf: true }
    }

    #[must_use]
    pub const fn key(self) -> PublicKey {
        self.key
    }

    #[must_use]
    pub const fn is_leaf(self) -> bool {
        self.leaf
    }
}

impl From<PublicKey> for Guardian {
    fn from(key: PublicKey) -> Self {
        Self::new(key)
    }
}

/// Refus d'assemblage d'une politique de garde.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CustodyError {
    #[error("moins de gardiens déclarés ({declared}) que le facteur de garde k ({required})")]
    TooFewGuardians {
        /// Nombre de gardiens déclarés distincts hors mode feuille.
        declared: usize,
        /// Nombre requis par le facteur de garde.
        required: usize,
    },
}

#[derive(Debug, Clone)]
enum OpState {
    Active {
        author: PublicKey,
        acked: BTreeMap<PublicKey, Hlc>,
        retransmit: Option<Retransmit>,
    },
    Secured {
        author: PublicKey,
        acked: Box<[(PublicKey, Hlc)]>,
    },
}

fn is_revoked_at(horizon: Hlc, hlc: Hlc) -> bool {
    horizon == Hlc::from_raw(0) || hlc > horizon
}

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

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
        retransmit.schedule(config, now);
        retransmit
    }

    fn due_now(id: &OpId, config: RetransmitConfig) -> Self {
        let initial_stream = initial_stream(config.seed, id);
        Self {
            initial_stream,
            stream: initial_stream,
            delay: config.after,
            due: Millis(0),
        }
    }

    fn schedule(&mut self, config: RetransmitConfig, now: Millis) {
        self.stream = splitmix64(self.stream);
        let span = (self.delay.0 / 2).saturating_add(1);
        let jitter = self.stream.checked_rem(span).unwrap_or(0);
        let wait = self
            .delay
            .0
            .saturating_add(jitter)
            .min(config.max_backoff.0);
        self.due = Millis(now.0.saturating_add(wait));
    }

    fn next(&mut self, config: RetransmitConfig, now: Millis) {
        self.delay = Millis(self.delay.0.saturating_mul(2).min(config.max_backoff.0));
        self.schedule(config, now);
    }

    fn rearm(&mut self, config: RetransmitConfig, now: Millis) {
        self.delay = config.after;
        self.stream = self.initial_stream;
        self.schedule(config, now);
    }
}

/// Politique statique : gardiens déclarés par configuration, facteur `k` fixe.
#[derive(Debug, Clone)]
pub struct StaticPolicy {
    local: PublicKey,
    local_is_guardian: bool,
    guardians: BTreeSet<PublicKey>,
    revoked: BTreeMap<PublicKey, Hlc>,
    expired: BTreeSet<PublicKey>,
    factor: GuardFactor,
    retransmit: RetransmitConfig,
    ops: BTreeMap<OpId, OpState>,
    deadlines: BTreeSet<(Millis, OpId)>,
}

impl StaticPolicy {
    /// Politique sans garde : `k = 0` et aucun gardien.
    #[must_use]
    pub fn unsecured() -> Self {
        Self {
            local: PublicKey([0; 32]),
            local_is_guardian: false,
            guardians: BTreeSet::new(),
            revoked: BTreeMap::new(),
            expired: BTreeSet::new(),
            factor: GuardFactor::NONE,
            retransmit: RetransmitConfig::default(),
            ops: BTreeMap::new(),
            deadlines: BTreeSet::new(),
        }
    }

    /// Politique de facteur par défaut ([`GuardFactor::DEFAULT`]).
    ///
    /// # Errors
    ///
    /// [`CustodyError::TooFewGuardians`] si moins de `k` gardiens sont déclarés.
    pub fn new<G: Into<Guardian>>(
        local: PublicKey,
        guardians: impl IntoIterator<Item = G>,
    ) -> Result<Self, CustodyError> {
        Self::with_factor(local, guardians, GuardFactor::DEFAULT)
    }

    /// Politique de facteur explicite `k`.
    ///
    /// # Errors
    ///
    /// [`CustodyError::TooFewGuardians`] si moins de `k` gardiens sont déclarés.
    pub fn with_factor<G: Into<Guardian>>(
        local: PublicKey,
        guardians: impl IntoIterator<Item = G>,
        factor: GuardFactor,
    ) -> Result<Self, CustodyError> {
        Self::with_retransmit(local, guardians, factor, RetransmitConfig::default())
    }

    /// Politique de facteur explicite `k` et de réémission réglée.
    ///
    /// # Errors
    ///
    /// [`CustodyError::TooFewGuardians`] si moins de `k` gardiens sont déclarés.
    pub fn with_retransmit<G: Into<Guardian>>(
        local: PublicKey,
        guardians: impl IntoIterator<Item = G>,
        factor: GuardFactor,
        retransmit: RetransmitConfig,
    ) -> Result<Self, CustodyError> {
        let mut declared_keys: BTreeSet<PublicKey> = BTreeSet::new();
        let mut leaf_keys: BTreeSet<PublicKey> = BTreeSet::new();
        for guardian in guardians {
            let guardian = guardian.into();
            if guardian.is_leaf() {
                leaf_keys.insert(guardian.key());
            } else {
                declared_keys.insert(guardian.key());
            }
        }
        for leaf in &leaf_keys {
            declared_keys.remove(leaf);
        }
        let local_is_guardian = declared_keys.remove(&local);
        let declared = declared_keys.len();
        let required = usize::try_from(factor.get()).unwrap_or(usize::MAX);
        if declared < required {
            return Err(CustodyError::TooFewGuardians { declared, required });
        }
        Ok(Self {
            local,
            local_is_guardian,
            guardians: declared_keys,
            revoked: BTreeMap::new(),
            expired: BTreeSet::new(),
            factor,
            retransmit,
            ops: BTreeMap::new(),
            deadlines: BTreeSet::new(),
        })
    }
}

impl CustodyPolicy for StaticPolicy {
    fn take_custody(&mut self, op: &OpMeta, _from: &NodeId, now: Millis) -> bool {
        if op.class != DataClass::State || self.factor.get() == 0 {
            return false;
        }
        let config = self.retransmit;
        if !self.ops.contains_key(&op.id) {
            let retransmit =
                (op.author == self.local).then(|| Retransmit::armed(&op.id, config, now));
            if let Some(ref retransmit) = retransmit {
                self.deadlines.insert((retransmit.due, op.id));
            }
            self.ops.insert(
                op.id,
                OpState::Active {
                    author: op.author,
                    acked: BTreeMap::new(),
                    retransmit,
                },
            );
        }
        op.author == self.local || self.local_is_guardian
    }

    fn on_ack(&mut self, _op: &OpId, _by: &NodeId) {}

    fn is_secured(&self, op: &OpId) -> bool {
        matches!(self.ops.get(op), Some(OpState::Secured { .. }))
    }

    fn on_custody_ack(&mut self, op: &OpId, guardian: &NodeId, hlc: Hlc) {
        let guardian = PublicKey(guardian.0);
        if !self.guardians.contains(&guardian) {
            return;
        }
        if self
            .revoked
            .get(&guardian)
            .is_some_and(|&horizon| is_revoked_at(horizon, hlc))
        {
            return;
        }
        let required = usize::try_from(self.factor.get()).unwrap_or(usize::MAX);
        let Some(state) = self.ops.get_mut(op) else {
            return;
        };
        match state {
            OpState::Active {
                author,
                acked,
                retransmit,
            } => {
                if *author == guardian {
                    return;
                }
                acked
                    .entry(guardian)
                    .and_modify(|existing| *existing = (*existing).min(hlc))
                    .or_insert(hlc);
                if acked.len() >= required {
                    if let Some(retransmit) = retransmit.take() {
                        self.deadlines.remove(&(retransmit.due, *op));
                    }
                    let compacted: Box<[(PublicKey, Hlc)]> =
                        core::mem::take(acked).into_iter().collect();
                    *state = OpState::Secured {
                        author: *author,
                        acked: compacted,
                    };
                }
            }
            OpState::Secured { author, acked } => {
                if *author == guardian {
                    return;
                }
                match acked.binary_search_by_key(&guardian, |&(key, _)| key) {
                    Ok(index) => {
                        if let Some((_, existing)) = acked.get_mut(index) {
                            *existing = (*existing).min(hlc);
                        }
                    }
                    Err(index) => {
                        let mut updated = Vec::with_capacity(acked.len().saturating_add(1));
                        updated.extend_from_slice(acked);
                        updated.insert(index, (guardian, hlc));
                        *acked = updated.into_boxed_slice();
                    }
                }
            }
        }
    }

    fn on_guardian_revoked(&mut self, guardian: &NodeId, horizon: Hlc) -> Vec<OpId> {
        let key = PublicKey(guardian.0);
        if !self.guardians.contains(&key) {
            return Vec::new();
        }
        let effective = match self.revoked.entry(key) {
            Entry::Vacant(slot) => *slot.insert(horizon),
            Entry::Occupied(mut slot) => {
                let min = (*slot.get()).min(horizon);
                *slot.get_mut() = min;
                min
            }
        };
        let required = usize::try_from(self.factor.get()).unwrap_or(usize::MAX);
        let config = self.retransmit;
        let local = self.local;
        let mut unsecured = Vec::new();
        for (&id, state) in &mut self.ops {
            match state {
                OpState::Active { acked, .. } => {
                    if acked
                        .get(&key)
                        .is_some_and(|&hlc| is_revoked_at(effective, hlc))
                    {
                        acked.remove(&key);
                    }
                }
                OpState::Secured { author, acked } => {
                    let Ok(index) = acked.binary_search_by_key(&key, |&(k, _)| k) else {
                        continue;
                    };
                    let Some(&(_, hlc)) = acked.get(index) else {
                        continue;
                    };
                    if !is_revoked_at(effective, hlc) {
                        continue;
                    }
                    let remaining_len = acked.len().saturating_sub(1);
                    if remaining_len < required {
                        let remaining: BTreeMap<PublicKey, Hlc> =
                            acked.iter().copied().filter(|&(k, _)| k != key).collect();
                        let retransmit = (*author == local).then(|| {
                            let retransmit = Retransmit::due_now(&id, config);
                            self.deadlines.insert((retransmit.due, id));
                            retransmit
                        });
                        *state = OpState::Active {
                            author: *author,
                            acked: remaining,
                            retransmit,
                        };
                        unsecured.push(id);
                    } else {
                        let remaining: Box<[(PublicKey, Hlc)]> =
                            acked.iter().copied().filter(|&(k, _)| k != key).collect();
                        *acked = remaining;
                    }
                }
            }
        }
        unsecured
    }

    fn due_for_retransmit(&mut self, now: Millis) -> Vec<OpId> {
        let config = self.retransmit;
        let mut due = Vec::new();
        let mut rescheduled = Vec::new();
        while let Some(&(deadline, id)) = self.deadlines.first() {
            if deadline > now {
                break;
            }
            self.deadlines.pop_first();
            if let Some(OpState::Active {
                retransmit: Some(retransmit),
                ..
            }) = self.ops.get_mut(&id)
            {
                due.push(id);
                retransmit.next(config, now);
                rescheduled.push((retransmit.due, id));
            }
        }
        for entry in rescheduled {
            self.deadlines.insert(entry);
        }
        due.sort();
        due
    }

    fn next_retransmit_deadline(&self) -> Option<Millis> {
        self.deadlines.first().map(|&(due, _)| due)
    }

    fn pending_guardians(&self, op: &OpId) -> Vec<NodeId> {
        let Some(OpState::Active { author, acked, .. }) = self.ops.get(op) else {
            return Vec::new();
        };
        self.guardians
            .iter()
            .copied()
            .filter(|guardian| {
                *guardian != *author
                    && !acked.contains_key(guardian)
                    && !self.revoked.contains_key(guardian)
                    && !self.expired.contains(guardian)
            })
            .map(|guardian| NodeId(guardian.0))
            .collect()
    }

    fn on_link_up(&mut self, neighbor: &NodeId, now: Millis) {
        let key = PublicKey(neighbor.0);
        if !self.guardians.contains(&key)
            || self.revoked.contains_key(&key)
            || self.expired.contains(&key)
        {
            return;
        }
        let config = self.retransmit;
        let local = self.local;
        let active: Vec<(Millis, OpId)> = self.deadlines.iter().copied().collect();
        for (old_due, id) in active {
            let Some(OpState::Active {
                author,
                acked,
                retransmit: Some(retransmit),
            }) = self.ops.get_mut(&id)
            else {
                continue;
            };
            if *author != local || acked.contains_key(&key) {
                continue;
            }
            self.deadlines.remove(&(old_due, id));
            retransmit.rearm(config, now);
            self.deadlines.insert((retransmit.due, id));
        }
    }

    fn is_k_unreachable(&self) -> bool {
        let required = usize::try_from(self.factor.get()).unwrap_or(usize::MAX);
        let valid = self
            .guardians
            .iter()
            .filter(|guardian| {
                !self.revoked.contains_key(*guardian) && !self.expired.contains(*guardian)
            })
            .count();
        valid < required
    }

    fn set_guardian_expired(&mut self, guardian: &NodeId, expired: bool) {
        let key = PublicKey(guardian.0);
        if !self.guardians.contains(&key) {
            return;
        }
        if expired {
            self.expired.insert(key);
        } else {
            self.expired.remove(&key);
        }
    }
}
