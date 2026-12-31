//! L'antichambre : les écritures retirées gardées à part. Reçues parce qu'une écriture en attente
//! les cite, elles n'entrent au journal qu'avec elle.

use alloc::vec::Vec;

use mx_core::{
    DataClass, EntityName, Envelope, Millis, OpId, Operation, ParentPrefix, Priority, VerifiedOp,
};
use mx_crdt::validate_payload;
use mx_ports::{AccessPolicy, CustodyPolicy, Reconciler, Scheduler, Signer, Store, StoreError};
use mx_registry::{Registry, RESERVED_CELL};

use super::cut_parents::{is_cut, MAX_CUT_PARENTS};
use super::{Engine, EngineError, Ingestion, LinkId, ParentCheck, Refusal, Uncommitted};
use crate::frame::FrameBody;
use crate::parents::ParentRequestEmission;
use crate::pending::Pending;

/// Places de l'antichambre hors mode feuille, partagées entre les voisins : huit d'entre eux y
/// tiennent chacun une chaîne entière.
const PLACES: usize = MAX_CUT_PARENTS.saturating_mul(8);

/// Places en mode feuille (`EngineConfig::leaf`, réglable dans toute classe) : une seule chaîne.
const LEAF_PLACES: usize = MAX_CUT_PARENTS;

/// Temps monotone pendant lequel, en mode feuille, le voisin servi garde la main.
const TURN: Millis = Millis(60_000);

/// Antichambre bornée ([`PLACES`], ou [`LEAF_PLACES`] en mode feuille), distincte des tampons
/// d'attente, dans l'ordre d'arrivée, avec le voisin qui a donné chaque retirée.
///
/// Pleine et hors mode feuille, elle ôte chez le voisin qui en détient le plus : d'abord ce
/// qu'aucune attente n'atteint, puis ce qui sert l'attente la plus récente, la dernière arrivée
/// d'abord. La plus ancienne attente finit ainsi sa chaîne avant les suivantes. Tant qu'aucun
/// voisin n'en détient plus qu'une chaîne ([`MAX_CUT_PARENTS`]), ce qu'aucune attente n'atteint
/// part d'abord, quel que soit le voisin.
///
/// En mode feuille, elle sert un voisin à la fois : ce qu'aucune attente n'atteint part d'abord,
/// puis ce qui vient d'un autre voisin, puis ce qui sert l'attente la plus récente, la dernière
/// arrivée d'abord. Le tour s'ouvre à la première retirée gardée, avant que la place ne manque.
/// Le voisin servi garde la main [`TURN`], et la perd dès qu'il ne détient plus rien. Elle passe
/// ensuite au suivant, à tour de rôle parmi ceux qui détiennent une retirée ou en donnent une ;
/// faute d'un autre, le servi la garde et la cède au premier autre qui donne. Le changement se
/// constate à la réception d'une retirée pas encore gardée. Rien de cela ne borne le temps au bout
/// duquel une chaîne entre.
#[derive(Debug, Default)]
pub(crate) struct Aside {
    kept: Vec<(LinkId, VerifiedOp)>,
    /// Le voisin servi en mode feuille, et depuis quand.
    turn: Option<(LinkId, Millis)>,
}

/// Ce qui sépare des parents cités du journal.
#[derive(Debug, Default)]
pub(crate) struct Under {
    /// Retirées à ranger, chacune après ses parents.
    pub(crate) chain: Vec<OpId>,
    /// Parents ni au journal ni dans l'antichambre.
    pub(crate) missing: Vec<OpId>,
    /// Une écriture citée, au journal ou gardée, qui n'est pas de l'entité.
    pub(crate) foreign: Option<OpId>,
    /// Retirées traversées, au journal ou gardées, chacune comptée une fois. Au-delà de
    /// [`MAX_CUT_PARENTS`], la descente s'est arrêtée et les autres champs sont incomplets.
    pub(crate) cut: usize,
}

impl Aside {
    pub(crate) fn get(&self, id: &OpId) -> Option<&VerifiedOp> {
        self.kept.iter().map(|(_, op)| op).find(|op| op.id() == *id)
    }

