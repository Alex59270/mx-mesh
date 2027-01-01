use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use mx_core::{Millis, UnixMillis};
use mx_crypto::envelope_digest;
use mx_ports::{AccessPolicy, CustodyPolicy, Reconciler, Scheduler, Signer, Store};
use mx_registry::RegistryFingerprint;

use super::{Action, Engine, EngineError, HostTime, Ingestion, LinkId, Output};
use crate::clock_guard::shifted;
use crate::frame::encode_registry_fingerprint_frame;

/// Écart minimal, au temps monotone, entre deux relances d'un lien revenu.
const RESTORE_SPACING: Millis = Millis(1_000);

/// Plus court silence après lequel une opération du voisin relance l'échange.
const RETURN_SILENCE: Millis = Millis(3_000);

/// Plus court écart entre deux opérations qui compte dans le rythme du voisin : en dessous,
/// c'est une rafale.
const RHYTHM_GAP: Millis = Millis(1_000);

/// Envois de `_mx` séparés d'une seule période avant que l'attente ne double.
const CLOSE_SENDS: u8 = 3;

/// Suivi d'un lien ouvert : ses empreintes `05`, les relances de l'échange et le rythme auquel le
/// voisin se fait entendre.
#[derive(Debug)]
pub(super) struct RegistryLink {
    // Dernière empreinte reçue du voisin ; `None` tant qu'il n'en a dit aucune.
    heard_registry: Option<RegistryFingerprint>,
    // Dernière empreinte émise, annonce ou réponse ; à défaut, l'ouverture du lien.
    since: UnixMillis,
    // Faux tant que seules celle de l'ouverture du lien et ses relances sont parties.
    spoken: bool,
    // Origine de l'attente avant le prochain envoi de `_mx` : l'émission du dernier, puis sa
    // sortie de file. `None` tant qu'aucun envoi n'a été compté.
    resend_from: Option<UnixMillis>,
    // Envois de `_mx` depuis le début de l'écart, comptés jusqu'à `CLOSE_SENDS`.
    sends: u8,

    // Attente avant le prochain envoi de `_mx` ; `None` tant qu'aucun écart ne persiste.
    wait: Option<Millis>,
    // Opérations d'envois complets de `_mx` que la file du lien n'a pas encore rendues.
    // Un `Vec` : un ensemble ordonné coûterait plusieurs Ko de Flash en classe 0.
    queued: Vec<QueuedBody>,
    // Vrai si un vidage de la file s'est arrêté avant le dernier de ces corps.
    waited: bool,
    // Instant monotone de la dernière relance d'un lien revenu.
    restored: Option<Millis>,
    // Échéance de la relance demandée trop tôt et pas encore faite.
    restore_due: Option<UnixMillis>,
    // Vrai si l'hôte est parmi les demandeurs de la relance pas encore faite.
    restore_asked: bool,
    // Instant de la réception qui a fait attendre la relance ; `None` si aucune relance n'attend
    // ou si l'hôte l'attendait déjà.
    returned: Option<UnixMillis>,
    // Instant monotone de la dernière opération non refusée du voisin ; à défaut, de
    // l'ouverture du lien.
    heard: Millis,
    // Les deux derniers écarts d'au moins `RHYTHM_GAP` entre ses opérations, nuls tant qu'ils
    // manquent ; `None` avant sa première, l'attente depuis l'ouverture n'étant pas un écart.
    rhythm: Option<[Millis; 2]>,
}

/// Qui demande la relance d'un lien, au moment de la faire.
#[derive(Debug, Clone, Copy)]
pub(super) enum Demand {
    /// L'hôte, seul ou avec une réception.
    Host,
    /// Une réception seule ; `returned` : son instant, si la relance a dû attendre.
    Reception { returned: Option<UnixMillis> },
}

/// Trace d'un corps en file, sans en garder une seconde copie. Deux corps de même longueur et de
/// même condensé seraient confondus : la sortie de l'un libérerait le lien, et un envoi complet de
/// trop pourrait partir ; rien d'autre ne dépend de cette trace.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct QueuedBody {
    pub(super) len: usize,
    digest: u64,
}

impl QueuedBody {
    pub(super) fn of(body: &[u8]) -> Self {
        let [a, b, c, d, e, f, g, h, ..] = *envelope_digest(body).as_bytes();
        Self {
            len: body.len(),
            digest: u64::from_le_bytes([a, b, c, d, e, f, g, h]),
        }
    }
}

impl RegistryLink {
    pub(super) fn new(now: UnixMillis, monotonic: Millis) -> Self {
        Self {
            heard_registry: None,
            since: now,
            spoken: false,
            resend_from: None,
            sends: 0,
            wait: None,
            queued: Vec::new(),
            waited: false,
            restored: None,
            restore_due: None,
            restore_asked: false,
            returned: None,
            heard: monotonic,
            rhythm: None,
        }
    }

