use mx_core::Millis;
use mx_ports::Transport;

use crate::budget::ReleasedBytes;

/// Lien interne qui sait dire ce qu'il a fini d'écouler.
///
/// Un décorateur ne rend jamais son lien interne en écriture : l'hôte implémente ce trait, sur
/// un type à lui qui délègue [`Transport`], pour que l'heure parvienne au lien interne.
pub trait PacedTransport: Transport {
    /// Octets de trames, tels que remis à [`Transport::send`], écoulés depuis l'appel précédent.
    /// `now` est un temps monotone.
    ///
    /// Toute trame remise à `send` doit finir par être comptée, refusée ou perdue comprise,
    /// sinon le crédit du moteur ne revient pas.
    fn released(&mut self, now: Millis) -> ReleasedBytes;
}
