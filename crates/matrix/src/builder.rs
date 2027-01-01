use core::num::NonZeroUsize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use mx_core::{NodeId, OpId};
use mx_custody::StaticPolicy;
use mx_engine::Engine;
use mx_ports::{
    Adapter, Destination, Frame, LocalWrite, SessionTransport, Store, StoreError, Transport,
};
use mx_registry::{Registry, RegistryError, RESERVED_CELL};
use mx_store_mem::MemStore;

use crate::config::FRAME_BYTES;
use crate::identity;
use crate::node::{Node, Notice, Session};
use crate::{FrameBudget, NodeConfig};

/// Place d'un composant obligatoire que [`NodeBuilder`] n'a pas encore reçu. Aucune valeur de ce
/// type n'existe.
#[derive(Debug)]
pub enum Missing {}

impl Adapter for Missing {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        match *self {}
    }

    fn publish(&mut self, _update: mx_ports::EntityUpdate) {
        match *self {}
    }
}

impl Transport for Missing {
    fn send(&mut self, _to: &Destination, _frame: Frame) -> Result<(), mx_ports::TransportError> {
        match *self {}
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        match *self {}
    }
}

/// [`NodeBuilder::build`] refusé. Rien n'a été émis ni publié.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BuildError {
    #[error("adaptateur manquant : appeler `adapter`")]
    MissingAdapter,
    #[error("transport manquant : appeler `transport`")]
    MissingTransport,
    #[error("registre manquant : appeler `registry`")]
    MissingRegistry,
    #[error("identité manquante : `node.identity`")]
    MissingIdentity,
    #[error("lecture de l'identité {path:?} impossible : {kind}")]
    Identity {
        path: PathBuf,
        kind: std::io::ErrorKind,
    },
    #[error("l'identité {path:?} ne fait pas 32 octets")]
    IdentityLength { path: PathBuf },
    #[error("voisin déclaré deux fois : {0:?}")]
    DuplicateNeighbor(NodeId),
    #[error("réglage d'un voisin non déclaré : {0:?}")]
    UnknownNeighbor(NodeId),
    #[error(
        "budget de trame {} du voisin {neighbor:?} hors de {}..={}",
        .budget.0,
        FRAME_BYTES.start(),
        FRAME_BYTES.end()
    )]
    FrameBudgetOutOfBounds {
        neighbor: NodeId,
        budget: FrameBudget,
    },
    #[error("journal illisible : {0}")]
    Store(#[from] StoreError),
    #[error("opération de registre {op:?} du journal refusée : {cause}")]
    Registry {
        op: OpId,
        #[source]
        cause: RegistryError,
    },
}

/// Réglages du lien d'un voisin déclaré.
#[derive(Debug)]
pub(crate) struct NeighborSetting {
    pub(crate) id: NodeId,
    pub(crate) flash_relay: bool,
    pub(crate) flash_repeat: bool,
    pub(crate) auto_restore: bool,
    /// Budget de trame du lien, à la place de celui du nœud.
    pub(crate) budget: Option<FrameBudget>,
    /// Trames de son budget admises en vol ; `None` : aucune borne.
    pub(crate) credit: Option<NonZeroUsize>,
}

/// Nature du lien vers un voisin, déclarée par l'hôte : le [`Transport`] ne la dit pas. Elle
/// fixe le relais des alertes `Flash` et la relance de l'échange sur ce lien (voir
/// [`NodeBuilder::neighbor_over`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkKind {
    /// Lien IP : relais et relance actifs.
    Ip,
    /// Lien radio : relais et relance éteints.
    Radio,
}

