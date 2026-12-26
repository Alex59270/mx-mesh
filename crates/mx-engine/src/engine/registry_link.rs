use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use mx_core::{Millis, UnixMillis, VerifiedOp};
use mx_ports::{AccessPolicy, CustodyPolicy, Reconciler, Scheduler, Signer, Store};
use mx_registry::RegistryFingerprint;

use super::{op_meta, operation_item, Action, Engine, EngineError, LinkId};
use crate::clock_guard::shifted;
use crate::emission::encode_reply_body;
use crate::frame::encode_registry_fingerprint_frame;

/// Suivi des empreintes `05` d'un lien ouvert.
#[derive(Debug)]
pub(super) struct RegistryLink {
    announced: UnixMillis,
    replied: Option<UnixMillis>,
    resent: Option<UnixMillis>,
    // Attente avant le prochain renvoi de `_mx` ; `None` tant qu'aucun écart ne persiste.
    wait: Option<Millis>,
}

impl RegistryLink {
    pub(super) fn new(now: UnixMillis) -> Self {
        Self {
            announced: now,
            replied: None,
            resent: None,
            wait: None,
        }
    }

    pub(super) fn shift(&mut self, shift: i128) {
        self.announced = shifted(self.announced, shift);
        self.replied = self.replied.map(|at| shifted(at, shift));
        self.resent = self.resent.map(|at| shifted(at, shift));
    }

    /// Autorise la réponse d'une période à une empreinte reçue, et la compte.
    fn take_reply(&mut self, now: UnixMillis, period: Millis) -> bool {
        let due = self.replied.is_none_or(|since| elapsed(since, now, period));
        if due {
            self.replied = Some(now);
        }
        due
    }

    /// Autorise un renvoi de `_mx` et le compte : le suivant attend le double, de `period` à
    /// `max` au plus.
    fn take_resend(&mut self, now: UnixMillis, period: Millis, max: Millis) -> bool {
        let due = self
            .resent
            .is_none_or(|since| elapsed(since, now, self.wait.unwrap_or(period)));
        if due {
            let next = self.wait.map_or(period, |wait| {
                Millis(wait.0.saturating_mul(2).min(max.0).max(period.0))
            });
            self.wait = Some(next);
            self.resent = Some(now);
        }
        due
    }

    /// L'écart a disparu ou le registre a changé : le prochain renvoi n'attend qu'une période
    /// depuis le précédent.
    fn end_spacing(&mut self) {
        self.wait = None;
    }
}

/// Vrai si `period` est écoulée depuis `since`, ou si l'horloge est repassée avant `since`.
fn elapsed(since: UnixMillis, now: UnixMillis, period: Millis) -> bool {
    since > now || since.0.saturating_add(period.0) <= now.0
}

impl<
        S: Store,
        G: Signer,
        A: AccessPolicy,
        Q: Scheduler + Clone,
        C: CustodyPolicy,
        R: Reconciler,
    > Engine<S, G, A, Q, C, R>
{
    /// Traite l'empreinte `05` du voisin de `from`. En amorçage, elle libère le lien, et l'envoi
    /// de `_mx` qui s'ensuit n'entre pas dans l'espacement. Ensuite, le nœud répond au plus une
    /// fois par période, et renvoie `_mx` si l'empreinte diffère, en espaçant les renvois tant
    /// que l'écart dure. Une réponse que le budget du lien ne porte pas est abandonnée sans
    /// erreur.
    pub(super) fn on_registry_fingerprint(
        &mut self,
        from: LinkId,
        fingerprint: &RegistryFingerprint,
        now: UnixMillis,
        actions: &mut Vec<Action>,
    ) -> Result<(), EngineError> {
        let differs = self.registry.fingerprint() != *fingerprint;
        if self.bootstraps.contains_key(&from) {
            return self.release_bootstrap(from, differs);
        }
        let (period, max) = (self.config.sync_period, self.config.sync_period_max);
        let resend = differs && !self.config.leaf && !self.registry_syncs.contains_key(&from);
        let Some(state) = self.registry_links.get_mut(&from) else {
            return Ok(());
        };
        let reply = state.take_reply(now, period);
        if !differs {
            state.end_spacing();
        }
        let resend = resend && state.take_resend(now, period, max);
        if reply {
            let frame = encode_registry_fingerprint_frame(
                &self.registry.fingerprint(),
                self.budget_of(from),
            );
            if let Ok(frame) = frame {
                self.emit_control_frame(from, frame, actions);
            }
        }
        if resend {
            self.start_registry_sync(from, BTreeSet::new(), Vec::new())?;
        }
        Ok(())
    }

    /// Émet l'empreinte `05` sur chaque lien ouvert, hors amorçage, dont la période est écoulée.
    /// Un lien dont le budget ne porte pas la trame est passé sans erreur.
    pub(super) fn announce_registry(&mut self, now: UnixMillis, actions: &mut Vec<Action>) {
        let period = self.config.sync_period;
        let due: Vec<LinkId> = self
            .registry_links
            .iter()
            .filter(|(link, state)| {
                !self.bootstraps.contains_key(link) && elapsed(state.announced, now, period)
            })
            .map(|(link, _)| *link)
            .collect();
        for link in due {
            let Ok(frame) = encode_registry_fingerprint_frame(
                &self.registry.fingerprint(),
                self.budget_of(link),
            ) else {
                continue;
            };
            if let Some(state) = self.registry_links.get_mut(&link) {
                state.announced = now;
            }
            self.emit_control_frame(link, frame, actions);
        }
    }

    pub(super) fn end_registry_spacing(&mut self) {
        for state in self.registry_links.values_mut() {
            state.end_spacing();
        }
    }

    /// Met `op`, une opération `_mx` nouvelle reçue de `origin`, en file sur les autres liens
    /// ouverts. Un lien dont le budget ne la porte pas est passé sans erreur ; un nœud feuille ne
    /// relaie rien.
    pub(super) fn relay_registry(&mut self, op: &VerifiedOp, origin: LinkId) {
        if self.config.leaf {
            return;
        }
        let envelope = op.to_envelope();
        let links: Vec<LinkId> = self.schedulers.keys().copied().collect();
        for link in links.into_iter().filter(|link| *link != origin) {
            let Some(body) = encode_reply_body(&envelope, self.budget_of(link)) else {
                continue;
            };
            let item = operation_item(&op_meta(op, body.len()), body);
            self.queue(link, item, op.op().parents());
            self.relayed.insert(link);
        }
    }
}
