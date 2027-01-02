use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use mx_core::{EntityName, Millis, OpId, PublicKey, UnixMillis};
use mx_ports::Outgoing;

use crate::bucket::ShareBucket;
use crate::clock_guard::shifted;
use crate::engine::RetryLimit;

/// Cadence d'un envoi répété du registre, que la vérification d'un nœud de classe 0 suit.
const PACED_BURST: u32 = 3;
const PACED_PER_SECOND: u32 = 30;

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
    // `None` : à pleine vitesse.
    pace: Option<ShareBucket>,
    // Instant monotone avant lequel la cadence ne laisse rien partir.
    due: Option<Millis>,
}

impl RegistrySync {
    pub(crate) fn new(
        admins: Vec<PublicKey>,
        skip: BTreeSet<OpId>,
        held: Vec<HeldItem>,
        paced: bool,
    ) -> Self {
        Self {
            admins,
            admin_index: 0,
            after_entity: None,
            current_entity: None,
            after_op: None,
            skip,
            held,
            pace: paced.then(|| ShareBucket::new(PACED_BURST, PACED_PER_SECOND)),
            due: None,
        }
    }

    pub(crate) fn is_paced(&self) -> bool {
        self.pace.is_some()
    }

    /// L'instant monotone que la cadence fait attendre ; `None` si rien ne la fait attendre.
    pub(crate) fn due(&self) -> Option<Millis> {
        self.due
    }

    /// Ouvre une étape à `now` ; faux si la cadence la fait encore attendre.
    pub(crate) fn start_step(&mut self, now: Millis) -> bool {
        if self.due.is_some_and(|due| now < due) {
            return false;
        }
        self.due = None;
        if let Some(pace) = self.pace.as_mut() {
            pace.refill(now);
        }
        true
    }

    /// Vrai si une opération de plus peut partir, qu'elle compte alors ; sinon note l'instant
    /// du prochain jeton.
    pub(crate) fn take_slot(&mut self, now: Millis) -> bool {
        let Some(pace) = self.pace.as_mut() else {
            return true;
        };
        if !pace.ready(None) {
            self.due = Some(Millis(now.0.saturating_add(pace.wait(None).0)));
            return false;
        }
        pace.spend(None);
        true
    }

    pub(crate) fn into_held(self) -> Vec<HeldItem> {
        self.held
    }
}

#[cfg(test)]
mod tests {
    use super::{PACED_BURST, PACED_PER_SECOND};
    use crate::AdmissionConfig;

    #[test]
    fn the_paced_send_stays_within_what_a_class_0_node_verifies() {
        let budget = AdmissionConfig::class_0()
            .verif_budget
            .expect("la classe 0 a un seau");

        assert!(PACED_BURST <= budget.burst.get());
        assert!(PACED_PER_SECOND <= budget.per_second.get());
    }
}