/// Assemble un [`Node`].
///
/// Obligatoires : [`adapter`](Self::adapter), [`transport`](Self::transport),
/// [`registry`](Self::registry), et la clé `node.identity` de la configuration.
/// Le contrôle d'accès est celui du registre, *fail-closed* : sans octroi, aucune écriture.
pub struct NodeBuilder<A = Missing, T = Missing, S = MemStore> {
    config: NodeConfig,
    adapter: Option<A>,
    transport: Option<T>,
    /// Présente quand le transport a été donné par [`NodeBuilder::session_transport`].
    session: Option<Session<T>>,
    store: S,
    registry: Option<Registry>,
    /// Voisins dans l'ordre des déclarations, avec la nature de leur lien quand elle est dite.
    neighbors: Vec<(NodeId, Option<LinkKind>)>,
    /// Relais réglés par [`NodeBuilder::flash_relay`], prioritaires sur `neighbors`.
    forced_relays: BTreeMap<NodeId, bool>,
    /// Renvois réglés par [`NodeBuilder::flash_repeat`].
    forced_repeats: BTreeMap<NodeId, bool>,
    /// Budgets réglés par [`NodeBuilder::frame_budget`].
    frame_budgets: BTreeMap<NodeId, FrameBudget>,
    /// Crédits réglés par [`NodeBuilder::link_credit`].
    link_credits: BTreeMap<NodeId, NonZeroUsize>,
}

impl<A, T, S> core::fmt::Debug for NodeBuilder<A, T, S> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NodeBuilder")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl NodeBuilder {
    #[must_use]
    pub fn new(config: NodeConfig) -> Self {
        Self {
            config,
            adapter: None,
            transport: None,
            session: None,
            store: MemStore::new(),
            registry: None,
            neighbors: Vec::new(),
            forced_relays: BTreeMap::new(),
            forced_repeats: BTreeMap::new(),
            frame_budgets: BTreeMap::new(),
            link_credits: BTreeMap::new(),
        }
    }
}

impl<A, T, S> NodeBuilder<A, T, S> {
    /// Lien avec le système hôte.
    #[must_use]
    pub fn adapter<A2: Adapter>(self, adapter: A2) -> NodeBuilder<A2, T, S> {
        NodeBuilder {
            config: self.config,
            adapter: Some(adapter),
            transport: self.transport,
            session: self.session,
            store: self.store,
            registry: self.registry,
            neighbors: self.neighbors,
            forced_relays: self.forced_relays,
            forced_repeats: self.forced_repeats,
            frame_budgets: self.frame_budgets,
            link_credits: self.link_credits,
        }
    }

    /// Transport de l'intégrateur. Il doit porter vers chaque voisin des trames du budget de ce
    /// voisin : celui de [`NodeBuilder::frame_budget`], sinon `transport.frame_bytes`.
    ///
    /// Un [`SessionTransport`] donné ici est traité comme un autre : ses sessions ne sont jamais
    /// menées, et son lien ne s'ouvre pas. Voir [`session_transport`](Self::session_transport).
    #[must_use]
    pub fn transport<T2: Transport>(self, transport: T2) -> NodeBuilder<A, T2, S> {
        NodeBuilder {
            config: self.config,
            adapter: self.adapter,
            transport: Some(transport),
            session: None,
            store: self.store,
            registry: self.registry,
            neighbors: self.neighbors,
            forced_relays: self.forced_relays,
            forced_repeats: self.forced_repeats,
            frame_budgets: self.frame_budgets,
            link_credits: self.link_credits,
        }
    }

    /// Transport dont les trames passent sous une session de lien, comme le lien du mode `noise`,
    /// à la place de [`transport`](Self::transport), dont il suit les règles. Le nœud mène les
    /// sessions à chaque [`Node::step`], et n'ouvre le lien d'un voisin dans son moteur que quand
    /// sa session est ouverte. Le dernier des deux appels l'emporte.
    #[must_use]
    pub fn session_transport<T2: SessionTransport>(self, transport: T2) -> NodeBuilder<A, T2, S> {
        let mut builder = self.transport(transport);
        builder.session = Some(Session::new());
        builder
    }

