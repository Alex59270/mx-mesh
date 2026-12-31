//! Écritures retirées gardées à part : reçues parce qu'une écriture en attente les cite, elles
//! n'entrent au journal qu'avec elle.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use mx_core::{DataClass, Envelope, OpId, Operation, ParentPrefix, Priority, VerifiedOp};
use mx_crdt::validate_payload;
use mx_ports::{AccessPolicy, CustodyPolicy, Reconciler, Scheduler, Signer, Store, StoreError};
use mx_registry::RESERVED_CELL;

use super::cut_parents::{climb, cut_parents_of, is_cut};
use super::{Engine, EngineError, Ingestion, LinkId, ParentCheck, Refusal, Uncommitted};
use crate::frame::{encode_parents_request_body, FrameBody, ParentsRequest, MAX_REQUEST_REFS};
use crate::parents::{ParentRequest, ParentRequestEmission};
use crate::pending::Buffer;

/// Places de la réserve, partagées entre les voisins.
const PLACES: NonZeroUsize = match NonZeroUsize::new(12) {
    Some(places) => places,
    None => NonZeroUsize::MIN,
};

#[derive(Debug)]
struct Kept {
    op: VerifiedOp,
    from: LinkId,
}

/// Réserve bornée des retirées, distincte des tampons d'attente : pleine, elle évince la plus
/// ancienne du voisin qui en détient le plus.
#[derive(Debug)]
pub(crate) struct Aside(Buffer<OpId, Kept>);

/// Ce qui sépare des parents cités du journal.
#[derive(Debug, Default)]
pub(crate) struct Under {
    /// Retirées à ranger, chacune après ses parents.
    pub(crate) chain: Vec<OpId>,
    /// Parents ni au journal ni dans la réserve.
    pub(crate) missing: Vec<OpId>,
}

impl Aside {
    pub(crate) fn new() -> Self {
        Self(Buffer::new(PLACES))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.len() == 0
    }

    pub(crate) fn get(&self, id: &OpId) -> Option<&VerifiedOp> {
        self.0.get(id).map(|kept| &kept.op)
    }

    /// Sans effet si `op` y est déjà.
    pub(crate) fn keep(&mut self, op: VerifiedOp, from: LinkId) {
        self.0
            .insert_fair(op.id(), Kept { op, from }, |kept| kept.from);
    }

    pub(crate) fn take(&mut self, id: &OpId) -> Option<VerifiedOp> {
        self.0.remove(id).map(|kept| kept.op)
    }

    /// Vrai si l'une des retirées cite `id`.
    pub(crate) fn cites(&self, id: &OpId) -> bool {
        self.0
            .iter()
            .any(|(_, kept)| kept.op.op().parents().contains(id))
    }

    pub(crate) fn matching(&self, prefix: ParentPrefix) -> impl Iterator<Item = OpId> + '_ {
        self.0
            .iter()
            .map(|(id, _)| *id)
            .filter(move |id| id.prefix() == prefix)
    }

    /// Descend de `parents` à travers la réserve jusqu'au journal. `still_cut` écarte une
    /// écriture qui n'est plus retirée : elle compte alors comme manquante.
    ///
    /// # Errors
    ///
    /// Une lecture du journal en échec.
    pub(crate) fn under<S: Store>(
        &self,
        store: &S,
        parents: &[OpId],
        still_cut: impl Fn(&VerifiedOp) -> bool,
    ) -> Result<Under, StoreError> {
        let mut under = Under::default();
        let mut seen = BTreeSet::new();
        // Une retirée passe deux fois : pour mettre ses parents, puis pour entrer dans la chaîne.
        let mut stack: Vec<(OpId, bool)> = parents.iter().rev().map(|id| (*id, false)).collect();
        while let Some((id, parents_done)) = stack.pop() {
            if parents_done {
                under.chain.push(id);
                continue;
            }
            if !seen.insert(id) || store.get(&id)?.is_some() {
                continue;
            }
            match self.get(&id).filter(|op| still_cut(op)) {
                Some(op) => {
                    stack.push((id, true));
                    stack.extend(
                        op.op()
                            .parents()
                            .iter()
                            .rev()
                            .map(|parent| (*parent, false)),
                    );
                }
                None => under.missing.push(id),
            }
        }
        Ok(under)
    }
}

