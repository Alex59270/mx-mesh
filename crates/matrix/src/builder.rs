use std::path::PathBuf;

use mx_core::NodeId;
use mx_custody::StaticPolicy;
use mx_engine::Engine;
use mx_ports::{Adapter, Destination, Frame, LocalWrite, Store, StoreError, Transport};
use mx_registry::{Registry, RegistryError, RESERVED_CELL};
use mx_store_mem::MemStore;

use crate::identity;
use crate::node::Node;
use crate::NodeConfig;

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
    #[error("journal illisible : {0}")]
    Store(#[from] StoreError),
    #[error("opération de registre du journal refusée : {0}")]
    Registry(#[from] RegistryError),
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
    store: S,
    registry: Option<Registry>,
    neighbors: Vec<NodeId>,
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
            store: MemStore::new(),
            registry: None,
            neighbors: Vec::new(),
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
            store: self.store,
            registry: self.registry,
            neighbors: self.neighbors,
        }
    }

    /// Transport de l'intégrateur. Il doit porter des trames de `transport.frame_bytes` octets.
    #[must_use]
    pub fn transport<T2: Transport>(self, transport: T2) -> NodeBuilder<A, T2, S> {
        NodeBuilder {
            config: self.config,
            adapter: self.adapter,
            transport: Some(transport),
            store: self.store,
            registry: self.registry,
            neighbors: self.neighbors,
        }
    }

    /// Journal à la place du journal en mémoire. [`build`](Self::build) rejoue dans le registre
    /// les opérations `_mx` qu'il contient et que l'ancre a signées.
    #[must_use]
    pub fn store<S2: Store>(self, store: S2) -> NodeBuilder<A, T, S2> {
        NodeBuilder {
            config: self.config,
            adapter: self.adapter,
            transport: self.transport,
            store,
            registry: self.registry,
            neighbors: self.neighbors,
        }
    }

    /// Théâtre, ancre de confiance, et opérations de registre déjà provisionnées.
    #[must_use]
    pub fn registry(mut self, registry: Registry) -> Self {
        self.registry = Some(registry);
        self
    }

    /// Déclare un voisin joint par le transport. Un appel par voisin : sans voisin, le nœud
    /// n'émet rien et écarte toute trame reçue.
    #[must_use]
    pub fn neighbor(mut self, neighbor: NodeId) -> Self {
        self.neighbors.push(neighbor);
        self
    }
}

impl<A: Adapter, T: Transport, S: Store> NodeBuilder<A, T, S> {
    /// Vérifie la configuration et assemble le nœud, sans rien émettre : le premier
    /// [`Node::step`] ouvre les liens. Le nœud ne demande aucune garde des écritures. `Ok` ne
    /// dit ni que la clé du nœud est enrôlée ou a un droit d'écriture, ni que les voisins sont
    /// joignables.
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
        for (index, neighbor) in self.neighbors.iter().enumerate() {
            if self.neighbors.iter().take(index).any(|n| n == neighbor) {
                return Err(BuildError::DuplicateNeighbor(*neighbor));
            }
        }
        replay(&self.store, &mut registry)?;
        let engine = Engine::new(
            self.store,
            signer,
            registry,
            self.config.engine(),
            StaticPolicy::unsecured(),
        );
        Ok(Node::new(engine, adapter, transport, self.neighbors))
    }
}

/// Rend au registre ce que le journal a appris avant un redémarrage : sans cela, une révocation
/// reçue du réseau serait oubliée.
fn replay(store: &impl Store, registry: &mut Registry) -> Result<(), BuildError> {
    let anchor: Vec<_> = registry.anchor().collect();
    for admin in anchor {
        let entities = store.entities_by_author(&admin)?;
        for entity in entities.iter().filter(|e| e.cell() == RESERVED_CELL) {
            for id in store.entity_ops(entity)? {
                if let Some(op) = store.get(&id)?.filter(|op| op.op().author() == admin) {
                    registry.admit(&op)?;
                }
            }
        }
    }
    Ok(())
}
