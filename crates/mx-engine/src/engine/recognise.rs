//! Reconnaître, à son seul `OpId`, une opération `_mx` déjà appliquée : elle n'est pas vérifiée
//! de nouveau.

use alloc::vec::Vec;

use mx_core::{Envelope, Hlc, NameRef, OpId, UnixMillis, VerifiedOp};
use mx_crypto::{op_id, recognise_compressed, recognise_compressed_proof};
use mx_ports::{AccessPolicy, CustodyPolicy, Reconciler, Scheduler, Signer, Store};

use super::{member_of, op_meta, Action, Engine, EngineError, Ingestion, LinkId, RESERVED_CELL};
use crate::frame::FrameBody;
use crate::resolver::EngineResolver;

/// Coût d'une reconnaissance, en millièmes de jeton de vérification : un seizième.
const RECOGNITION_MILLIS: u64 = 62;

/// La copie du journal d'une opération reçue, jamais la copie reçue, et l'horloge que sa
/// réception donne.
pub(super) struct Known {
    held: VerifiedOp,
    clock: Hlc,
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
    /// Vrai si `item` peut désigner une opération du registre et que la part de `from` paie
    /// l'essai. Ne lit pas le journal.
    pub(super) fn may_recognise(&mut self, item: &FrameBody, from: LinkId) -> bool {
        let reserved = |name: &NameRef| match name {
            NameRef::Full(name) => name.cell() == RESERVED_CELL,
            NameRef::Short(short) => self
                .names
                .name_candidates(*short)
                .iter()
                .any(|name| name.cell() == RESERVED_CELL),
        };
        let candidate = match item {
            FrameBody::Envelope(Envelope::Unit { op, .. } | Envelope::BatchProof { op, .. }) => {
                op.id().cell() == RESERVED_CELL
            }
            FrameBody::CompressedUnit(unit) => reserved(unit.name()),
            FrameBody::CompressedProof(proof) => reserved(proof.entry().name()),
            _ => false,
        };
        if !candidate {
            return false;
        }
        let member = member_of(&self.schedulers, from);
        self.verifs
            .as_mut()
            .is_none_or(|bucket| bucket.has_millis(member, RECOGNITION_MILLIS))
    }

    pub(super) fn pay_recognition(&mut self, from: LinkId) {
        let member = member_of(&self.schedulers, from);
        if let Some(bucket) = self.verifs.as_mut() {
            bucket.spend_millis(member, RECOGNITION_MILLIS);
        }
    }

    /// Reçoit `item` comme l'opération déjà appliquée qu'il désigne, la part de `from` payée ;
    /// `None` s'il n'en désigne aucune. Hors ligne : la trame de la réception n'a pas à porter
    /// l'opération relue.
    #[inline(never)]
    pub(super) fn take_known(
        &mut self,
        item: &FrameBody,
        from: LinkId,
        now: UnixMillis,
        actions: &mut Vec<Action>,
    ) -> Result<Option<Ingestion>, EngineError> {
        let Some(known) = self.recognise(item, now)? else {
            return Ok(None);
        };
        self.pay_recognition(from);
        self.accept_known(known, from, now, actions).map(Some)
    }

    /// L'opération du journal que `item` désigne, si le registre l'a déjà appliquée et que son
    /// admission passe encore. Une opération que le journal tient sans que le registre l'ait
    /// suit le chemin complet, qui la lui donne.
    fn recognise(
        &self,
        item: &FrameBody,
        now: UnixMillis,
    ) -> Result<Option<Known>, EngineError> {
        // Un journal illisible laisse la trame au chemin complet, qui dit la panne.
        let held = |id: OpId| Ok(self.store.get(&id).ok().flatten());
        let reserved = |name: &mx_core::EntityName| name.cell() == RESERVED_CELL;
        let resolver = EngineResolver::new(&self.names, &self.registry, &self.store, &self.aside);
        let tries = self.config.admission.max_resolution_tries.get();
        let found = match item {
            FrameBody::Envelope(Envelope::Unit { op, .. } | Envelope::BatchProof { op, .. }) => {
                held(op_id(op))?
            }
            FrameBody::CompressedUnit(unit) => {
                recognise_compressed(unit, &resolver, tries, reserved, held)?
            }
            FrameBody::CompressedProof(proof) => {
                recognise_compressed_proof(proof, &resolver, tries, reserved, held)?
            }
            _ => None,
        };
        Ok(found.and_then(|held| {
            let admitted = self.admit(&held, now).ok()?;
            let applied = admitted
                .registry
                .is_some_and(|update| self.registry.holds(&update));
            applied.then_some(Known {
                held,
                clock: admitted.clock,
            })
        }))
    }

    /// Ce que la réception d'une opération déjà appliquée change encore : l'horloge, la garde et
    /// le dictionnaire de noms. Rien n'est relayé ni recalculé.
    fn accept_known(
        &mut self,
        known: Known,
        from: LinkId,
        now: UnixMillis,
        actions: &mut Vec<Action>,
    ) -> Result<Ingestion, EngineError> {
        let Known { held, clock } = known;
        self.observe_peer_clock(&held, now, actions);
        self.clock = clock;
        let meta = op_meta(&held, held.to_envelope().encode().len());
        self.offer_custody(&meta, from, now);
        self.names.learn(held.op().id(), now);
        Ok(Ingestion::AlreadyPresent(held.id()))
    }
}
