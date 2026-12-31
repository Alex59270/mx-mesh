//! Écritures `state` posées sur des écritures qu'un horizon de révocation retire : ce que le nœud
//! cite comme parents, et ce qu'il bloque.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;
use core::convert::Infallible;
use core::num::NonZeroUsize;

use mx_core::{DataClass, EntityName, OpId, Operation, PublicKey, VerifiedOp};
use mx_crdt::Mutation;
use mx_ports::{AccessPolicy, CustodyPolicy, Reconciler, Scheduler, Signer, Store, StoreError};
use mx_registry::Registry;

use super::{Action, Engine, EngineError, LinkId, RESERVED_CELL};
use crate::merge::{Effect, Target};

/// Nombre d'écritures retirées au-delà duquel une écriture est bloquée.
pub(super) const MAX_CUT_PARENTS: usize = 12;

/// Compte les écritures retirées d'une entité pendant qu'un recalcul les lit.
#[derive(Debug)]
pub(crate) struct CutCount {
    /// Faux pour une entité où rien ne peut être bloqué.
    counted: bool,
    cut: usize,
    /// Les écritures lues que la valeur écarte : avec celles qu'elle garde, l'historique entier.
    refused: Vec<(OpId, Node)>,
}

impl CutCount {
    pub(crate) fn new(entity: &EntityName) -> Self {
        Self {
            counted: has_lineage(entity),
            cut: 0,
            refused: Vec::new(),
        }
    }

    /// À appeler pour chaque écriture que la valeur écarte, en plus de [`Self::see`].
    pub(crate) fn refuse(&mut self, registry: &Registry, id: OpId, op: &Operation) {
        if self.counted {
            self.refused.push((id, Node::of(registry, op)));
        }
    }

    /// Les écritures bloquées de l'entité, sans relire le journal. `held` : les écritures
    /// lues que la valeur garde.
    pub(crate) fn blocked<'a>(
        &mut self,
        registry: &Registry,
        held: impl Iterator<Item = &'a VerifiedOp>,
    ) -> BTreeSet<OpId> {
        if !self.may_block() {
            return BTreeSet::new();
        }
        let mut nodes = core::mem::take(&mut self.refused);
        nodes.extend(held.map(|op| (op.id(), Node::of(registry, op.op()))));
        mx_core::ordered::sort_unstable_by_key(&mut nodes, |(id, _)| *id);
        Lineage(nodes).blocked()
    }

    /// À appeler une fois par écriture de l'entité, qu'elle soit écartée ensuite ou non.
    pub(crate) fn see(&mut self, registry: &Registry, op: &Operation) {
        if self.counted && is_cut(registry, op) {
            self.cut = self.cut.saturating_add(1);
        }
    }

    /// Vrai si l'entité, d'après les écritures retirées vues, peut en porter une bloquée.
    pub(crate) fn may_block(&self) -> bool {
        self.cut > MAX_CUT_PARENTS
    }
}

/// Taille d'une page de noms d'entités lue au démarrage.
const BOOT_PAGE: usize = 16;

/// Ce que le moteur retient pour annoncer les écritures bloquées.
#[derive(Debug, Default)]
pub(super) struct Blocks {
    /// Entités où un blocage reste à annoncer.
    unchecked: BTreeSet<EntityName>,
    /// Écritures bloquées et non retirées, par entité, triées par nom. Des listes à la taille
    /// exacte : un ensemble en arbre coûte un nœud entier par entité, trop pour la petite carte.
    blocked: Vec<(EntityName, Ids)>,
    /// `blocked` peut manquer une écriture : sa borne a été atteinte, ou un recalcul a échoué.
    /// Jusqu'au redémarrage, une écriture qu'elle ne porte pas se relit au journal.
    /// Limite : liste des bloquées pleine, une réception peut relire l'historique, jusqu'au
    /// redémarrage.
    pub(super) incomplete: bool,
    /// Écritures annoncées depuis le démarrage.
    /// Limite : aucune borne propre, un identifiant de plus par écriture bloquée jusqu'au
    /// redémarrage.
    reported: BTreeSet<OpId>,
    /// Avis qu'aucune sortie réussie n'a encore rendus.
    notices: Vec<Action>,
}