    /// Journal à la place du journal en mémoire. [`build`](Self::build) rejoue dans le registre
    /// les opérations `_mx` qu'il contient et que l'ancre a signées, sauf l'enrôlement et les
    /// droits d'une clé devenue clé d'administration. Celles qu'une autre clé a signées ne sont
    /// pas appliquées.
    #[must_use]
    pub fn store<S2: Store>(self, store: S2) -> NodeBuilder<A, T, S2> {
        NodeBuilder {
            config: self.config,
            adapter: self.adapter,
            transport: self.transport,
            session: self.session,
            store,
            registry: self.registry,
            neighbors: self.neighbors,
            forced_relays: self.forced_relays,
            forced_repeats: self.forced_repeats,
            frame_budgets: self.frame_budgets,
            link_credits: self.link_credits,
        }
    }

    /// Théâtre, ancre de confiance, et opérations de registre déjà provisionnées.
    #[must_use]
    pub fn registry(mut self, registry: Registry) -> Self {
        self.registry = Some(registry);
        self
    }

    /// Déclare un voisin joint par le transport, sans dire la nature de son lien : le relais des
    /// alertes `Flash` et la relance de l'échange y restent éteints ; leur renvoi, lui, est actif
    /// ([`flash_repeat`](Self::flash_repeat)). Un appel par voisin, ici ou par
    /// [`neighbor_over`](Self::neighbor_over) : sans voisin, le nœud n'émet rien et écarte toute
    /// trame reçue.
    #[must_use]
    pub fn neighbor(mut self, neighbor: NodeId) -> Self {
        self.neighbors.push((neighbor, None));
        self
    }

    /// Déclare un voisin et la nature du lien qui le joint. Sur [`LinkKind::Ip`], une opération
    /// `Flash` hors `_mx`, reçue d'un autre voisin et nouvelle dans le journal, est aussi mise en
    /// file vers celui-ci ; sur [`LinkKind::Radio`], non. La copie n'attend aucun accusé ; le
    /// renvoi des alertes ([`flash_repeat`](Self::flash_repeat), actif par défaut) la fait
    /// repartir deux fois au plus, et au-delà seule la réconciliation rattrape sa perte.
    ///
    /// Sur [`LinkKind::Ip`] toujours, une opération que le nœud ne refuse pas, reçue de ce voisin
    /// après un silence d'au moins 3 s et d'au moins deux fois le plus grand de ses deux derniers
    /// écarts d'une seconde ou plus, relance l'échange avec lui comme
    /// [`Node::link_restored`], mais renvoie une requête restée sans réponse au lieu de la
    /// remplacer ; une requête partie après cette opération, dans une session à laquelle le voisin
    /// a déjà répondu, attend sa seule échéance. Une requête partie est toutefois remplacée par une
    /// session neuve si une alerte `Flash` a été écrite ou reçue depuis sa construction, sauf dans
    /// une session ainsi ouverte. Une trame
    /// qui ne peut pas encore être vérifiée ne compte pas. Cela ne dit pas que l'échange aboutit :
    /// sous pertes il peut se perdre.
    #[must_use]
    pub fn neighbor_over(mut self, neighbor: NodeId, kind: LinkKind) -> Self {
        self.neighbors.push((neighbor, Some(kind)));
        self
    }

    /// Force le relais des alertes `Flash` vers `neighbor`, quelle que soit la nature de son lien.
    /// Le voisin peut être déclaré avant ou après cet appel ; le dernier appel pour un voisin
    /// l'emporte. [`build`](Self::build) refuse un voisin jamais déclaré.
    #[must_use]
    pub fn flash_relay(mut self, neighbor: NodeId, relay: bool) -> Self {
        self.forced_relays.insert(neighbor, relay);
        self
    }

