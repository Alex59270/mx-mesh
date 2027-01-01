//! Relais à la réception d'une opération nouvelle : toujours pour `_mx`, lien par lien pour `Flash`.

use alloc::vec::Vec;

use mx_core::VerifiedOp;
use mx_ports::{AccessPolicy, CustodyPolicy, Reconciler, Scheduler, Signer, Store};

use super::{op_meta, operation_item, Engine, LinkId, RESERVED_CELL};
use crate::emission::encode_reply_body;

impl<
        S: Store,
        G: Signer,
        A: AccessPolicy,
        Q: Scheduler + Clone,
        C: CustodyPolicy,
        R: Reconciler,
    > Engine<S, G, A, Q, C, R>
{
    /// Active ou coupe sur `link` le relais des opérations `Flash` : une opération `Flash` hors
    /// `_mx`, reçue d'un autre lien, admise et nouvelle dans le journal, part alors sur `link`
    /// dans la même sortie (ou à la fin de l'amorçage de `link`, ou quand son crédit le permet).
    /// Coupé par défaut ; le réglage survit à `LinkDown` et ne change rien à ce qui est déjà en
    /// file. Le relais de `_mx` n'en dépend pas, et un nœud feuille ne relaie jamais.
    ///
    /// Le relais n'attend aucun accusé. Avec le renvoi des alertes actif sur `link`
    /// ([`Engine::set_link_flash_repeat`]), la copie relayée repart au plus deux fois ; sans lui,
    /// elle n'est pas réémise. Une opération que le budget de `link` ne porte pas est passée sans
    /// erreur et n'est pas renvoyée, de même qu'une opération que le journal illisible ne permet
    /// pas de dire non bloquée : seule la réconciliation les rattrape.
    /// Une opération bloquée ([`super::Action::WriteBlocked`]) n'est jamais relayée.
    pub fn set_link_flash_relay(&mut self, link: LinkId, relay: bool) {
        if relay {
            self.flash_relays.insert(link);
        } else {
            self.flash_relays.remove(&link);
        }
    }

    /// Vrai si le relais des opérations `Flash` est actif sur `link`.
    #[must_use]
    pub fn link_flash_relay(&self, link: LinkId) -> bool {
        self.flash_relays.contains(&link)
    }

    /// Met `op`, une opération nouvelle reçue de `origin`, en file sur les autres liens ouverts :
    /// tous pour `_mx`, sinon ceux qui relaient `Flash` (l'appelant vérifie la priorité). Un lien
    /// dont le budget ne la porte pas est passé sans erreur ; un nœud feuille ne relaie rien, et
    /// une écriture bloquée ne part pas.
    pub(super) fn relay(&mut self, op: &VerifiedOp, origin: LinkId) {
        if self.config.leaf {
            return;
        }
        let registry = op.op().id().cell() == RESERVED_CELL;
        let links: Vec<LinkId> = self
            .schedulers
            .keys()
            .copied()
            .filter(|link| *link != origin && (registry || self.flash_relays.contains(link)))
            .collect();
        // Un journal illisible ne dit pas si elle est bloquée : elle n'est pas relayée.
        if links.is_empty() || !matches!(self.is_blocked(op), Ok(false)) {
            return;
        }
        let envelope = op.to_envelope();
        for link in links {
            let Some(body) = encode_reply_body(&envelope, self.budget_of(link)) else {
                continue;
            };
            let meta = op_meta(op, body.len());
            self.plan_repeat(link, &meta, &body);
            let item = operation_item(&meta, body);
            self.queue(link, item, op.op().parents());
            self.relayed.insert(link);
        }
    }
}
