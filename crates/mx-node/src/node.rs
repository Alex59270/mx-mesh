//! Assemblage d'un nœud depuis sa configuration.

use matrix::mx_core::{NodeId, UnixMillis};
use matrix::ports::{Adapter, SessionTransport, Store, StoreError, Transport};
use matrix::{BuildError, LinkKind, Node, NodeBuilder};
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
        self.assemble_on(|node| node.transport(transport), store, neighbors, clock)
    }

    /// Comme [`assemble`](Self::assemble), avec un transport dont les trames passent sous une
    /// session de lien : le nœud mène les sessions et n'ouvre le lien d'un voisin dans son moteur
    /// que quand sa session est ouverte ([`NodeBuilder::session_transport`]).
    ///
    /// # Errors
    ///
    /// Une variante de [`AssembleError`].
    pub fn assemble_session<T: SessionTransport, S: Store, C: Fn() -> UnixMillis>(
        self,
        transport: T,
        store: S,
        neighbors: impl IntoIterator<Item = NodeId>,
        clock: C,
    ) -> Result<Assembled<T, S, C>, AssembleError> {
        self.assemble_on(
            |node| node.session_transport(transport),
            store,
            neighbors,
            clock,
        )
    }

    /// L'adaptateur du serveur TAK, puis le nœud que `attach` relie à son transport.
    fn assemble_on<T: Transport, S: Store, C: Fn() -> UnixMillis>(
        self,
        attach: impl FnOnce(NodeBuilder<CotAdapter<C>>) -> NodeBuilder<CotAdapter<C>, T>,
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
        let builder = attach(NodeBuilder::new(self.node).adapter(adapter));
        let node = build(builder, self.rights, store, neighbors)?;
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
        let builder = NodeBuilder::new(self.node)
            .adapter(adapter)
            .transport(transport);
        build(builder, self.rights, store, neighbors)
    }

    /// Comme [`assemble_session`](Self::assemble_session), avec `adapter` à la place de celui du
    /// serveur TAK, sous les mêmes réserves que [`assemble_over`](Self::assemble_over).
    ///
    /// # Errors
    ///
    /// [`AssembleError::Build`].
    pub fn assemble_session_over<A: Adapter, T: SessionTransport, S: Store>(
        self,
        adapter: A,
        transport: T,
        store: S,
        neighbors: impl IntoIterator<Item = NodeId>,
    ) -> Result<Node<A, T, S>, AssembleError> {
        let builder = NodeBuilder::new(self.node)
            .adapter(adapter)
            .session_transport(transport);
        build(builder, self.rights, store, neighbors)
    }
}

/// Le nœud, quel que soit ce qui le relie à son application et à ses voisins. `builder` a déjà
/// son adaptateur et son transport, ordinaire ou à session.
fn build<A: Adapter, T: Transport, P, S: Store>(
    builder: NodeBuilder<A, T, P>,
    rights: Rights,
    store: S,
    neighbors: impl IntoIterator<Item = NodeId>,
) -> Result<Node<A, T, S>, AssembleError> {
    let node = builder.store(store).registry(rights.into_registry());
    let node = neighbors.into_iter().fold(node, |node, neighbor| {
        node.neighbor_over(neighbor, LinkKind::Ip)
    });
    Ok(node.build()?)
}