    /// Faux si `op` n'a pas de place : elle n'est alors pas gardée. `leaf_now` porte le temps
    /// monotone en mode feuille, et fixe les places et le choix de la retirée à ôter.
    pub(crate) fn keep(
        &mut self,
        op: VerifiedOp,
        from: LinkId,
        waiting: &Pending,
        leaf_now: Option<Millis>,
    ) -> bool {
        let id = op.id();
        if self.get(&id).is_some() {
            return true;
        }
        // Avant de garder `op` : un voisin servi qui n'a plus rien perd son tour, même s'il redonne.
        let served = leaf_now.map(|now| self.serve(from, now));
        self.kept.push((from, op));
        let places = if leaf_now.is_some() {
            LEAF_PLACES
        } else {
            PLACES
        };
        if self.kept.len() <= places {
            return true;
        }
        let ranks = self.ranks(waiting);
        let out = match served {
            Some(served) => self.victim_of_turn(&ranks, served),
            None => self.victim(&ranks, from),
        };
        out.is_none_or(|at| self.kept.remove(at).1.id() != id)
    }

    /// Le voisin servi au temps monotone `now`, quand `incoming` donne.
    fn serve(&mut self, incoming: LinkId, now: Millis) -> LinkId {
        let holds = |peer: LinkId| self.kept.iter().any(|(link, _)| *link == peer);
        if let Some((peer, since)) = self.turn {
            if holds(peer) && now.0.saturating_sub(since.0) <= TURN.0 {
                return peer;
            }
        }
        let last = self.turn.map(|(peer, _)| peer);
        let links = || self.kept.iter().map(|(link, _)| *link).chain([incoming]);
        let next = links().filter(|link| Some(*link) > last).min();
        let peer = next.or_else(|| links().min()).unwrap_or(incoming);
        // Repris faute d'un autre, il garde son échéance : le premier autre qui donne passe devant.
        let since = match self.turn {
            Some((served, since)) if served == peer && holds(peer) => since,
            _ => now,
        };
        self.turn = Some((peer, since));
        peer
    }

    /// Le rang de la plus ancienne attente que chaque retirée sert, à travers les autres ;
    /// `usize::MAX` pour celle qu'aucune n'atteint.
    fn ranks(&self, waiting: &Pending) -> Vec<usize> {
        let ids: Vec<OpId> = self.kept.iter().map(|(_, op)| op.id()).collect();
        let mut ranks = waiting.cited_ranks(&ids);
        // De la plus ancienne attente à la plus récente : chaque retirée transmet son rang à ses
        // parents une seule fois.
        let mut passed = Vec::new();
        passed.resize(ids.len(), false);
        while let Some(at) = (0..ids.len())
            .filter(|at| passed.get(*at) == Some(&false))
            .min_by_key(|at| ranks.get(*at))
        {
            if let Some(passed) = passed.get_mut(at) {
                *passed = true;
            }
            let rank = ranks.get(at).copied().unwrap_or(usize::MAX);
            let Some((_, op)) = self.kept.get(at) else {
                break;
            };
            for parent in op.op().parents() {
                let below = ids.iter().position(|id| id == parent);
                if let Some(below) = below.and_then(|below| ranks.get_mut(below)) {
                    *below = rank.min(*below);
                }
            }
        }
        ranks
    }

    /// La retirée à ôter en mode feuille, celle qui arrive comprise.
    fn victim_of_turn(&self, ranks: &[usize], served: LinkId) -> Option<usize> {
        (self.kept.iter().zip(ranks).enumerate())
            .max_by_key(|(_, ((link, _), rank))| (**rank == usize::MAX, *link != served, **rank))
            .map(|(at, _)| at)
    }

    /// La retirée à ôter hors mode feuille, celle qui arrive de `incoming` comprise.
    fn victim(&self, ranks: &[usize], incoming: LinkId) -> Option<usize> {
        let load = |peer: LinkId| self.kept.iter().filter(|(link, _)| *link == peer).count();
        let heaviest = self.kept.iter().map(|(link, _)| load(*link)).max()?;
        // À égalité, le voisin qui donne d'abord, s'il détenait déjà une place ; sinon celui de la
        // plus ancienne retirée.
        let mine = load(incoming) == heaviest && heaviest > 1;
        let peer = if mine {
            incoming
        } else {
            self.kept
                .iter()
                .find(|(link, _)| load(*link) == heaviest)?
                .0
        };
        // Une retirée peut n'être atteinte par rien le temps que revienne la trame qui la cite.
        let unreached = heaviest <= MAX_CUT_PARENTS && ranks.contains(&usize::MAX);
        self.kept
            .iter()
            .zip(ranks)
            .enumerate()
            .filter(|(_, ((link, _), _))| unreached || *link == peer)
            .max_by_key(|(_, (_, rank))| **rank)
            .map(|(at, _)| at)
    }