    /// Vrai si la dernière empreinte reçue du voisin est `fingerprint`.
    pub(super) fn said(&self, fingerprint: RegistryFingerprint) -> bool {
        self.heard_registry == Some(fingerprint)
    }

    /// Si la relance demandée doit être faite à `now`, la note et dit qui la demande ; sinon
    /// arme son échéance, qui se compte au temps monotone, date la réception qui la demande s'il
    /// n'y en avait aucune en attente, et rend `None`.
    fn take_restore(&mut self, now: HostTime, asked: bool) -> Option<Demand> {
        self.restore_asked |= asked;
        let wait = self.restored.map_or(0, |last| {
            let elapsed = now.monotonic.0.saturating_sub(last.0);
            RESTORE_SPACING.0.saturating_sub(elapsed)
        });
        if wait == 0 {
            self.restored = Some(now.monotonic);
            self.restore_due = None;
            let returned = self.returned.take();
            Some(if core::mem::take(&mut self.restore_asked) {
                Demand::Host
            } else {
                Demand::Reception { returned }
            })
        } else {
            if !asked && self.restore_due.is_none() {
                self.returned = Some(now.unix);
            }
            self.restore_due = Some(UnixMillis(now.unix.0.saturating_add(wait)));
            None
        }
    }

    /// Note une opération du voisin ; vrai si elle rompt un silence d'au moins
    /// [`RETURN_SILENCE`] et deux fois plus long que chacun des deux derniers écarts connus.
    fn note_heard(&mut self, now: Millis) -> bool {
        let gap = Millis(now.0.saturating_sub(self.heard.0));
        self.heard = now;
        let long = gap >= RETURN_SILENCE;
        let Some([older, last]) = self.rhythm else {
            self.rhythm = Some([Millis(0); 2]);
            return long;
        };
        if gap >= RHYTHM_GAP {
            self.rhythm = Some([last, gap]);
        }
        long && gap.0 >= older.max(last).0.saturating_mul(2)
    }

    pub(super) fn restore_due(&self) -> Option<UnixMillis> {
        self.restore_due
    }

    pub(super) fn note_queued(&mut self, body: &[u8]) {
        self.queued.push(QueuedBody::of(body));
    }

    /// Vrai si l'envoi de `_mx` qui vient d'être accordé répète un renvoi du même écart : le
    /// voisin n'a pas tout retenu à pleine vitesse.
    pub(super) fn repeats_resend(&self) -> bool {
        self.sends >= 2
    }

    pub(super) fn holds_queued(&self) -> bool {
        !self.queued.is_empty()
    }

    /// Oublie le corps que le transport vient de prendre.
    pub(super) fn note_sent(&mut self, now: UnixMillis, body: &[u8]) {
        let sent = QueuedBody::of(body);
        self.retain_queued(now, |queued| *queued != sent);
    }

    /// Oublie les corps que le budget du lien ne porte plus, octet de type compris.
    pub(super) fn drop_oversized(&mut self, now: UnixMillis, budget: usize) {
        self.retain_queued(now, |queued| queued.len < budget);
    }

    /// Oublie tous les corps : la file du lien ne rend plus rien.
    pub(super) fn forget_queued(&mut self, now: UnixMillis) {
        self.retain_queued(now, |_| false);
    }

    /// Note, en fin de vidage, qu'un envoi complet reste en file.
    pub(super) fn note_drained(&mut self) {
        self.waited |= !self.queued.is_empty();
    }

    /// Oublie les corps en file que `keep` refuse. Quand le dernier sort, l'attente du prochain
    /// envoi se compte à partir de `now`. Un envoi d'amorçage parti d'un seul vidage, sans
    /// attendre, reste hors compte : la relance du voisin l'obtient aussitôt.
    fn retain_queued(&mut self, now: UnixMillis, keep: impl Fn(&QueuedBody) -> bool) {
        if self.queued.is_empty() {
            return;
        }
        self.queued.retain(|body| keep(body));
        if self.queued.is_empty() {
            if self.resend_from.is_some() || self.waited {
                self.resend_from = Some(now);
            }
            self.waited = false;
        }
    }

    pub(super) fn shift(&mut self, shift: i128) {
        self.since = shifted(self.since, shift);
        self.resend_from = self.resend_from.map(|at| shifted(at, shift));
        self.restore_due = self.restore_due.map(|due| shifted(due, shift));
        self.returned = self.returned.map(|at| shifted(at, shift));
    }

    fn may_reply(&self, now: UnixMillis, period: Millis) -> bool {
        !self.spoken || periodic_due(self.since, now, period)
    }