impl Blocks {
    /// À appeler à chaque changement du registre : un enrôlement peut rendre une écriture non
    /// bloquée, et le recalcul ne signale pas une entité retombée sous le seuil. Les entités
    /// listées sont donc à relire.
    pub(super) fn recheck_listed(&mut self) {
        let listed = self.blocked.iter().map(|(entity, _)| entity.clone());
        self.unchecked.extend(listed);
    }

    pub(super) fn take_notices(&mut self) -> Vec<Action> {
        core::mem::take(&mut self.notices)
    }

    fn find(&self, entity: &EntityName) -> Result<usize, usize> {
        self.blocked.binary_search_by(|(name, _)| name.cmp(entity))
    }

    /// Met en attente l'avis de `op`, bloquée sur `entity`, s'il ne l'a pas été depuis le
    /// démarrage.
    fn report(&mut self, entity: &EntityName, op: &VerifiedOp) {
        if self.reported.insert(op.id()) {
            self.notices.push(Action::WriteBlocked {
                entity: entity.clone(),
                op: op.id(),
                author: op.op().author(),
            });
        }
    }

    fn listed(&self, entity: &EntityName) -> Option<&Ids> {
        let at = self.find(entity).ok()?;
        self.blocked.get(at).map(|(_, ids)| ids)
    }

    /// Remplace les bloquées de `entity` par `ids`, triée. Au-delà de `limit` identifiants, toutes
    /// entités confondues, aucune n'est gardée pour elle et la liste devient incomplète.
    fn set_blocked(&mut self, entity: &EntityName, ids: Vec<OpId>, limit: usize) {
        if let Ok(at) = self.find(entity) {
            self.blocked.remove(at);
            self.blocked.shrink_to_fit();
        }
        if ids.is_empty() {
            return;
        }
        let held: usize = self.blocked.iter().map(|(_, held)| held.len()).sum();
        if held.saturating_add(ids.len()) > limit {
            self.incomplete = true;
            return;
        }
        if let Err(at) = self.find(entity) {
            self.blocked.reserve_exact(1);
            self.blocked.insert(at, (entity.clone(), Ids::exact(ids)));
        }
    }
}

/// Entités retenues sans [`super::EngineConfig::state_cache_capacity`].
const DEFAULT_RETAINED_ENTITIES: usize = 1024;

/// Identifiants retenus par place d'entité, toutes entités confondues. À 8 places, les 128
/// identifiants prennent jusqu'à 13 Ko environ sur un Cortex-M4F.
const RETAINED_IDS_PER_ENTITY: usize = 16;

/// Identifiants triés, sans doublon ni réserve.
#[derive(Debug, Default)]
struct Ids(Vec<OpId>);

impl Ids {
    fn exact(mut sorted: Vec<OpId>) -> Self {
        sorted.shrink_to_fit();
        Self(sorted)
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn iter(&self) -> core::slice::Iter<'_, OpId> {
        self.0.iter()
    }

    fn contains(&self, id: &OpId) -> bool {
        self.0.binary_search(id).is_ok()
    }

    fn insert(&mut self, id: OpId) {
        if let Err(at) = self.0.binary_search(&id) {
            self.0.reserve_exact(1);
            self.0.insert(at, id);
        }
    }

    fn remove(&mut self, id: &OpId) -> bool {
        let Ok(at) = self.0.binary_search(id) else {
            return false;
        };
        self.0.remove(at);
        self.0.shrink_to_fit();
        true
    }
}

/// Ce que le moteur retient de l'historique d'une entité, une révocation connue.
#[derive(Debug)]
enum Known {
    /// Aucune écriture retirée : les têtes du journal sont à citer.
    Uncut,
    /// Au moins une écriture retirée.
    Cut {
        blocked: Ids,
        /// Les écritures à citer.
        citable: Ids,
    },
}

impl Known {
    fn ids(&self) -> usize {
        match self {
            Self::Uncut => 0,
            Self::Cut { blocked, citable } => blocked.len().saturating_add(citable.len()),
        }
    }
}

