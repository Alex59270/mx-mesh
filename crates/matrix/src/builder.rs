use core::num::NonZeroUsize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use mx_core::{NodeId, OpId};
use mx_custody::StaticPolicy;
use mx_engine::Engine;
use mx_ports::{Adapter, Destination, Frame, LocalWrite, Store, StoreError, Transport};
use mx_registry::{Registry, RegistryError, RESERVED_CELL};
use mx_store_mem::MemStore;

use crate::identity;
use crate::node::{Node, Notice};
use crate::NodeConfig;

/// Place d'un composant obligatoire que [`NodeBuilder`] n'a pas encore reçu. Aucune valeur de ce
/// type n'existe.
#[derive(Debug)]
pub enum Missing {} // essai

impl Adapter for Missing { // essai
    fn poll_write(&mut self) -> Option<LocalWrite> { // essai
        match *self {} // essai
    } // essai

    fn publish(&mut self, _update: mx_ports::EntityUpdate) { // essai
        match *self {} // essai
    } // essai
} // essai

impl Transport for Missing { // essai
    fn send(&mut self, _to: &Destination, _frame: Frame) -> Result<(), mx_ports::TransportError> { // essai
        match *self {} // essai
    } // essai

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> { // essai
        match *self {} // essai
    } // essai
} // essai

/// [`NodeBuilder::build`] refusé. Rien n'a été émis ni publié.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BuildError { // essai
    #[error("adaptateur manquant : appeler `adapter`")]
    MissingAdapter, // essai
    #[error("transport manquant : appeler `transport`")]
    MissingTransport, // essai
    #[error("registre manquant : appeler `registry`")]
    MissingRegistry, // essai
    #[error("identité manquante : `node.identity`")]
    MissingIdentity, // essai
    #[error("lecture de l'identité {path:?} impossible : {kind}")]
    Identity { // essai
        path: PathBuf, // essai
        kind: std::io::ErrorKind, // essai
    }, // essai
    #[error("l'identité {path:?} ne fait pas 32 octets")]
    IdentityLength { path: PathBuf }, // essai
    #[error("voisin déclaré deux fois : {0:?}")]
    DuplicateNeighbor(NodeId), // essai
    #[error("relais réglé pour un voisin non déclaré : {0:?}")]
    UnknownNeighbor(NodeId), // essai
    #[error("journal illisible : {0}")]
    Store(#[from] StoreError), // essai
    #[error("opération de registre {op:?} du journal refusée : {cause}")]
    Registry { // essai
        op: OpId, // essai
        #[source]
        cause: RegistryError, // essai
    }, // essai
} // essai

/// Nature du lien vers un voisin, déclarée par l'hôte : le [`Transport`] ne la dit pas. Elle
/// fixe le relais des alertes `Flash` sur ce lien (voir [`NodeBuilder::neighbor_over`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkKind { // essai
    /// Lien IP : le relais est actif.
    Ip, // essai
    /// Lien radio : le relais est éteint.
    Radio, // essai
} // essai

/// Assemble un [`Node`].
///
/// Obligatoires : [`adapter`](Self::adapter), [`transport`](Self::transport),
/// [`registry`](Self::registry), et la clé `node.identity` de la configuration.
/// Le contrôle d'accès est celui du registre, *fail-closed* : sans octroi, aucune écriture.
pub struct NodeBuilder<A = Missing, T = Missing, S = MemStore> { // essai
    config: NodeConfig, // essai
    adapter: Option<A>, // essai
    transport: Option<T>, // essai
    store: S, // essai
    registry: Option<Registry>, // essai
    /// Voisins dans l'ordre des déclarations, avec le relais que donne la nature de leur lien.
    neighbors: Vec<(NodeId, bool)>, // essai
    /// Relais réglés par [`NodeBuilder::flash_relay`], prioritaires sur `neighbors`.
    forced_relays: BTreeMap<NodeId, bool>, // essai
} // essai

impl<A, T, S> core::fmt::Debug for NodeBuilder<A, T, S> { // essai
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { // essai
        f.debug_struct("NodeBuilder") // essai
            .field("config", &self.config) // essai
            .finish_non_exhaustive() // essai
    } // essai
} // essai

impl NodeBuilder { // essai
    #[must_use]
    pub fn new(config: NodeConfig) -> Self { // essai
        Self { // essai
            config, // essai
            adapter: None, // essai
            transport: None, // essai
            store: MemStore::new(), // essai
            registry: None, // essai
            neighbors: Vec::new(), // essai
            forced_relays: BTreeMap::new(), // essai
        } // essai
    } // essai
} // essai

