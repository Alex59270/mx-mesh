//! Assemblage d'un nœud depuis sa configuration.

use matrix::mx_core::{NodeId, UnixMillis};
use matrix::ports::{Adapter, Store, StoreError, Transport};
use matrix::{BuildError, LinkKind, Node, NodeBuilder, NodeConfig};
use mx_adapter_cot::{CotAdapter, CotClientConfig, CotInput, CotLimits, CotOutput};

use crate::{Config, Rights};

/// Nœud assemblé et ce que l'hôte en garde.
#[derive(Debug)]
#[non_exhaustive]
pub struct Assembled<T, S, C> {
    pub node: Node<CotAdapter<C>, T, S>,
    /// Où offrir les observations reçues du serveur TAK.
    pub input: CotInput,
    /// Publication vers TAK, d'où retirer les objets qu'un [`matrix::Action::Retract`] désigne.
    pub output: CotOutput,
    /// Client TAK à démarrer, publication branchée si la configuration la demande.
    pub tak: Option<CotClientConfig>,
}

/// Nœud non assemblé.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AssembleError {
    #[error("journal illisible : {0}")]
    Journal(#[from] StoreError),
    #[error(transparent)]
    Build(#[from] BuildError),
    #[error("publication vers TAK : {0}")]
    Publication(#[from] mx_adapter_cot::ConfigError),
}

impl Config {
    /// Assemble le nœud avec `transport`, le journal `store` et `neighbors`, sans rien émettre.
    /// `clock` rend l'heure murale. Le journal de [`Config::journal`] n'est pas ouvert ici.
    ///
    /// Le fichier d'identité est relu ici, sans que son mode d'accès ni son enrôlement soient
    /// jugés de nouveau : ne pas le remplacer entre la lecture de la configuration et cet appel.
    ///
    /// `Ok` ne dit pas que les voisins sont enrôlés dans les droits, ni qu'ils sont joignables ;
    /// sans voisin, le nœud n'émet rien.
    ///
    /// # Errors
    ///
    /// Une variante de [`AssembleError`].
    pub fn assemble<T: Transport, S: Store, C: Fn() -> UnixMillis>(
        self,
        transport: T,
        store: S,
        neighbors: impl IntoIterator<Item = NodeId>,
        clock: C,
    ) -> Result<Assembled<T, S, C>, AssembleError> {
        let adapter = CotAdapter::new(self.area, clock, CotLimits::default(), &store)?;
        let input = adapter.input();
        let output = adapter.output();
        let tak = match self.tak {
            Some(tak) if self.publish => Some(tak.with_publication(output.clone())?),
            tak => tak,
        };
        let node = build(self.node, self.rights, adapter, transport, store, neighbors)?;
        Ok(Assembled {
            node,
            input,
            output,
            tak,
        })
    }

    /// Comme [`assemble`](Self::assemble), avec `adapter` à la place de celui du serveur TAK. Une
    /// section `[tak]` de la configuration, `publish = true` compris, est ignorée sans erreur.
    ///
    /// # Errors
    ///
    /// [`AssembleError::Build`].
    pub fn assemble_over<A: Adapter, T: Transport, S: Store>(
        self,
        adapter: A,
        transport: T,
        store: S,
        neighbors: impl IntoIterator<Item = NodeId>,
    ) -> Result<Node<A, T, S>, AssembleError> {
        build(self.node, self.rights, adapter, transport, store, neighbors)
    }
}

/// Le nœud, quel que soit ce qui le relie à son application.
fn build<A: Adapter, T: Transport, S: Store>(
    config: NodeConfig,
    rights: Rights,
    adapter: A,
    transport: T,
    store: S,
    neighbors: impl IntoIterator<Item = NodeId>,
) -> Result<Node<A, T, S>, AssembleError> {
    let node = NodeBuilder::new(config)
        .adapter(adapter)
        .transport(transport)
        .store(store)
        .registry(rights.into_registry());
    let node = neighbors.into_iter().fold(node, |node, neighbor| {
        node.neighbor_over(neighbor, LinkKind::Ip)
    });
    Ok(node.build()?)
}