/// Les entités retenues, les moins récemment servies oubliées d'abord. Une entité oubliée est
/// relue au journal quand une écriture locale, un avis ou un envoi en a besoin.
///
/// Limite : une entité neuve, les 1 024 places prises, décale la liste, environ 3 µs de plus
/// (mesuré sur hôte, indicatif).
#[derive(Debug)]
pub(super) struct Retained {
    /// Triée par nom ; chaque place porte la date de son dernier service. `None` : les listes sont
    /// sorties, et l'entité se relit tant qu'elles ne sont pas rendues.
    entities: Vec<(EntityName, u64, Option<Known>)>,
    ids: usize,
    tick: u64,
    max_entities: usize,
    /// Les écritures retirées à redonner des entités demandées depuis le début de l'événement,
    /// oubliées à chaque insertion, seule voie par laquelle le registre change en cours
    /// d'événement.
    given: Vec<(EntityName, Ids)>,
    /// La dernière entité servie dont les listes dépassent à elles seules la borne, jusqu'à la fin
    /// de l'événement.
    oversized: Option<(EntityName, Known)>,
}

impl Retained {
    pub(super) fn new(capacity: Option<NonZeroUsize>) -> Self {
        Self {
            entities: Vec::new(),
            given: Vec::new(),
            ids: 0,
            tick: 0,
            max_entities: capacity.map_or(DEFAULT_RETAINED_ENTITIES, NonZeroUsize::get),
            oversized: None,
        }
    }

    /// À appeler à chaque changement du registre.
    pub(super) fn forget(&mut self) {
        self.entities.clear();
        self.ids = 0;
        self.oversized = None;
    }

    pub(super) fn end_event(&mut self) {
        self.given = Vec::new();
        self.oversized = None;
    }

    fn find(&self, entity: &EntityName) -> Result<usize, usize> {
        self.entities
            .binary_search_by(|(name, _, _)| name.cmp(entity))
    }

    /// Sort les listes de `entity` ; sa place reste, à rendre par [`Self::keep`] ou à ôter par
    /// [`Self::drop_entity`].
    fn take(&mut self, entity: &EntityName) -> Option<Known> {
        if let Some((_, known)) = self.oversized.take_if(|(name, _)| name == entity) {
            return Some(known);
        }
        let at = self.find(entity).ok()?;
        let (_, _, slot) = self.entities.get_mut(at)?;
        let known = slot.take()?;
        self.ids = self.ids.saturating_sub(known.ids());
        Some(known)
    }

    fn remove(&mut self, at: usize) {
        let (_, _, known) = self.entities.remove(at);
        self.ids = self
            .ids
            .saturating_sub(known.map_or(0, |known| known.ids()));
    }

    fn drop_entity(&mut self, entity: &EntityName) {
        if let Ok(at) = self.find(entity) {
            self.remove(at);
        }
    }

    /// Retient `entity`, absente ou sortie par [`Self::take`]. Si ses listes dépassent à elles
    /// seules la borne, toutes les autres sont oubliées et elle n'est gardée que jusqu'à la fin de
    /// l'événement ; tant qu'elle l'est, aucune autre n'est retenue.
    fn keep(&mut self, entity: EntityName, known: Known) {
        let max_ids = self.max_entities.saturating_mul(RETAINED_IDS_PER_ENTITY);
        if known.ids() > max_ids {
            // Les listes des autres ne s'ajoutent pas aux siennes.
            self.entities.clear();
            self.ids = 0;
            self.oversized = Some((entity, known));
            return;
        }
        if self.oversized.is_some() {
            return;
        }
        let new = self.find(&entity).is_err();
        for _ in 0..self.entities.len() {
            if !((new && self.entities.len() >= self.max_entities)
                || self.ids.saturating_add(known.ids()) > max_ids)
            {
                break;
            }
            let others = self.entities.iter().enumerate();
            let oldest = others
                .filter(|(_, (name, _, _))| *name != entity)
                .min_by_key(|(_, (_, tick, _))| *tick);
            let Some((oldest, _)) = oldest else {
                break;
            };
            self.remove(oldest);
        }
        self.tick = self.tick.saturating_add(1);
        self.ids = self.ids.saturating_add(known.ids());
        match self.find(&entity) {
            Ok(at) => {
                if let Some(place) = self.entities.get_mut(at) {
                    place.1 = self.tick;
                    place.2 = Some(known);
                }
            }
            Err(at) => self.entities.insert(at, (entity, self.tick, Some(known))),
        }
    }
}