    /// Coupe ou rétablit le renvoi des alertes `Flash` vers `neighbor`. Il est actif vers tout
    /// voisin, quelle que soit la nature de son lien : une opération `Flash` hors `_mx`, écrite
    /// ici ou relayée par ce nœud, y repart au plus deux fois, 3 s et 8 s après son premier
    /// envoi, sans accusé ([`mx_engine::Engine::set_link_flash_repeat`]). Le voisin peut être
    /// déclaré avant ou après cet appel ; le dernier appel pour un voisin l'emporte.
    /// [`build`](Self::build) refuse un voisin jamais déclaré.
    #[must_use]
    pub fn flash_repeat(mut self, neighbor: NodeId, repeat: bool) -> Self {
        self.forced_repeats.insert(neighbor, repeat);
        self
    }

    /// Budget de trame vers `neighbor`, en octets de mx, à la place de `transport.frame_bytes` :
    /// la taille que son lien porte. Le voisin peut être déclaré avant ou après cet appel ; le
    /// dernier appel pour un voisin l'emporte. [`build`](Self::build) refuse un voisin jamais
    /// déclaré et un budget hors de 200..=65 535. Une écriture trop grande pour un lien n'y part
    /// pas.
    #[must_use]
    pub fn frame_budget(mut self, neighbor: NodeId, budget: FrameBudget) -> Self {
        self.frame_budgets.insert(neighbor, budget);
        self
    }

    /// Borne les octets émis vers `neighbor` et pas encore écoulés à `frames` trames de son
    /// budget. Sans cet appel, aucune borne. **À n'activer que sur un lien qui annonce ses octets**
    /// ([`Transport::poll_released`]) : sur un autre, le lien se bloque sans erreur une fois le
    /// crédit dépensé. Le voisin peut être déclaré avant ou après cet appel ; le dernier appel
    /// pour un voisin l'emporte. [`build`](Self::build) refuse un voisin jamais déclaré.
    #[must_use]
    pub fn link_credit(mut self, neighbor: NodeId, frames: NonZeroUsize) -> Self {
        self.link_credits.insert(neighbor, frames);
        self
    }
}

