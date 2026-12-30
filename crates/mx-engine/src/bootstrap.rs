use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use mx_core::{EntityName, Millis, OpId, PublicKey, UnixMillis};
use mx_ports::Outgoing;

use crate::clock_guard::shifted;
use crate::engine::RetryLimit;

/// Élément retenu sur un lien tant que l'empreinte du voisin n'est pas connue.
#[derive(Debug)]
pub(crate) struct HeldItem {
    pub(crate) item: Outgoing,
    pub(crate) parents: Vec<OpId>,
}

/// Ce qu'un `Tick` fait de l'amorçage d'un lien qui attend encore l'empreinte du voisin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RetryStep {
    /// Rien à émettre : la relance n'est pas échue.
    Wait,
    /// Renvoyer l'empreinte du registre.
    Resend,
    /// Relances épuisées : synchroniser le registre puis libérer le lien.
    Release,
}

/// Amorçage d'un lien : trafic retenu, relance de l'empreinte, échéance.
#[derive(Debug)]
pub(crate) struct LinkBootstrap {
    held: Vec<HeldItem>,
    retry_due: UnixMillis,
    retries_left: u32,
    delay_ms: u64,
}

impl LinkBootstrap {
    /// Amorçage d'un lien ouvert à `now` : la première relance échoit `delay` plus tard.
    pub(crate) fn new(limit: RetryLimit, delay: Millis, now: UnixMillis) -> Self {
        Self {
            held: Vec::new(),
            retry_due: UnixMillis(now.0.saturating_add(delay.0)),
            retries_left: limit.0,
            delay_ms: delay.0,
        }
    }

    /// Repart de toutes les relances à `now`, ce qui est retenu gardé.
    pub(crate) fn rearm(&mut self, limit: RetryLimit, delay: Millis, now: UnixMillis) {
        let held = core::mem::take(&mut self.held);
        *self = Self {
            held,
            ..Self::new(limit, delay, now)
        };
    }

    pub(crate) fn hold(&mut self, item: Outgoing, parents: Vec<OpId>) {
        self.held.push(HeldItem { item, parents });
    }

    pub(crate) fn into_held(self) -> Vec<HeldItem> {
        self.held
    }

    pub(crate) fn held_operation_ids(&self) -> impl Iterator<Item = OpId> + '_ {
        self.held.iter().filter_map(|held| match &held.item {
            Outgoing::Operation { meta, .. } => Some(meta.id),
            _ => None,
        })
    }

    /// L'instant de la prochaine relance.
    pub(crate) fn next_deadline(&self) -> UnixMillis {
        self.retry_due
    }

    pub(crate) fn shift(&mut self, shift: i128) {
        self.retry_due = shifted(self.retry_due, shift);
    }

    pub(crate) fn retry_step(&mut self, now: UnixMillis) -> RetryStep {
        if now.0 < self.retry_due.0 {
            return RetryStep::Wait;
        }
        if self.retries_left == 0 {
            return RetryStep::Release;
        }
        self.retries_left = self.retries_left.saturating_sub(1);
        self.retry_due = UnixMillis(now.0.saturating_add(self.delay_ms));
        RetryStep::Resend
    }
}

/// Parcours borné des opérations `_mx` stockées à émettre sur un lien après divergence
/// d'empreinte, repris de `Tick` en `Tick` sans parcourir les opérations applicatives.
#[derive(Debug)]
pub(crate) struct RegistrySync {
    pub(crate) admins: Vec<PublicKey>,
    pub(crate) admin_index: usize,
    pub(crate) after_entity: Option<EntityName>,
    pub(crate) current_entity: Option<EntityName>,
    pub(crate) after_op: Option<OpId>,
    pub(crate) skip: BTreeSet<OpId>,
    held: Vec<HeldItem>,
}

impl RegistrySync {
    pub(crate) fn new(admins: Vec<PublicKey>, skip: BTreeSet<OpId>, held: Vec<HeldItem>) -> Self {
        Self {
            admins,
            admin_index: 0,
            after_entity: None,
            current_entity: None,
            after_op: None,
            skip,
            held,
        }
    }

    pub(crate) fn into_held(self) -> Vec<HeldItem> {
        self.held
    }
}
