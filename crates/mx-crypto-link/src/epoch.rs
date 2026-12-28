/// Numéro d'une ouverture de lien, unique pour tout le nœud sous une même clé partagée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Epoch(pub u32);

impl Epoch {
    /// `None` après la dernière époque : la clé partagée doit changer.
    #[must_use]
    pub fn next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EpochError {
    #[error("époque non écrite")]
    NotWritten,
    #[error("époques épuisées : changer de clé partagée")]
    Exhausted,
}

/// Compteur d'époques que l'hôte conserve d'un démarrage à l'autre, un seul par nœud.
pub trait EpochStore {
    /// Augmente l'époque, l'écrit durablement, puis seulement la rend.
    ///
    /// Le lien ne peut pas vérifier cet ordre : une valeur rendue deux fois sous la même clé
    /// partagée, ou une sauvegarde restaurée qui fait reculer l'époque, annule la protection.
    /// Dans ce dernier cas, changer de clé partagée avant de rouvrir un lien.
    ///
    /// # Errors
    /// [`EpochError::NotWritten`] si l'écriture n'est pas acquise, [`EpochError::Exhausted`]
    /// s'il n'y a plus d'époque.
    fn next_epoch(&mut self) -> Result<Epoch, EpochError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_epoch_is_one_more_until_the_last() {
        assert_eq!(Epoch(0).next(), Some(Epoch(1)));
        assert_eq!(Epoch(1).next(), Some(Epoch(2)));
        assert_eq!(Epoch(u32::MAX - 1).next(), Some(Epoch(u32::MAX)));
        assert_eq!(Epoch(u32::MAX).next(), None);
    }
}
