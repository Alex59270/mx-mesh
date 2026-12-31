//! Écritures retirées gardées à part : reçues parce qu'une écriture en attente les cite, elles
//! n'entrent au journal qu'avec elle.

use alloc::vec::Vec;

use mx_core::{
    DataClass, EntityName, Envelope, OpId, Operation, ParentPrefix, Priority, VerifiedOp,
};
use mx_crdt::validate_payload;
use mx_ports::{AccessPolicy, CustodyPolicy, Reconciler, Scheduler, Signer, Store, StoreError};
use mx_registry::{Registry, RESERVED_CELL};

use super::cut_parents::{climb, cut_parents_of, is_cut};
use super::{Engine, EngineError, Ingestion, LinkId, ParentCheck, Refusal, Uncommitted};
use crate::frame::FrameBody;
use crate::parents::ParentRequestEmission;

/// Places de la réserve, partagées entre les voisins.
const PLACES: usize = 12;

/// Réserve bornée des retirées, distincte des tampons d'attente, dans l'ordre d'arrivée, avec le
/// voisin qui les a données : pleine, elle évince la plus ancienne du voisin qui en détient le
/// plus.
#[derive(Debug, Default)]
pub(crate) struct Aside(Vec<(LinkId, VerifiedOp)>);

/// Ce qui sépare des parents cités du journal.
#[derive(Debug, Default)]
pub(crate) struct Under {
    /// Retirées à ranger, chacune après ses parents.
    pub(crate) chain: Vec<OpId>,
    /// Parents ni au journal ni dans la réserve.
    pub(crate) missing: Vec<OpId>,
    /// Une écriture citée, au journal ou gardée, qui n'est pas de l'entité.
    pub(crate) foreign: Option<OpId>,
}

impl Aside {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn get(&self, id: &OpId) -> Option<&VerifiedOp> {
        self.0.iter().map(|(_, op)| op).find(|op| op.id() == *id)
    }

    /// Sans effet si `op` y est déjà.
    #[inline(never)]
    pub(crate) fn keep(&mut self, op: VerifiedOp, from: LinkId) {
        if self.get(&op.id()).is_some() {
            return;
        }
        if self.0.len() >= PLACES {
            self.evict_for(from);
        }
        self.0.push((from, op));
    }

    /// Ôte la plus ancienne retirée du voisin qui en détient le plus, `incoming` comptant celle
    /// qui arrive ; à égalité, lui d'abord.
    fn evict_for(&mut self, incoming: LinkId) {
        let load = |peer: LinkId| {
            let mut count = usize::from(peer == incoming);
            for (link, _) in &self.0 {
                count = count.saturating_add(usize::from(*link == peer));
            }
            count
        };
        let mut at = None;
        let mut heaviest = 0;
        for (rank, (link, _)) in self.0.iter().enumerate() {
            let count = load(*link);
            if count > heaviest || (count == heaviest && *link == incoming) {
                // À charge égale, la première de `incoming` passe devant, et le reste.
                let held = at.and_then(|at: usize| self.0.get(at));
                if count > heaviest || held.is_none_or(|(held, _)| *held != incoming) {
                    at = Some(rank);
                    heaviest = count;
                }
            }
        }
        if let Some(at) = at {
            self.0.remove(at);
        }
    }

    pub(crate) fn take(&mut self, id: &OpId) -> Option<VerifiedOp> {
        let at = self.0.iter().position(|(_, op)| op.id() == *id)?;
        Some(self.0.remove(at).1)
    }

    /// Vrai si l'une des retirées cite `id`.
    pub(crate) fn cites(&self, id: &OpId) -> bool {
        for (_, op) in &self.0 {
            if op.op().parents().contains(id) {
                return true;
            }
        }
        false
    }

    /// Ajoute à `into` les retirées de préfixe `prefix` qu'il ne porte pas.
    pub(crate) fn matching(&self, prefix: ParentPrefix, into: &mut Vec<OpId>) {
        for (_, op) in &self.0 {
            let id = op.id();
            if id.prefix() == prefix && !into.contains(&id) {
                into.push(id);
            }
        }
    }

    /// Descend de `parents`, cités par une écriture de `entity`, à travers la réserve jusqu'au
    /// journal. Une retirée qui ne l'est plus compte comme manquante.
    ///
    /// # Errors
    ///
    /// Une lecture du journal en échec.
    #[inline(never)]
    pub(crate) fn under<S: Store>(
        &self,
        store: &S,
        registry: &Registry,
        entity: &EntityName,
        parents: &[OpId],
    ) -> Result<Under, StoreError> {
        let mut under = Under::default();
        let mut seen = Vec::new();
        // Une retirée passe deux fois : pour mettre ses parents, puis pour entrer dans la chaîne.
        let mut stack = Vec::new();
        for id in parents.iter().rev() {
            stack.push((*id, false));
        }
        while let Some((id, parents_done)) = stack.pop() {
            if parents_done {
                under.chain.push(id);
                continue;
            }
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            let kept = match store.get(&id)? {
                Some(held) => {
                    if held.op().id() != entity {
                        under.foreign = Some(id);
                    }
                    continue;
                }
                None => self.get(&id).filter(|kept| is_cut(registry, kept.op())),
            };
            let Some(kept) = kept else {
                under.missing.push(id);
                continue;
            };
            if kept.op().id() != entity {
                under.foreign = Some(id);
            }
            stack.push((id, true));
            for parent in kept.op().parents().iter().rev() {
                stack.push((*parent, false));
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
    #[inline(never)]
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
        let entity = op.id().clone();
        let priority = op.priority();
        self.aside.keep(verified, origin);
        // Redemandé à chaque réception : la relance de l'écriture en attente ne demande que son
        // parent direct.
        let under = self
            .aside
            .under(&self.store, &self.registry, &entity, &parents)?;
        let missing = under.missing;
        if !missing.is_empty() {
            self.request_parents(&missing, priority, origin)?;
        }
        Ok(Ingestion::KeptAside(id))
    }

    fn request_parents(
        &mut self,
        missing: &[OpId],
        priority: Priority,
        link: LinkId,
    ) -> Result<(), EngineError> {
        if let Some(request) = self.parents_request(missing, priority, link)? {
            self.enqueue_request(ParentRequestEmission { to: link, request });
        }
        Ok(())
    }

    /// Juge les parents de `op`, dont `missing` ne sont pas au journal, d'après la réserve.
    #[inline(never)]
    pub(super) fn check_aside(
        &self,
        op: &Operation,
        missing: Vec<OpId>,
    ) -> Result<ParentCheck, EngineError> {
        let under = self
            .aside
            .under(&self.store, &self.registry, op.id(), op.parents())?;
        if !under.missing.is_empty() {
            return Ok(ParentCheck::Missing(missing));
        }
        if let Some(foreign) = under.foreign {
            return Ok(ParentCheck::Foreign(foreign));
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
    #[inline(never)]
    pub(super) fn range(&mut self, chain: Vec<OpId>) -> Result<(), EngineError> {
        for id in chain {
            let Some(cut) = self.aside.take(&id) else {
                continue;
            };
            let copy = cut.clone();
            // Parents, entité et plafond déjà jugés avec l'enfant : rien à revérifier.
            self.store.insert(cut)?;
            self.note_uncommitted(Uncommitted::State);
            self.note_inserted(&copy);
        }
        Ok(())
    }
}