    fn note_spoken(&mut self, now: UnixMillis) {
        self.since = now;
        self.spoken = true;
    }

    /// Autorise un envoi de `_mx` et le compte ; l'appelant vérifie que la file n'en tient plus.
    /// Les `CLOSE_SENDS` premiers d'un écart sont séparés de `period` ; l'attente double ensuite,
    /// jusqu'à `max` au plus. Une `period` nulle autorise tout envoi.
    fn take_resend(&mut self, now: UnixMillis, period: Millis, max: Millis) -> bool {
        let due = self
            .resend_from
            .is_none_or(|since| elapsed(since, now, self.wait.unwrap_or(period)));
        if due {
            self.sends = self.sends.saturating_add(1).min(CLOSE_SENDS);
            let next = match self.wait {
                Some(wait) if self.sends == CLOSE_SENDS => {
                    Millis(wait.0.saturating_mul(2).min(max.0).max(period.0))
                }
                _ => period,
            };
            self.wait = Some(next);
            self.resend_from = Some(now);
        }
        due
    }

    /// L'écart a disparu ou le registre a changé : le compte repart de zéro, et le prochain
    /// envoi n'attend qu'une période depuis le précédent.
    fn end_spacing(&mut self) {
        self.sends = 0;
        self.wait = None;
    }
}