/// Vrai si la trame en attente `body` cite `id` comme parent.
pub(crate) fn body_cites(body: &FrameBody, id: &OpId) -> bool {
    let prefix = id.prefix();
    match body {
        FrameBody::Envelope(Envelope::Unit { op, .. } | Envelope::BatchProof { op, .. }) => {
            op.parents().contains(id)
        }
        FrameBody::Envelope(Envelope::Batch { ops, .. }) => {
            ops.iter().any(|op| op.parents().contains(id))
        }
        FrameBody::CompressedUnit(unit) => unit.parents().contains(&prefix),
        FrameBody::CompressedProof(proof) => proof.entry().parents().contains(&prefix),
        FrameBody::CompressedBatch(batch) => batch
            .entries()
            .iter()
            .any(|entry| entry.parents().contains(&prefix)),
        FrameBody::ParentsRequest(_)
        | FrameBody::CustodyAck(_)
        | FrameBody::NameHint(_)
        | FrameBody::RegistryFingerprint(_)
        | FrameBody::Sync(_)
        | FrameBody::Composite(_) => false,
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
    /// Garde à part `verified`, refusée pour `refusal`, si c'est un `state` retiré, au contenu
    /// valide, qu'une écriture en attente, une trame non vérifiée ou une autre retirée gardée
    /// cite. Sinon rend le refus.
    pub(super) fn keep_aside(
        &mut self,
        verified: VerifiedOp,
        refusal: Refusal,
        origin: LinkId,
    ) -> Result<Ingestion, EngineError> {
        let op = verified.op();
        let id = verified.id();
        let wanted = matches!(refusal, Refusal::Unauthorized { .. })
            && op.class() == DataClass::State
            && op.id().cell() != RESERVED_CELL
            && self.is_cut_write(op)
            && self.store.get(&id)?.is_none()
            && (self.pending.cites(&id) || self.aside.cites(&id))
            && validate_payload(op.id(), op.payload()).is_ok();
        if !wanted {
            return Ok(Ingestion::Refused(refusal));
        }
        let parents = op.parents().to_vec();
        let priority = op.priority();
        self.aside.keep(verified, origin);
        // Redemandé à chaque réception : la relance de l'écriture en attente ne demande que son
        // parent direct.
        let registry = &self.registry;
        let still_cut = |kept: &VerifiedOp| is_cut(registry, kept.op());
        let missing = self.aside.under(&self.store, &parents, still_cut)?.missing;
        if !missing.is_empty() {
            let request = self.parents_request(&missing, priority, origin)?;
            self.enqueue_request(ParentRequestEmission {
                to: origin,
                request,
            });
        }
        Ok(Ingestion::KeptAside(id))
    }

    /// Demande des parents `missing`, au plus [`MAX_REQUEST_REFS`].
    pub(super) fn parents_request(
        &self,
        missing: &[OpId],
        priority: Priority,
        link: LinkId,
    ) -> Result<ParentRequest, EngineError> {
        let prefixes = missing.iter().take(MAX_REQUEST_REFS).map(OpId::prefix);
        let request = ParentsRequest::new(prefixes.collect(), Vec::new())?;
        Ok(ParentRequest {
            bytes: encode_parents_request_body(&request, self.budget_of(link))?,
            priority,
        })
    }

    /// Juge les parents de `op`, dont `missing` ne sont pas au journal, d'après la réserve.
    pub(super) fn check_aside(
        &self,
        op: &Operation,
        missing: Vec<OpId>,
    ) -> Result<ParentCheck, EngineError> {
        let still_cut = |kept: &VerifiedOp| self.is_cut_write(kept.op());
        let under = self.aside.under(&self.store, op.parents(), still_cut)?;
        if !under.missing.is_empty() {
            return Ok(ParentCheck::Missing(missing));
        }
        for id in &under.chain {
            let Some(kept) = self.aside.get(id) else {
                continue;
            };
            if kept.op().id() != op.id() {
                return Ok(ParentCheck::Foreign(*id));
            }
            for parent in kept.op().parents() {
                let held = self.store.get(parent)?;
                if held.is_some_and(|held| held.op().id() != op.id()) {
                    return Ok(ParentCheck::Foreign(*parent));
                }
            }
        }
        // Un voisin peut avoir donné plus de retirées qu'un nœud n'en redonne.
        let too_many = climb(op.parents(), |id| match self.aside.get(id) {
            Some(kept) if under.chain.contains(id) => Ok(Some(kept.op().parents().to_vec())),
            _ => cut_parents_of(&self.store, &self.registry, id),
        })?;
        Ok(if too_many {
            ParentCheck::TooManyCut
        } else {
            ParentCheck::Held {
                cut_parent: true,
                aside: under.chain,
            }
        })
    }

    /// Range au journal les retirées `chain`, prises à la réserve. Ni garde, ni relais, ni
    /// fusion, ni alerte, ni horloge.
    pub(super) fn range(&mut self, chain: Vec<OpId>) -> Result<(), EngineError> {
        for id in chain {
            let Some(cut) = self.aside.take(&id) else {
                continue;
            };
            let copy = cut.clone();
            mx_dag::insert(&mut self.store, cut)?;
            self.note_uncommitted(Uncommitted::State);
            self.note_inserted(&copy);
        }
        Ok(())
    }
}
