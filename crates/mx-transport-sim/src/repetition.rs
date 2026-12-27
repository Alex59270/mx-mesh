//! La règle de rediffusion, seule : qui répète une émission entendue. En changer ne demande que
//! de changer [`repeaters`].

use crate::channel::turn;
use crate::Station;

/// Ce qu'une émission a fait entendre.
pub(crate) struct Hearing<'a> {
    /// Nœud qui vient d'émettre.
    pub(crate) emitter: Station,
    /// Voisins qui entendent la trame pour la première fois, destinataire exclu.
    pub(crate) fresh: &'a [Station],
}

/// Une répétition par saut : le premier voisin à son tour au tourniquet ; les autres
/// s'abstiennent.
pub(crate) fn repeaters(hearing: &Hearing<'_>) -> Vec<Station> {
    hearing
        .fresh
        .iter()
        .copied()
        .min_by_key(|&station| turn(Some(hearing.emitter), station))
        .into_iter()
        .collect()
}
