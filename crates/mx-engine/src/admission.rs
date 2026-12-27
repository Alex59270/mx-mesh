use core::num::NonZeroUsize;

use mx_crypto::MAX_RESOLUTION_TRIES;

/// Nombre maximal de vérifications de signature entre deux `Tick`. L'ouverture d'une forme
/// compressée compte pour une, même quand plusieurs clés ou parents candidats en font essayer
/// davantage (au plus [`ResolutionTries`]). Écart accepté pour le MVP : en classe 0, au pire 12
/// vérifications réelles par `Tick` au lieu de 3 (calculé : 3 × 4 essais).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifsPerTick(NonZeroUsize);

impl VerifsPerTick {
    /// `None` pour 0 : un nœud qui ne vérifie rien n'admet rien.
    #[must_use]
    pub fn new(count: usize) -> Option<Self> {
        NonZeroUsize::new(count).map(Self)
    }

    #[must_use]
    pub fn get(self) -> usize {
        self.0.get()
    }
}

/// Nombre maximal de combinaisons essayées pour ouvrir une trame compressée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolutionTries(NonZeroUsize);

impl ResolutionTries {
    /// `None` pour 0 ou au-delà de [`MAX_RESOLUTION_TRIES`] : un nœud peut abaisser le plafond
    /// du protocole, pas le relever.
    #[must_use]
    pub fn new(count: usize) -> Option<Self> {
        if count > MAX_RESOLUTION_TRIES {
            return None;
        }
        NonZeroUsize::new(count).map(Self)
    }

    #[must_use]
    pub fn get(self) -> usize {
        self.0.get()
    }
}

/// Réglages d'admission d'un nœud contraint : ce que le moteur accepte de dépenser pour ouvrir
/// une trame reçue. Les défauts reprennent le comportement sans plafond.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct AdmissionConfig {
    /// Plafond de vérifications par `Tick` ; `None` pour aucun plafond. Ce qui le dépasse, fin de
    /// composite et clés candidates d'un accusé de garde comprises, attend les `Tick` suivants.
    pub max_verifs_per_tick: Option<VerifsPerTick>,
    /// Plafond de combinaisons essayées pour ouvrir une trame compressée ; une trame qui en
    /// demande davantage est refusée. Au plus [`MAX_RESOLUTION_TRIES`].
    pub max_resolution_tries: ResolutionTries,
}

impl Default for AdmissionConfig {
    fn default() -> Self {
        Self {
            max_verifs_per_tick: None,
            max_resolution_tries: ResolutionTries(MAX_TRIES),
        }
    }
}

impl AdmissionConfig {
    /// Réglages d'admission de classe 0 : 3 vérifications par `Tick`, 4 combinaisons de
    /// résolution.
    #[must_use]
    pub fn class_0() -> Self {
        Self {
            max_verifs_per_tick: VerifsPerTick::new(3),
            max_resolution_tries: CLASS_0_TRIES,
        }
    }
}

const CLASS_0_TRIES: ResolutionTries = ResolutionTries(NonZeroUsize::MIN.saturating_add(3));

const MAX_TRIES: NonZeroUsize = match NonZeroUsize::new(MAX_RESOLUTION_TRIES) {
    Some(tries) => tries,
    None => NonZeroUsize::MIN,
};
