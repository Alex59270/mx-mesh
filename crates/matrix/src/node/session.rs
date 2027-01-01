use mx_core::{Millis, NodeId};
use mx_ports::{LinkChange, SessionTransport};

/// Lectures d'un pas sur un lien à session, événements retirés compris. Chaque message de poignée
/// de main en prend une et peut coûter un calcul de clé : la borne est de quelques dizaines, très
/// sous celle des trames d'un [`Transport`](mx_ports::Transport) ordinaire.
pub(crate) const SESSION_READS_PER_STEP: usize = 32;

/// Réveil demandé tant qu'un lien n'est pas ouvert : le port ne donne aucune échéance, et ce délai
/// est celui du premier renvoi par défaut de la poignée de main `noise`. Un renvoi réglé plus
/// court part à ce rythme.
pub(crate) const SESSION_WAKE: Millis = Millis(500);

/// Ce que le nœud appelle d'un [`SessionTransport`], gardé en pointeurs pour que
/// [`Node`](crate::Node) reste le même type avec un transport ordinaire.
#[derive(Debug)]
pub(crate) struct Session<T> {
    pub(crate) is_up: fn(&T, &NodeId) -> bool,
    pub(crate) poll: fn(&mut T, Millis) -> Result<(), String>,
    pub(crate) poll_event: fn(&mut T) -> Option<(NodeId, LinkChange)>,
    pub(crate) more_to_read: fn(&T) -> bool,
}

impl<T> Clone for Session<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Session<T> {}

impl<T: SessionTransport> Session<T> {
    pub(crate) fn new() -> Self {
        Self {
            is_up: T::is_up,
            poll: |transport, now| transport.poll(now).map_err(|error| error.to_string()),
            poll_event: T::poll_event,
            more_to_read: T::more_to_read,
        }
    }
}