/// Remonte de `parents` à travers les écritures retirées, chacune comptée une fois.
/// `cut_parents` rend les parents d'une écriture retirée, et `None` pour une autre, où la remontée
/// s'arrête. Vrai, sans aller plus loin, dès que plus de [`MAX_CUT_PARENTS`] sont retirées.
fn climb<P: AsRef<[OpId]>, E>(
    parents: &[OpId],
    mut cut_parents: impl FnMut(&OpId) -> Result<Option<P>, E>,
) -> Result<bool, E> {
    let mut seen = BTreeSet::new();
    let mut stack = parents.to_vec();
    while let Some(id) = stack.pop() {
        if seen.contains(&id) {
            continue;
        }
        let Some(above) = cut_parents(&id)? else {
            continue;
        };
        seen.insert(id);
        if seen.len() > MAX_CUT_PARENTS {
            return Ok(true);
        }
        stack.extend_from_slice(above.as_ref());
    }
    Ok(false)
}

/// Les parents de l'écriture `id` du journal, si elle est retirée.
fn cut_parents_of<S: Store>(
    store: &S,
    registry: &Registry,
    id: &OpId,
) -> Result<Option<Vec<OpId>>, StoreError> {
    let held = store.get(id)?;
    Ok(held
        .filter(|held| is_cut(registry, held.op()))
        .map(|held| held.op().parents().to_vec()))
}

#[derive(Debug)]
struct Node {
    parents: Vec<OpId>,
    cut: bool,
}

impl Node {
    fn of(registry: &Registry, op: &Operation) -> Self {
        Self {
            parents: op.parents().to_vec(),
            cut: is_cut(registry, op),
        }
    }
}

/// Les écritures d'une entité au journal, triées par identifiant.
struct Lineage(Vec<(OpId, Node)>);

impl Lineage {
    /// `ids` est triée, comme la rend `entity_ops` : la recherche par dichotomie en dépend.
    fn read<S: Store>(store: &S, registry: &Registry, ids: Vec<OpId>) -> Result<Self, StoreError> {
        let mut nodes = Vec::new();
        for id in ids {
            if let Some(held) = store.get(&id)? {
                nodes.push((id, Node::of(registry, held.op())));
            }
        }
        Ok(Self(nodes))
    }

    fn get(&self, id: &OpId) -> Option<&Node> {
        let at = self.0.binary_search_by(|(held, _)| held.cmp(id)).ok()?;
        self.0.get(at).map(|(_, node)| node)
    }

    fn parents(&self, id: &OpId) -> &[OpId] {
        self.get(id).map_or(&[], |node| &node.parents)
    }

    fn too_far(&self, node: &Node) -> bool {
        let cut = |id: &OpId| {
            Ok::<_, Infallible>(
                self.get(id)
                    .filter(|node| node.cut)
                    .map(|node| &node.parents),
            )
        };
        climb(&node.parents, cut).unwrap_or_else(|never| match never {})
    }

    /// Les écritures trop loin des écritures non retirées, et toutes leurs descendantes.
    fn blocked(&self) -> BTreeSet<OpId> {
        let mut blocked = BTreeSet::new();
        let mut cut = self.0.iter().filter(|(_, node)| node.cut);
        if cut.nth(MAX_CUT_PARENTS).is_none() {
            return blocked;
        }
        // Chaque écriture est jugée après ses parents : elle passe une fois sur la pile pour les y
        // mettre, puis une fois pour être jugée.
        let mut judged = BTreeSet::new();
        let mut stack: Vec<(OpId, bool)> = self.0.iter().map(|(id, _)| (*id, false)).collect();
        while let Some((id, parents_judged)) = stack.pop() {
            let Some(node) = self.get(&id).filter(|_| !judged.contains(&id)) else {
                continue;
            };
            if !parents_judged {
                stack.push((id, true));
                stack.extend(node.parents.iter().map(|parent| (*parent, false)));
                continue;
            }
            if node.parents.iter().any(|parent| blocked.contains(parent))
                || (!node.cut && self.too_far(node))
            {
                blocked.insert(id);
            }
            judged.insert(id);
        }
        blocked
    }