    pub(crate) fn take(&mut self, id: &OpId) -> Option<VerifiedOp> {
        let at = self.kept.iter().position(|(_, op)| op.id() == *id)?;
        Some(self.kept.remove(at).1)
    }

    /// Vrai si l'une des retirées cite `id`.
    pub(crate) fn cites(&self, id: &OpId) -> bool {
        for (_, op) in &self.kept {
            if op.op().parents().contains(id) {
                return true;
            }
        }
        false
    }

    /// Ajoute à `into` les retirées de préfixe `prefix` qu'il ne porte pas.
    pub(crate) fn matching(&self, prefix: ParentPrefix, into: &mut Vec<OpId>) {
        for (_, op) in &self.kept {
            let id = op.id();
            if id.prefix() != prefix {
                continue;
            }
            if !into.contains(&id) {
                into.push(id);
            }
        }
    }

    /// Descend de `parents`, cités par une écriture de `entity`, à travers l'antichambre jusqu'au
    /// journal. Une retirée qui ne l'est plus compte comme manquante. S'arrête à la première
    /// retirée de trop.
    ///
    /// # Errors
    ///
    /// Une lecture du journal en échec.
    // Une seule copie en Flash pour ses trois appelants.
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
            let held = store.get(&id)?;
            let kept = match &held {
                Some(_) => None,
                None => self.get(&id).filter(|kept| is_cut(registry, kept.op())),
            };
            let Some(op) = held.as_ref().or(kept).map(VerifiedOp::op) else {
                under.missing.push(id);
                continue;
            };
            if op.id() != entity {
                under.foreign = Some(id);
                continue;
            }
            // La remontée s'arrête à une écriture qui n'est pas retirée.
            if !is_cut(registry, op) {
                continue;
            }
            under.cut = under.cut.saturating_add(1);
            if under.cut > MAX_CUT_PARENTS {
                break;
            }
            if kept.is_some() {
                stack.push((id, true));
            }
            for parent in op.parents().iter().rev() {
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
    /// cite, et que l'antichambre a une place pour elle. Sinon rend le refus.
    // Hors du cadre de pile de `ingest`.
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
            && (self.aside.cites(&id) || self.pending.cites(&id))
            && validate_payload(op.id(), op.payload()).is_ok();
        if !wanted {
            return Ok(Ingestion::Refused(refusal));
        }
        let parents = op.parents().to_vec();
        let entity = op.id().clone();
        let priority = op.priority();
        let leaf_now = self.config.leaf.then(|| self.guard.monotonic());
        if !self.aside.keep(verified, origin, &self.pending, leaf_now) {
            return Ok(Ingestion::Refused(refusal));
        }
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

    /// Juge les parents de `op`, dont `missing` ne sont pas au journal, d'après l'antichambre.
    pub(super) fn check_aside(
        &self,
        op: &Operation,
        missing: Vec<OpId>,
    ) -> Result<ParentCheck, EngineError> {
        // Un parent direct absent des deux : elle l'attend, sans descendre.
        if !missing.iter().all(|id| self.aside.get(id).is_some()) {
            return Ok(ParentCheck::Missing(missing));
        }
        let under = self
            .aside
            .under(&self.store, &self.registry, op.id(), op.parents())?;
        // Un voisin peut avoir donné plus de retirées qu'un nœud n'en redonne.
        if under.cut > MAX_CUT_PARENTS {
            return Ok(ParentCheck::TooManyCut);
        }
        if !under.missing.is_empty() {
            return Ok(ParentCheck::Missing(missing));
        }
        Ok(match under.foreign {
            Some(foreign) => ParentCheck::Foreign(foreign),
            None => ParentCheck::Held {
                cut_parent: true,
                aside: under.chain,
            },
        })
    }

    /// Range au journal les retirées `chain`, prises à l'antichambre. Ni garde, ni relais, ni
    /// fusion, ni alerte, ni horloge. Une erreur de stockage au milieu laisse au journal des
    /// retirées sans enfant, que la façade ne valide pas et qu'une nouvelle livraison complète.
    // Hors du cadre de pile de `ingest`.
    #[inline(never)]
    pub(super) fn store_cut(&mut self, chain: Vec<OpId>) -> Result<(), EngineError> {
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