/// Vrai si une nouvelle empreinte est due. Une période nulle n'en redonne jamais : deux nœuds se
/// répondraient sans fin.
fn periodic_due(since: UnixMillis, now: UnixMillis, period: Millis) -> bool {
    period.0 > 0 && elapsed(since, now, period)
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
    /// de `_mx` qui s'ensuit n'entre pas dans l'espacement. Ensuite, le nœud répond s'il n'a
    /// émis aucune empreinte sur ce lien depuis une période, celle de l'ouverture et ses relances
    /// non comprises, et renvoie `_mx` si l'empreinte diffère, en espaçant les envois tant que
    /// l'écart dure. Aucun envoi ne part tant qu'un envoi précédent, celui d'amorçage compris,
    /// attend encore dans la file du lien ; l'attente se compte à partir de sa sortie. Un envoi
    /// accordé fait répondre aussi dans la période, pour que le voisin voie l'écart et envoie le
    /// sien ; une période nulle ne le permet pas, les deux nœuds se répondraient sans fin. Une
    /// réponse que le budget du lien ne porte pas est abandonnée sans erreur.
    pub(super) fn on_registry_fingerprint(
        &mut self,
        from: LinkId,
        fingerprint: &RegistryFingerprint,
        now: UnixMillis,
        actions: &mut Vec<Action>,
    ) -> Result<(), EngineError> {
        let differs = self.registry.fingerprint() != *fingerprint;
        if let Some(state) = self.registry_links.get_mut(&from) {
            state.heard_registry = Some(*fingerprint);
        }
        if self.bootstraps.contains_key(&from) {
            return self.release_bootstrap(from, differs);
        }
        let (period, max) = (self.config.sync_period, self.config.sync_period_max);
        let syncing = self.registry_syncs.contains_key(&from);
        let Some(state) = self.registry_links.get_mut(&from) else {
            return Ok(());
        };
        let due = differs && !syncing && !state.holds_queued();
        let reply = state.may_reply(now, period);
        if !differs {
            state.end_spacing();
        }
        let granted = due && state.take_resend(now, period, max);
        if reply || (granted && period.0 > 0) {
            self.speak_fingerprint(from, now, actions);
        }
        if granted {
            self.start_registry_sync(from, BTreeSet::new(), Vec::new())?;
        }
        Ok(())
    }

    /// Active ou coupe sur `link` la relance sur réception. Elle suit une opération que le nœud ne
    /// refuse pas, reçue de ce voisin après un silence, au temps monotone, d'au moins 3 s (depuis
    /// l'ouverture du lien s'il n'en a pas encore envoyé) et d'au moins deux fois le plus grand
    /// des deux derniers écarts d'une seconde ou plus entre ses opérations. Elle fait ce que fait
    /// [`Event::LinkRestored`](super::Event::LinkRestored), sous la même borne d'une relance par
    /// seconde, sauf qu'une requête de réconciliation partie et restée sans réponse est renvoyée,
    /// quatre renvois au plus, au lieu d'être remplacée. Quand la borne a fait attendre la
    /// relance, une requête partie après la réception qui l'a demandée, dans une session à
    /// laquelle le voisin a déjà répondu, n'est pas renvoyée : seule son échéance la renvoie. Une
    /// requête partie est en revanche remplacée par une session neuve si une opération `Flash` est
    /// entrée au journal depuis sa construction ; la session ainsi ouverte n'est pas remplacée à
    /// son tour.
    /// Messages de réconciliation, empreintes, accusés et demandes ne comptent pas, pas plus qu'une
    /// trame dont une référence manque encore. Coupée par défaut, à réserver aux liens IP ; le
    /// réglage survit à `LinkDown`.
    pub fn set_link_auto_restore(&mut self, link: LinkId, restore: bool) {
        if restore {
            self.auto_restores.insert(link);
        } else {
            self.auto_restores.remove(&link);
        }
    }

    /// À appeler après les opérations reçues de `from` : relance l'échange si le lien le
    /// demande et que ce voisin se taisait.
    pub(super) fn restore_on_return(
        &mut self,
        from: LinkId,
        now: UnixMillis,
        output: &mut Output,
    ) -> Result<(), EngineError> {
        let heard = output.ingestions.iter().any(|ingestion| {
            matches!(
                ingestion,
                Ingestion::Inserted(_)
                    | Ingestion::AlreadyPresent(_)
                    | Ingestion::AppliedNotStored(_)
                    | Ingestion::AwaitingParents { .. }
            )
        });
        if !heard {
            return Ok(());
        }
        let monotonic = self.guard.monotonic();
        let silent = self
            .registry_links
            .get_mut(&from)
            .is_some_and(|state| state.note_heard(monotonic));
        if silent && self.auto_restores.contains(&from) {
            self.restore_link(from, HostTime::new(now, monotonic), false, output)?;
        }
        Ok(())
    }

    /// Fait les relances demandées trop tôt dont la seconde est passée.
    pub(super) fn restore_postponed(
        &mut self,
        now: HostTime,
        output: &mut Output,
    ) -> Result<(), EngineError> {
        let links: Vec<LinkId> = self
            .registry_links
            .iter()
            .filter(|(_, state)| state.restore_due.is_some())
            .map(|(link, _)| *link)
            .collect();
        for link in links {
            self.restore_link(link, now, false, output)?;
        }
        Ok(())
    }

    /// Relance l'échange d'un lien ouvert sans toucher à ce qui attend, ou la remet à la fin de
    /// la seconde qui suit la précédente. `asked` : l'hôte la demande, et non une réception.
    pub(super) fn restore_link(
        &mut self,
        link: LinkId,
        now: HostTime,
        asked: bool,
        output: &mut Output,
    ) -> Result<(), EngineError> {
        let state = self.registry_links.get_mut(&link);
        let Some(demand) = state.and_then(|state| state.take_restore(now, asked)) else {
            return Ok(());
        };
        let (limit, delay) = (
            self.config.parents_retry_limit,
            self.config.parents_retry_delay,
        );
        if let Some(bootstrap) = self.bootstraps.get_mut(&link) {
            bootstrap.rearm(limit, delay, now.unix);
            // Comme une relance, elle ne compte pas comme une empreinte dite.
            let fingerprint = self.registry.fingerprint();
            if let Ok(frame) = encode_registry_fingerprint_frame(&fingerprint, self.budget_of(link))
            {
                self.emit_control_frame(link, frame, &mut output.actions);
            }
        } else {
            self.speak_fingerprint(link, now.unix, &mut output.actions);
            self.reopen_sync(link, now.unix, demand)?;
        }
        self.drain_link(link, now.unix, output);
        self.refresh_emit_due(now.unix);
        Ok(())
    }

    /// Émet l'empreinte `05` sur chaque lien ouvert, hors amorçage, qui n'en a émis aucune,
    /// annonce ou réponse, depuis une période.
    /// Un lien dont le budget ne porte pas la trame est passé sans erreur.
    pub(super) fn announce_registry(&mut self, now: UnixMillis, actions: &mut Vec<Action>) {
        let period = self.config.sync_period;
        let due: Vec<LinkId> = self
            .registry_links
            .iter()
            .filter(|(link, state)| {
                !self.bootstraps.contains_key(link) && periodic_due(state.since, now, period)
            })
            .map(|(link, _)| *link)
            .collect();
        for link in due {
            self.speak_fingerprint(link, now, actions);
        }
    }

    /// Émet l'empreinte `05` du registre sur `link` et note l'instant ; rien, sans erreur, si le
    /// budget du lien ne la porte pas.
    fn speak_fingerprint(&mut self, link: LinkId, now: UnixMillis, actions: &mut Vec<Action>) {
        let fingerprint = self.registry.fingerprint();
        let Ok(frame) = encode_registry_fingerprint_frame(&fingerprint, self.budget_of(link))
        else {
            return;
        };
        if let Some(state) = self.registry_links.get_mut(&link) {
            state.note_spoken(now);
        }
        self.emit_control_frame(link, frame, actions);
    }

    pub(super) fn end_registry_spacing(&mut self) {
        for state in self.registry_links.values_mut() {
            state.end_spacing();
        }
    }
}