    /// Les écritures retirées qu'atteint `from` à travers des écritures retirées seulement.
    fn cut_below(&self, from: &[OpId], reached: &mut BTreeSet<OpId>) {
        let mut stack = from.to_vec();
        while let Some(id) = stack.pop() {
            if let Some(node) = self.get(&id).filter(|node| node.cut) {
                if reached.insert(id) {
                    stack.extend_from_slice(&node.parents);
                }
            }
        }
    }

    /// Les écritures ni retirées ni bloquées dont aucune autre du même genre ne descend.
    fn citable(&self, blocked: &BTreeSet<OpId>) -> Vec<OpId> {
        let usable = |id: &OpId, node: &Node| !node.cut && !blocked.contains(id);
        let mut covered = BTreeSet::new();
        let mut stack: Vec<OpId> = self
            .0
            .iter()
            .filter(|(id, node)| usable(id, node))
            .flat_map(|(_, node)| node.parents.iter().copied())
            .collect();
        while let Some(id) = stack.pop() {
            if covered.insert(id) {
                stack.extend_from_slice(self.parents(&id));
            }
        }
        self.0
            .iter()
            .filter(|(id, node)| usable(id, node) && !covered.contains(id))
            .map(|(id, _)| *id)
            .collect()
    }
}

/// Vrai si la suppression `removal`, qui vise `removed`, est datée après l'ajout `add` et vise le
/// même élément.
fn erases(removed: &Target, removal: &Operation, add: &Operation) -> bool {
    removal.hlc() > add.hlc()
        && Mutation::decode(add.payload()).is_ok_and(|add| Effect::of(add).adds(removed))
}

/// Vrai pour un `state` hors de `_mx`, la seule sorte d'écriture qui peut être bloquée.
fn has_lineage(entity: &EntityName) -> bool {
    entity.class() == DataClass::State && entity.cell() != RESERVED_CELL
}

/// Vrai si une révocation retire `op`, un `state` hors de `_mx`. Une règle d'accès ou une
/// expiration seule ne retire pas.
pub(super) fn is_cut(registry: &Registry, op: &Operation) -> bool {
    registry.is_cut_by_revocation(&op.author(), op.hlc())
}

/// Lit les écritures de `entity` une à une, sans les garder ; n'en tient l'historique entier que
/// si l'une est retirée.
fn read_known<S: Store>(
    store: &S,
    registry: &Registry,
    entity: &EntityName,
) -> Result<Known, StoreError> {
    let ids = store.entity_ops(entity)?;
    for id in &ids {
        if store
            .get(id)?
            .is_some_and(|held| is_cut(registry, held.op()))
        {
            let lineage = Lineage::read(store, registry, ids)?;
            let blocked = lineage.blocked();
            return Ok(Known::Cut {
                citable: Ids::exact(lineage.citable(&blocked)),
                blocked: Ids::exact(blocked.into_iter().collect()),
            });
        }
    }
    Ok(Known::Uncut)
}

/// Vrai si `op`, d'après ses parents au journal, est bloquée. `blocked` et `citable` : ce que le
/// nœud retient de son entité.
fn blocked_over<S: Store>(
    store: &S,
    registry: &Registry,
    blocked: &Ids,
    citable: &Ids,
    op: &Operation,
) -> Result<bool, StoreError> {
    let parents = op.parents();
    let cut_parents = |id: &OpId| {
        if citable.contains(id) {
            return Ok(None);
        }
        cut_parents_of(store, registry, id)
    };
    Ok(parents.iter().any(|parent| blocked.contains(parent))
        || (!is_cut(registry, op) && climb(parents, cut_parents)?))
}

