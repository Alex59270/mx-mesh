use mx_metrics::Snapshot;
use mx_ports::{Adapter, Store, Transport};

use super::Node;

impl<A: Adapter, T: Transport, S: Store> Node<A, T, S> {
    /// Les compteurs du moteur à cet instant. Ne change rien au nœud, et se lit aussi après
    /// [`shutdown`](Self::shutdown) ou une panne du stockage. Ils repartent de zéro avec un nœud
    /// neuf.
    ///
    /// Le lien `LinkKey(n)` est celui du voisin déclaré en `n`-ième position, à partir de 0. Une
    /// trame comptée comme émise n'est pas forcément partie : le transport peut la refuser.
    #[must_use]
    pub fn metrics(&self) -> Snapshot {
        self.engine.metrics()
    }
}