impl<A: Adapter, T: Transport, S: Store> NodeBuilder<A, T, S> {
    /// Vérifie la configuration et assemble le nœud, sans rien émettre : le premier [`Node::step`]
    /// ouvre les liens, ceux d'un lien à session attendant leur session. Le nœud ne demande aucune
    /// garde des écritures. `Ok` ne dit ni que la clé du nœud est enrôlée ou a un droit d'écriture,
    /// ni que les voisins sont joignables, ni que tout le journal a été appliqué. Le premier
    /// [`Node::step`] rend les [`Notice::PromotedKeyOpIgnored`] et les
    /// [`Notice::RevocationIneffective`], avec son erreur s'il échoue sur le stockage ;
    /// [`Node::shutdown`] les rend s'il est appelé avant tout `step`. Les autres opérations `_mx`
    /// signées hors de l'ancre ne sont pas appliquées, et seules les révocations sont signalées.
    ///
    /// # Errors
    ///
    /// Une variante de [`BuildError`].
    pub fn build(self) -> Result<Node<A, T, S>, BuildError> {
        let adapter = self.adapter.ok_or(BuildError::MissingAdapter)?;
        let transport = self.transport.ok_or(BuildError::MissingTransport)?;
        let mut registry = self.registry.ok_or(BuildError::MissingRegistry)?;
        let path = self.config.identity().ok_or(BuildError::MissingIdentity)?;
        let signer = identity::read(path)?;
        let mut neighbors: Vec<NeighborSetting> = self
            .neighbors
            .into_iter()
            .map(|(id, kind)| {
                let ip = match kind {
                    Some(LinkKind::Ip) => true,
                    Some(LinkKind::Radio) | None => false,
                };
                NeighborSetting {
                    id,
                    flash_relay: ip,
                    flash_repeat: true,
                    auto_restore: ip,
                    budget: None,
                    credit: None,
                }
            })
            .collect();
        for (index, neighbor) in neighbors.iter().enumerate() {
            if neighbors.iter().take(index).any(|n| n.id == neighbor.id) {
                return Err(BuildError::DuplicateNeighbor(neighbor.id));
            }
        }
        for (id, forced) in self.forced_relays {
            let neighbor = neighbors
                .iter_mut()
                .find(|n| n.id == id)
                .ok_or(BuildError::UnknownNeighbor(id))?;
            neighbor.flash_relay = forced;
        }
        for (id, repeat) in self.forced_repeats {
            let neighbor = neighbors
                .iter_mut()
                .find(|n| n.id == id)
                .ok_or(BuildError::UnknownNeighbor(id))?;
            neighbor.flash_repeat = repeat;
        }
        let mut settings = self.frame_budgets.keys().chain(self.link_credits.keys());
        if let Some(id) = settings.find(|id| !neighbors.iter().any(|n| n.id == **id)) {
            return Err(BuildError::UnknownNeighbor(*id));
        }
        if let Some((&neighbor, &budget)) = self
            .frame_budgets
            .iter()
            .find(|(_, budget)| !FRAME_BYTES.contains(&budget.0))
        {
            return Err(BuildError::FrameBudgetOutOfBounds { neighbor, budget });
        }
        for neighbor in &mut neighbors {
            neighbor.budget = self.frame_budgets.get(&neighbor.id).copied();
            neighbor.credit = self.link_credits.get(&neighbor.id).copied();
        }
        let notices = replay(&self.store, &mut registry)?;
        let mut config = self.config.engine();
        // La façade laisse au plus une trame différée par voisin : une place chacun, pour que le
        // moteur n'en évince aucune.
        if let Some(count) = NonZeroUsize::new(neighbors.len()) {
            config.unverified_wait_capacity = config.unverified_wait_capacity.max(count);
        }
        let frame_bytes = config.frame_budget.0;
        let engine = Engine::new(
            self.store,
            signer,
            registry,
            config,
            StaticPolicy::unsecured(),
        );
        Ok(Node::new(
            engine,
            adapter,
            transport,
            self.session,
            neighbors,
            frame_bytes,
            notices,
        ))
    }
}

const REPLAY_PAGE: usize = 256;

/// Rend au registre ce que le journal a appris avant un redémarrage : sans cela, une révocation
/// reçue du réseau serait oubliée. Rend ce qui doit être dit à l'hôte : les opérations ignorées et
/// les clés visées par une révocation qui ne compte pas.
fn replay(store: &impl Store, registry: &mut Registry) -> Result<Vec<Notice>, BuildError> {
    let mut promoted = BTreeSet::new();
    let mut targets = BTreeSet::new();
    let mut after = None;
    loop {
        let page = store.sync_keys(after.as_ref(), REPLAY_PAGE)?;
        let Some(last) = page.last().copied() else {
            break;
        };
        for key in page {
            let Some(op) = store
                .get(&key.id)?
                .filter(|op| op.op().id().cell() == RESERVED_CELL)
            else {
                continue;
            };
            targets.extend(registry.revocation_target(&op));
            if !registry.is_anchor(&op.op().author()) {
                continue;
            }
            match registry.admit(&op) {
                Ok(()) => {}
                // L'enrôlement ou le droit d'une clé passée depuis dans l'ancre.
                Err(RegistryError::AdministrationKey(target)) => {
                    promoted.insert((target, op.id()));
                }
                Err(cause) => return Err(BuildError::Registry { op: op.id(), cause }),
            }
        }
        after = Some(last);
    }
    // Jugées une fois toutes les opérations de l'ancre admises.
    targets.retain(|key| registry.revocation_horizon(key).is_none());
    let promoted = promoted
        .into_iter()
        .map(|(key, op)| Notice::PromotedKeyOpIgnored { key, op });
    Ok(promoted
        .chain(targets.into_iter().map(Notice::RevocationIneffective))
        .collect())
}
