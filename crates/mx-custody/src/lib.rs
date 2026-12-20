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
}

/// Politique statique : gardiens déclarés par configuration, facteur `k` fixe.
#[derive(Debug, Clone)]
pub struct StaticPolicy {
    local: PublicKey,
    local_is_guardian: bool,
    guardians: BTreeSet<PublicKey>,
    factor: GuardFactor,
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
            ops: BTreeMap::new(),
        })
    }
}

impl CustodyPolicy for StaticPolicy {
    fn take_custody(&mut self, op: &OpMeta, _from: &NodeId, _now: Millis) -> bool {
        if op.class != DataClass::State || self.factor.get() == 0 {
            return false;
        }
        self.ops.entry(op.id).or_insert_with(|| TrackedOp {
            author: op.author,
            acked: BTreeSet::new(),
        });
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
        let Some(tracked) = self.ops.get_mut(op) else {
            return;
        };
        if tracked.author == guardian {
            return;
        }
        tracked.acked.insert(guardian);
    }

    fn on_guardian_revoked(&mut self, _guardian: &NodeId, _horizon: Hlc) -> Vec<OpId> {
        Vec::new()
    }

    fn due_for_retransmit(&mut self, _now: Millis) -> Vec<OpId> {
        Vec::new()
    }
}