impl<A, T, S> NodeBuilder<A, T, S> { // essai
    /// Lien avec le système hôte.
    #[must_use]
    pub fn adapter<A2: Adapter>(self, adapter: A2) -> NodeBuilder<A2, T, S> { // essai
        NodeBuilder { // essai
            config: self.config, // essai
            adapter: Some(adapter), // essai
            transport: self.transport, // essai
            store: self.store, // essai
            registry: self.registry, // essai
            neighbors: self.neighbors, // essai
            forced_relays: self.forced_relays, // essai
        } // essai
    } // essai

    /// Transport de l'intégrateur. Il doit porter des trames de `transport.frame_bytes` octets.
    #[must_use]
    pub fn transport<T2: Transport>(self, transport: T2) -> NodeBuilder<A, T2, S> { // essai
        NodeBuilder { // essai
            config: self.config, // essai
            adapter: self.adapter, // essai
            transport: Some(transport), // essai
            store: self.store, // essai
            registry: self.registry, // essai
            neighbors: self.neighbors, // essai
            forced_relays: self.forced_relays, // essai
        } // essai
    } // essai

    /// Journal à la place du journal en mémoire. [`build`](Self::build) rejoue dans le registre
    /// les opérations `_mx` qu'il contient et que l'ancre a signées, sauf l'enrôlement et les
    /// droits d'une clé devenue clé d'administration. Celles qu'une autre clé a signées ne sont
    /// pas appliquées.
    #[must_use]
    pub fn store<S2: Store>(self, store: S2) -> NodeBuilder<A, T, S2> { // essai
        NodeBuilder { // essai
            config: self.config, // essai
            adapter: self.adapter, // essai
            transport: self.transport, // essai
            store, // essai
            registry: self.registry, // essai
            neighbors: self.neighbors, // essai
            forced_relays: self.forced_relays, // essai
        } // essai
    } // essai

    /// Théâtre, ancre de confiance, et opérations de registre déjà provisionnées.
    #[must_use]
    pub fn registry(mut self, registry: Registry) -> Self { // essai
        self.registry = Some(registry); // essai
        self
    } // essai

    /// Déclare un voisin joint par le transport, sans dire la nature de son lien : le relais des
    /// alertes `Flash` y reste éteint. Un appel par voisin, ici ou par
    /// [`neighbor_over`](Self::neighbor_over) : sans voisin, le nœud n'émet rien et écarte toute
    /// trame reçue.
    #[must_use]
    pub fn neighbor(mut self, neighbor: NodeId) -> Self { // essai
        self.neighbors.push((neighbor, false)); // essai
        self
    } // essai

    /// Déclare un voisin et la nature du lien qui le joint. Sur [`LinkKind::Ip`], une opération
    /// `Flash` hors `_mx`, reçue d'un autre voisin et nouvelle dans le journal, est aussi mise en
    /// file vers celui-ci ; sur [`LinkKind::Radio`], non. La copie n'est ni acquittée ni
    /// réémise : seule la réconciliation rattrape sa perte.
    #[must_use]
    pub fn neighbor_over(mut self, neighbor: NodeId, kind: LinkKind) -> Self { // essai
        let relay = match kind { // essai
            LinkKind::Ip => true, // essai
            LinkKind::Radio => false, // essai
        }; // essai
        self.neighbors.push((neighbor, relay)); // essai
        self
    } // essai

    /// Force le relais des alertes `Flash` vers `neighbor`, quelle que soit la nature de son lien.
    /// Le voisin peut être déclaré avant ou après cet appel ; le dernier appel pour un voisin
    /// l'emporte. [`build`](Self::build) refuse un voisin jamais déclaré.
    #[must_use]
    pub fn flash_relay(mut self, neighbor: NodeId, relay: bool) -> Self { // essai
        self.forced_relays.insert(neighbor, relay); // essai
        self
    } // essai
} // essai