/// Tient `blocked` et `citable` à jour après l'insertion de `op`, dont aucune écriture au journal
/// ne descend encore.
fn follow<S: Store>(
    store: &S,
    registry: &Registry,
    blocked: &mut Ids,
    citable: &mut Ids,
    op: &VerifiedOp,
) -> Result<(), StoreError> {
    let cut = is_cut(registry, op.op());
    let parents = op.op().parents();
    if blocked_over(store, registry, blocked, citable, op.op())? {
        blocked.insert(op.id());
        return Ok(());
    }
    if cut {
        return Ok(());
    }
    // Les écritures à citer dont `op` descend sortent : elle les atteint directement, ou à travers
    // des écritures retirées. `op` n'étant pas bloquée, la remontée va à son terme.
    climb(parents, |id| {
        if citable.remove(id) {
            return Ok(None);
        }
        cut_parents_of(store, registry, id)
    })?;
    citable.insert(op.id());
    Ok(())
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
    fn knows_revocations(&self) -> bool {
        self.registry.revocations().next().is_some()
    }

    /// Vrai si une révocation retire `op`.
    pub(super) fn is_cut_write(&self, op: &Operation) -> bool {
        is_cut(&self.registry, op)
    }

    /// Borne de [`Blocks::blocked`] : autant d'identifiants que l'état retenu peut en porter.
    fn blocked_limit(&self) -> usize {
        self.config
            .state_cache_capacity
            .map_or(DEFAULT_RETAINED_ENTITIES, NonZeroUsize::get)
            .saturating_mul(RETAINED_IDS_PER_ENTITY)
    }

    /// Juge la seule écriture reçue d'après ses parents, sans lire l'historique. L'entité est à
    /// relire en entier si le journal ne le permet pas, ou si la liste est incomplète.
    pub(super) fn judge_received(&mut self, op: &VerifiedOp, cut_parent: bool) {
        let entity = op.op().id();
        if !has_lineage(entity) || !self.knows_revocations() {
            return;
        }
        // Aucun parent retiré : la liste répond seule, sans relire le journal.
        let parents = op.op().parents();
        let judged = if cut_parent {
            self.judge(entity, parents)
        } else {
            let known = self.blocks.listed(entity);
            Ok(known.is_some_and(|known| parents.iter().any(|id| known.contains(id))))
        };
        match judged {
            Ok(true) => {
                let id = op.id();
                let listed = self.blocks.listed(entity);
                let mut blocked: Vec<OpId> =
                    listed.map_or_else(Vec::new, |ids| ids.iter().copied().collect());
                if let Err(at) = blocked.binary_search(&id) {
                    blocked.insert(at, id);
                }
                let limit = self.blocked_limit();
                self.blocks.set_blocked(entity, blocked, limit);
                self.blocks.report(entity, op);
            }
            Ok(false) if !self.blocks.incomplete => {}
            Ok(false) | Err(_) => {
                self.blocks.unchecked.insert(entity.clone());
            }
        }
    }

    /// Vrai si une écriture non retirée, de parents `parents`, est bloquée : la remontée ne
    /// traverse que les écritures retirées.
    fn judge(&self, entity: &EntityName, parents: &[OpId]) -> Result<bool, StoreError> {
        let known = self.blocks.listed(entity);
        // `Err(None)` : une bloquée connue, qui arrête la remontée.
        let judged = climb(parents, |id| {
            if known.is_some_and(|known| known.contains(id)) {
                return Err(None);
            }
            cut_parents_of(&self.store, &self.registry, id).map_err(Some)
        });
        judged.or_else(|stop| stop.map_or(Ok(true), Err))
    }

    /// Note à annoncer les entités de `author`, sans lire leur historique.
    pub(super) fn check_authored(&mut self, author: &PublicKey) -> Result<(), StoreError> {
        let mut after: Option<EntityName> = None;
        loop {
            let page = self
                .store
                .entities_by_author_page(author, after.as_ref(), BOOT_PAGE)?;
            let Some(last) = page.last().cloned() else {
                return Ok(());
            };
            self.blocks
                .unchecked
                .extend(page.into_iter().filter(has_lineage));
            after = Some(last);
        }
    }

    /// Vrai si `op`, au journal, est bloquée. Le journal n'est lu que si la liste ne peut pas
    /// répondre : incomplète, entité à relire, ou recalcul de l'entité pas fini.
    /// Limite : pendant un recalcul étalé (`max_recalc_per_tick`, réglé à 8 par le seul profil
    /// class_0), au-delà des places retenues, chaque envoi relit l'historique de l'entité, jusqu'à
    /// la fin du recalcul, soit au plus (entités touchées / 8, arrondi au-dessus) passages.
    pub(super) fn is_blocked(&mut self, op: &VerifiedOp) -> Result<bool, StoreError> {
        let entity = op.op().id();
        if !has_lineage(entity) || !self.knows_revocations() {
            return Ok(false);
        }
        let listed = self.blocks.listed(entity);
        if listed.is_some_and(|listed| listed.contains(&op.id())) {
            return Ok(true);
        }
        if self.blocked_list_is_complete(entity) {
            return Ok(false);
        }
        let known = self.known(entity)?;
        let blocked = matches!(&known, Known::Cut { blocked, .. } if blocked.contains(&op.id()));
        self.retained.keep(entity.clone(), known);
        Ok(blocked)
    }

    /// Vrai si la liste des bloquées porte toutes celles de `entity` qui ne sont pas retirées.
    fn blocked_list_is_complete(&self, entity: &EntityName) -> bool {
        !self.blocks.incomplete
            && !self.blocks.unchecked.contains(entity)
            && !self.merged.blocks_may_be_stale(entity)
    }

    /// Vrai si `op`, au journal ou refusée avant d'y entrer, est bloquée : elle ne sert alors pas
    /// de moitié à une preuve d'équivoque. Contrairement à [`Self::is_blocked`], les
    /// écritures retirées qui descendent d'une bloquée comptent.
    pub(super) fn blocked_as_half(&mut self, op: &VerifiedOp) -> Result<bool, StoreError> {
        let entity = op.op().id();
        if !has_lineage(entity) || !self.knows_revocations() {
            return Ok(false);
        }
        let known = self.known(entity)?;
        let blocked = match &known {
            Known::Uncut => Ok(false),
            Known::Cut { blocked, citable } => {
                blocked_over(&self.store, &self.registry, blocked, citable, op.op())
            }
        };
        self.retained.keep(entity.clone(), known);
        blocked
    }

    /// Vrai si fusionner `op`, qui vient d'entrer au journal, ne suffit pas : elle efface
    /// un ajout bloqué déjà fusionné, ou elle est un ajout bloqué qu'une suppression déjà au
    /// journal peut effacer. L'entité est alors à relire. Rend aussi vrai quand le nœud ne peut
    /// pas le savoir.
    pub(super) fn needs_rereading(&self, op: &VerifiedOp) -> bool {
        let entity = op.op().id();
        if !has_lineage(entity) || !self.knows_revocations() {
            return false;
        }
        let complete = self.blocked_list_is_complete(entity);
        let listed = self.blocks.listed(entity);
        match Mutation::decode(op.op().payload()).map(Effect::of) {
            Ok(Effect::Adds(..)) => {
                !complete || listed.is_some_and(|listed| listed.contains(&op.id()))
            }
            Ok(Effect::Removes(removed)) => {
                !complete
                    || listed.is_some_and(|listed| {
                        listed.iter().any(|id| {
                            let held = self.store.get(id);
                            held.map_or(true, |held| {
                                held.is_some_and(|add| erases(&removed, op.op(), add.op()))
                            })
                        })
                    })
            }
            Ok(Effect::Neither) => false,
            Err(_) => true,
        }
    }

    /// Met en attente l'avis de chaque écriture non retirée et bloquée, pas encore annoncée, des
    /// entités de `unchecked`, et des entités recalculées qui portent assez d'écritures retirées
    /// pour en avoir une bloquée. Une erreur du journal garde les entités restantes pour l'appel
    /// suivant.
    pub(super) fn report_blocked(&mut self) -> Result<(), StoreError> {
        let recalculated = self.merged.take_recalculated();
        if !self.knows_revocations() {
            self.blocks.unchecked.clear();
            self.blocks.blocked.clear();
            self.blocks.incomplete = false;
            return Ok(());
        }
        self.blocks.unchecked.extend(recalculated);
        while let Some(entity) = self.blocks.unchecked.first().cloned() {
            let mut current = Vec::new();
            for id in self.blocked_of(&entity)? {
                let Some(held) = self.store.get(&id)? else {
                    continue;
                };
                if is_cut(&self.registry, held.op()) {
                    continue;
                }
                current.push(id);
                self.blocks.report(&entity, &held);
            }
            let limit = self.blocked_limit();
            self.blocks.set_blocked(&entity, current, limit);
            self.blocks.unchecked.pop_first();
        }
        Ok(())
    }

    /// Ce que le nœud retient de `entity`, à rendre à [`Retained::keep`]. Lit l'historique
    /// seulement si l'entité n'est pas retenue.
    fn known(&mut self, entity: &EntityName) -> Result<Known, StoreError> {
        match self.retained.take(entity) {
            Some(known) => Ok(known),
            None => read_known(&self.store, &self.registry, entity),
        }
    }

    /// Les écritures bloquées de `entity`, triées.
    fn blocked_of(&mut self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        let known = self.known(entity)?;
        let blocked = match &known {
            Known::Uncut => Vec::new(),
            Known::Cut { blocked, .. } => blocked.iter().copied().collect(),
        };
        self.retained.keep(entity.clone(), known);
        Ok(blocked)
    }

    /// Les écritures à citer sur `entity`, ou `None` si ce sont les têtes du journal.
    fn citable(&mut self, entity: &EntityName) -> Result<Option<Vec<OpId>>, StoreError> {
        let known = self.known(entity)?;
        let cited = match &known {
            Known::Uncut => None,
            Known::Cut { citable, .. } => Some(citable.iter().copied().collect()),
        };
        self.retained.keep(entity.clone(), known);
        Ok(cited)
    }

    /// À appeler dès qu'une écriture est entrée au journal. Une entité dont la suite ne peut pas
    /// être tenue, journal illisible compris, est oubliée.
    pub(super) fn note_inserted(&mut self, op: &VerifiedOp) {
        self.retained.given.clear();
        let entity = op.op().id();
        let Some(mut known) = self.retained.take(entity) else {
            return;
        };
        let followed = match &mut known {
            Known::Uncut => !is_cut(&self.registry, op.op()),
            Known::Cut { blocked, citable } => {
                follow(&self.store, &self.registry, blocked, citable, op).is_ok()
            }
        };
        if followed {
            self.retained.keep(entity.clone(), known);
        } else {
            self.retained.drop_entity(entity);
        }
    }

    /// L'écriture `id` du journal, retirée, quand le voisin de `to` peut la recevoir : il a le
    /// même registre que ce nœud à l'instant de répondre, une écriture que ce nœud servirait en
    /// descend à travers des écritures retirées seulement, et ce nœud n'est pas une feuille.
    pub(super) fn given_back(
        &mut self,
        to: LinkId,
        id: &OpId,
    ) -> Result<Option<VerifiedOp>, EngineError> {
        if self.config.leaf || !self.knows_revocations() {
            return Ok(None);
        }
        let ours = self.registry.fingerprint();
        if !self
            .registry_links
            .get(&to)
            .is_some_and(|link| link.said(ours))
        {
            return Ok(None);
        }
        let Some(held) = self.store.get(id)? else {
            return Ok(None);
        };
        if !is_cut(&self.registry, held.op()) {
            return Ok(None);
        }
        let entity = held.op().id();
        let at = match self
            .retained
            .given
            .iter()
            .position(|(name, _)| name == entity)
        {
            Some(at) => at,
            None => {
                let given = self.cut_under_a_served_write(entity)?;
                self.retained.given.push((entity.clone(), given));
                self.retained.given.len().saturating_sub(1)
            }
        };
        let given = self.retained.given.get(at);
        Ok(given
            .is_some_and(|(_, given)| given.contains(id))
            .then_some(held))
    }

    /// Les écritures retirées de `entity` sous une écriture non retirée que ce nœud sert.
    fn cut_under_a_served_write(&mut self, entity: &EntityName) -> Result<Ids, EngineError> {
        let lineage = Lineage::read(&self.store, &self.registry, self.store.entity_ops(entity)?)?;
        let mut reached = BTreeSet::new();
        for (id, node) in &lineage.0 {
            let over_cut = !node.cut
                && node
                    .parents
                    .iter()
                    .any(|parent| lineage.get(parent).is_some_and(|parent| parent.cut));
            if over_cut && self.relayable(id)?.is_some() {
                lineage.cut_below(&node.parents, &mut reached);
            }
        }
        Ok(Ids::exact(reached.into_iter().collect()))
    }

    /// Parents d'une écriture locale sur `entity`, un `state` hors de `_mx` : les écritures ni
    /// retirées ni bloquées dont aucune autre du même genre ne descend. Ce sont les têtes du
    /// journal quand aucune ne l'est. La liste peut être vide.
    pub(super) fn parents_to_cite(&mut self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        if self.knows_revocations() {
            if let Some(cited) = self.citable(entity)? {
                return Ok(cited);
            }
        }
        self.store.heads(entity)
    }
}
