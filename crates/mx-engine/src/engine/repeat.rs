//! Renvoi borné d'une alerte `Flash`, sans accusé.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use mx_core::{DataClass, Millis, OpId, OpMeta, Priority, UnixMillis, VerifiedOp};
use mx_ports::{AccessPolicy, CustodyPolicy, Reconciler, Scheduler, Signer, Store};

use super::registry_link::QueuedBody;
use super::{op_meta, operation_item, Engine, LinkId, RESERVED_CELL};
use crate::emission::encode_reply_body;

/// Attentes des deux renvois, comptées depuis le premier envoi sur le lien.
const FIRST_DELAY: Millis = Millis(3_000);
const SECOND_DELAY: Millis = Millis(8_000);

/// Alertes au plus qui attendent un renvoi sur un lien.
const CAPACITY: usize = 32;

/// Une alerte qui attend ses renvois sur un lien.
#[derive(Debug)]
struct Pending {
    link: LinkId,
    id: OpId,
    // Corps en file dont la sortie est attendue : le premier envoi, puis chaque renvoi.
    queued: Option<QueuedBody>,
    // Instant monotone du premier envoi.
    sent: Option<Millis>,
    // Le premier des deux renvois est parti.
    resent: bool,
}

impl Pending {
    /// Instant monotone du prochain renvoi ; `None` tant qu'un corps attend en file.
    fn due(&self) -> Option<Millis> {
        let sent = self.sent.filter(|_| self.queued.is_none())?;
        let delay = if self.resent {
            SECOND_DELAY
        } else {
            FIRST_DELAY
        };
        Some(Millis(sent.0.saturating_add(delay.0)))
    }
}

#[derive(Debug, Default)]
pub(super) struct Repeats {
    on: BTreeSet<LinkId>,
    // Une liste : un ensemble ordonné coûterait plusieurs Ko de Flash en classe 0.
    pending: Vec<Pending>,
    capped: u64,
}

impl Repeats {
    /// Oublie ce qui attend sur `link` ; avec `keep_sent`, seulement ce dont un corps est encore
    /// attendu : la file vidée, il ne partira plus.
    pub(super) fn forget(&mut self, link: LinkId, keep_sent: bool) {
        let mut at = 0;
        while let Some(held) = self.pending.get(at) {
            if held.link != link || (keep_sent && held.queued.is_none()) {
                at = at.saturating_add(1);
            } else {
                self.pending.swap_remove(at);
            }
        }
    }

    /// Note la sortie de `body` de la file de `link`, s'il est celui d'une alerte suivie.
    pub(super) fn note_sent(&mut self, link: LinkId, monotonic: Millis, body: &[u8]) {
        // Le condensé n'est calculé que pour un corps de la bonne longueur sur ce lien.
        let mut sent = None;
        let Some((at, held)) = self.pending.iter_mut().enumerate().find(|(_, held)| {
            held.link == link
                && held.queued.as_ref().is_some_and(|queued| {
                    queued.len == body.len()
                        && queued == sent.get_or_insert_with(|| QueuedBody::of(body))
                })
        }) else {
            return;
        };
        held.queued = None;
        if held.sent.is_none() {
            held.sent = Some(monotonic);
        } else if held.resent {
            self.pending.swap_remove(at);
        } else {
            held.resent = true;
        }
    }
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
    /// Active ou coupe sur `link` le renvoi des alertes : une opération `Flash` hors `_mx`,
    /// écrite par ce nœud ou relayée par lui sur `link`, y repart au plus deux fois, 3 s et 8 s
    /// après son premier envoi, au temps monotone. Les attentes sont annoncées par
    /// [`Engine::next_deadline`]. Coupé par défaut ; le réglage survit à `LinkDown`, qui vide
    /// l'attente du lien, comme le couper.
    ///
    /// Aucun accusé n'est attendu : l'envoi ne dit pas que le voisin a reçu. Un renvoi ne part
    /// qu'avec du crédit, quand aucune donnée `Flash` ni `Immediate` n'attend et que la réserve
    /// `Routine` n'a rien à prendre, un seul à la fois. Une alerte que la file écarte (budget
    /// abaissé) garde sa place jusqu'à ce que la file se vide. Rien ne signale un renvoi
    /// abandonné : alerte remplacée par une version
    /// plus récente du même objet, révoquée, interdite, bloquée, renvoyée par la garde à ce
    /// voisin, trop grosse pour le budget du lien, ou journal illisible. Au-delà de 32 alertes en
    /// attente sur un lien, la suivante n'est pas renvoyée et
    /// [`Engine::flash_repeats_capped`] la compte.
    pub fn set_link_flash_repeat(&mut self, link: LinkId, repeat: bool) {
        if repeat {
            self.repeats.on.insert(link);
        } else {
            self.repeats.on.remove(&link);
            self.repeats.forget(link, false);
        }
    }

    /// Vrai si le renvoi des alertes est actif sur `link`.
    #[must_use]
    pub fn link_flash_repeat(&self, link: LinkId) -> bool {
        self.repeats.on.contains(&link)
    }