impl<A: Adapter, T: Transport, S: Store> NodeBuilder<A, T, S> { // essai
    /// Vérifie la configuration et assemble le nœud, sans rien émettre : le premier
    /// [`Node::step`] ouvre les liens. Le nœud ne demande aucune garde des écritures. `Ok` ne
    /// dit ni que la clé du nœud est enrôlée ou a un droit d'écriture, ni que les voisins sont
    /// joignables, ni que tout le journal a été appliqué. Le premier [`Node::step`] rend les
    /// [`Notice::PromotedKeyOpIgnored`] et les [`Notice::RevocationIneffective`], avec son erreur
    /// s'il échoue sur le stockage ; [`Node::shutdown`] les rend s'il est appelé avant tout
    /// `step`. Les autres opérations `_mx` signées hors de l'ancre ne sont pas appliquées, et
    /// seules les révocations sont signalées.
    ///
    /// # Errors
    ///
    /// Une variante de [`BuildError`].
    pub fn build(self) -> Result<Node<A, T, S>, BuildError> { // essai
        let adapter = self.adapter.ok_or(BuildError::MissingAdapter)?; // essai
        let transport = self.transport.ok_or(BuildError::MissingTransport)?; // essai
        let mut registry = self.registry.ok_or(BuildError::MissingRegistry)?; // essai
        let path = self.config.identity().ok_or(BuildError::MissingIdentity)?; // essai
        let signer = identity::read(path)?; // essai
        let mut neighbors = self.neighbors; // essai
        for (index, (neighbor, _)) in neighbors.iter().enumerate() { // essai
            if neighbors.iter().take(index).any(|(n, _)| n == neighbor) { // essai
                return Err(BuildError::DuplicateNeighbor(*neighbor)); // essai
            } // essai
        } // essai
        for (id, forced) in self.forced_relays { // essai
            let (_, relay) = neighbors
                .iter_mut() // essai
                .find(|(n, _)| *n == id) // essai
                .ok_or(BuildError::UnknownNeighbor(id))?; // essai
            *relay = forced; // essai
        } // essai
        let notices = replay(&self.store, &mut registry)?; // essai
        let mut config = self.config.engine(); // essai
        // La façade laisse au plus une trame différée par voisin : une place chacun, pour que le
        // moteur n'en évince aucune.
        if let Some(count) = NonZeroUsize::new(neighbors.len()) { // essai
            config.unverified_wait_capacity = config.unverified_wait_capacity.max(count); // essai
        } // essai
        let frame_bytes = config.frame_budget.0; // essai
        let engine = Engine::new( // essai
            self.store, // essai
            signer, // essai
            registry, // essai
            config, // essai
            StaticPolicy::unsecured(), // essai
        ); // essai
        Ok(Node::new( // essai
            engine, // essai
            adapter, // essai
            transport, // essai
            neighbors, // essai
            frame_bytes, // essai
            notices, // essai
        )) // essai
    } // essai
} // essai

const REPLAY_PAGE: usize = 256; // essai

/// Rend au registre ce que le journal a appris avant un redémarrage : sans cela, une révocation
/// reçue du réseau serait oubliée. Rend ce qui doit être dit à l'hôte : les opérations ignorées et
/// les clés visées par une révocation qui ne compte pas.
fn replay(store: &impl Store, registry: &mut Registry) -> Result<Vec<Notice>, BuildError> { // essai
    let mut promoted = BTreeSet::new(); // essai
    let mut targets = BTreeSet::new(); // essai
    let mut after = None; // essai
    loop { // essai
        let page = store.sync_keys(after.as_ref(), REPLAY_PAGE)?; // essai
        let Some(last) = page.last().copied() else { // essai
            break; // essai
        }; // essai
        for key in page { // essai
            let Some(op) = store
                .get(&key.id)? // essai
                .filter(|op| op.op().id().cell() == RESERVED_CELL) // essai
            else { // essai
                continue; // essai
            }; // essai
            targets.extend(registry.revocation_target(&op)); // essai
            if !registry.is_anchor(&op.op().author()) { // essai
                continue; // essai
            } // essai
            match registry.admit(&op) { // essai
                Ok(()) => {} // essai
                // L'enrôlement ou le droit d'une clé passée depuis dans l'ancre.
                Err(RegistryError::AdministrationKey(target)) => { // essai
                    promoted.insert((target, op.id())); // essai
                } // essai
                Err(cause) => return Err(BuildError::Registry { op: op.id(), cause }), // essai
            } // essai
        } // essai
        after = Some(last); // essai
    } // essai
    // Jugées une fois toutes les opérations de l'ancre admises.
    targets.retain(|key| registry.revocation_horizon(key).is_none()); // essai
    let promoted = promoted
        .into_iter() // essai
        .map(|(key, op)| Notice::PromotedKeyOpIgnored { key, op }); // essai
    Ok(promoted
        .chain(targets.into_iter().map(Notice::RevocationIneffective)) // essai
        .collect()) // essai
} // essai