    /// Alertes, une par lien, qui n'ont pas eu de renvoi faute de place.
    #[must_use]
    pub fn flash_repeats_capped(&self) -> u64 {
        self.repeats.capped
    }

    /// Attend le premier envoi de `body`, mis en file sur `link`, pour en armer les renvois.
    pub(super) fn plan_repeat(&mut self, link: LinkId, meta: &OpMeta, body: &[u8]) {
        if meta.priority != Priority::Flash
            || meta.entity.cell() == RESERVED_CELL
            || !self.repeats.on.contains(&link)
        {
            return;
        }
        if self.repeats_waiting(link) >= CAPACITY {
            self.drop_stale_repeats(link);
            if self.repeats_waiting(link) >= CAPACITY {
                self.repeats.capped = self.repeats.capped.saturating_add(1);
                return;
            }
        }
        self.repeats.pending.push(Pending {
            link,
            id: meta.id,
            queued: Some(QueuedBody::of(body)),
            sent: None,
            resent: false,
        });
    }

    fn repeats_waiting(&self, link: LinkId) -> usize {
        let pending = &self.repeats.pending;
        pending.iter().filter(|held| held.link == link).count()
    }

    /// Oublie les alertes de `link` qui ne seraient plus renvoyées.
    fn drop_stale_repeats(&mut self, link: LinkId) {
        let mut at = 0;
        while let Some(held) = self.repeats.pending.get(at) {
            let (other, id) = (held.link != link, held.id);
            if other || self.repeatable(link, &id).is_some() {
                at = at.saturating_add(1);
            } else {
                self.repeats.pending.swap_remove(at);
            }
        }
    }

    /// L'opération `id` si elle vaut encore un renvoi sur `link`. Un journal illisible ne le dit
    /// pas : elle n'est pas renvoyée.
    fn repeatable(&mut self, link: LinkId, id: &OpId) -> Option<VerifiedOp> {
        let held = self.relayable(id).ok()??;
        let op = held.op();
        // Le journal ne garde pas une `obs` remplacée : `relayable` ne la rend plus.
        let current = op.class() == DataClass::Obs || self.store.heads(op.id()).ok()?.contains(id);
        let guarded = op.author() == self.signer.public_key()
            && !self.custody.is_retransmit_stopped(id)
            && self
                .peers
                .get(&link)
                .is_some_and(|peer| self.custody.pending_guardians(id).contains(peer));
        (current && !guarded).then_some(held)
    }

    /// Met en file sur `link` un renvoi dû, seulement s'il part dans la trame suivante : aucune
    /// donnée `Flash` ou `Immediate` n'attend et la réserve `Routine` n'a rien à prendre. Rien
    /// d'écrit ensuite ne se trouve derrière lui. L'appelant vérifie le crédit.
    #[inline(never)]
    pub(super) fn release_repeat(&mut self, link: LinkId) {
        if self.repeat_must_wait(link) {
            return;
        }
        let now = self.guard.monotonic();
        // Chaque tour retire une alerte ou sort de la boucle.
        while let Some((at, id)) = self
            .repeats
            .pending
            .iter()
            .enumerate()
            .find_map(|(at, held)| {
                let due = held.link == link && held.due().is_some_and(|due| due <= now);
                due.then_some((at, held.id))
            })
        {
            let budget = self.budget_of(link);
            let resend = self.repeatable(link, &id).and_then(|held| {
                let body = encode_reply_body(&held.to_envelope(), budget)?;
                Some((op_meta(&held, body.len()), body))
            });
            let Some((meta, body)) = resend else {
                self.repeats.pending.swap_remove(at);
                continue;
            };
            if let Some(held) = self.repeats.pending.get_mut(at) {
                held.queued = Some(QueuedBody::of(&body));
            }
            self.enqueue_direct(link, operation_item(&meta, body), &[]);
            return;
        }
    }

    fn repeat_must_wait(&self, link: LinkId) -> bool {
        // Un envoi cadencé du registre laisse la file libre entre deux opérations.
        self.registry_syncs
            .get(&link)
            .is_some_and(|sync| !sync.is_paced())
            || self
                .schedulers
                .get(&link)
                .is_none_or(Scheduler::next_frame_claimed)
            || self
                .answer_queues
                .get(&link)
                .is_some_and(|queue| queue.has_urgent())
    }

    /// Échéance du prochain renvoi, en temps physique. Un lien sans crédit n'en a pas : son renvoi
    /// part avec ce qui le débloque.
    pub(super) fn next_repeat(&self) -> Option<UnixMillis> {
        let due = self
            .repeats
            .pending
            .iter()
            .filter(|held| self.has_credit(held.link))
            .filter_map(Pending::due)
            .min()?;
        let wait = due.0.saturating_sub(self.guard.monotonic().0);
        Some(UnixMillis(
            self.guard.last_physical().0.saturating_add(wait),
        ))
    }
}
