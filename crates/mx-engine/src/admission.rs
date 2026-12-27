use core::num::{NonZeroU32, NonZeroUsize};

use mx_crypto::MAX_RESOLUTION_TRIES;

/// Vérifications de signature qu'un nœud peut enchaîner d'un coup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifBurst(NonZeroU32);

impl VerifBurst {
    /// `None` pour 0 : un nœud qui ne vérifie rien n'admet rien.
    #[must_use]
    pub fn new(count: u32) -> Option<Self> {
        NonZeroU32::new(count).map(Self)
    }

    #[must_use]
    pub fn get(self) -> u32 {
        self.0.get()
    }
}

/// Vérifications de signature rendues par seconde de temps monotone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifsPerSecond(NonZeroU32);

impl VerifsPerSecond {
    /// `None` pour 0 : ce qui attend n'aurait jamais d'échéance.
    #[must_use]
    pub fn new(count: u32) -> Option<Self> {
        NonZeroU32::new(count).map(Self)
    }

    #[must_use]
    pub fn get(self) -> u32 {
        self.0.get()
    }
}

/// Seau des vérifications de signature d'un nœud, en temps monotone : plein à la création, il
/// rend `per_second` vérifications par seconde, jusqu'à `burst` en réserve.
///
/// Chaque lien ouvert en a une part égale ; les liens non ouverts dont des trames attendent en
/// partagent une. Ce qu'une part pleine ne prend pas va aux autres. Avec plus de parts que
/// `burst`, chacune peut en contenir une et la réserve peut dépasser `burst`. Une part qui entre ne
/// crée aucune vérification : si les autres n'ont rien à rendre, elle attend le remplissage, même
/// sur un nœud au repos. L'ouverture d'une
/// forme compressée compte pour une, même quand plusieurs clés ou parents candidats en font
/// essayer davantage (au plus [`ResolutionTries`]) : le temps de calcul réel peut donc dépasser
/// d'autant celui que `per_second` laisse attendre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct VerifBudget {
    pub burst: VerifBurst,
    pub per_second: VerifsPerSecond,
}

impl VerifBudget {
    #[must_use]
    pub fn new(burst: VerifBurst, per_second: VerifsPerSecond) -> Self {
        Self { burst, per_second }
    }

    const fn of(burst: NonZeroU32, per_second: NonZeroU32) -> Self {
        Self {
            burst: VerifBurst(burst),
            per_second: VerifsPerSecond(per_second),
        }
    }
}

const fn at_least_one(count: u32) -> NonZeroU32 {
    match NonZeroU32::new(count) {
        Some(count) => count,
        None => NonZeroU32::MIN,
    }
}

// Remplissage : la moitié d'un processeur, à la durée supposée d'une vérification.
const CLASS_0_VERIFS: VerifBudget = VerifBudget::of(at_least_one(3), at_least_one(33));
const CLASS_1_VERIFS: VerifBudget = VerifBudget::of(at_least_one(32), at_least_one(1_000));
const CLASS_2_VERIFS: VerifBudget = VerifBudget::of(at_least_one(256), at_least_one(10_000));
const CLASS_3_VERIFS: VerifBudget = VerifBudget::of(at_least_one(16), at_least_one(500));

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

/// Réglages d'admission d'un nœud : ce que le moteur accepte de dépenser pour ouvrir une trame
/// reçue. Les défauts sont ceux de la classe 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct AdmissionConfig {
    /// Seau des vérifications ; `None` pour aucune borne. Ce qu'il ne permet pas, fin de
    /// composite et clés candidates d'un accusé de garde comprises, attend ses prochains jetons.
    pub verif_budget: Option<VerifBudget>,
    /// Plafond de combinaisons essayées pour ouvrir une trame compressée ; une trame qui en
    /// demande davantage est refusée. Au plus [`MAX_RESOLUTION_TRIES`].
    pub max_resolution_tries: ResolutionTries,
}

impl Default for AdmissionConfig {
    fn default() -> Self {
        Self::class_2()
    }
}

impl AdmissionConfig {
    /// Classe 0 (microcontrôleur) : rafale de 3, 33 vérifications par seconde, 4 combinaisons de
    /// résolution. Le débit est une **hypothèse**, non mesurée sur carte : 15 ms par
    /// vérification et la moitié du processeur.
    #[must_use]
    pub fn class_0() -> Self {
        Self::profile(CLASS_0_VERIFS, CLASS_0_TRIES)
    }

    /// Classe 1 (Linux embarqué, mobile) : rafale de 32, 1 000 vérifications par seconde. Le
    /// débit est une **hypothèse** (0,5 ms par vérification), non mesurée sur ces matériels.
    #[must_use]
    pub fn class_1() -> Self {
        Self::profile(CLASS_1_VERIFS, ResolutionTries(MAX_TRIES))
    }

    /// Classe 2 (passerelle, véhicule, PC) : rafale de 256, 10 000 vérifications par seconde,
    /// calculé sur l'ouverture d'environ 47 µs mesurée sur un PC x86_64 (`docs/RESULTATS.md`,
    /// tranche 1). Une machine plus lente dépasse la moitié de son processeur.
    #[must_use]
    pub fn class_2() -> Self {
        Self::profile(CLASS_2_VERIFS, ResolutionTries(MAX_TRIES))
    }

    /// Classe 3 (WASM) : rafale de 16, 500 vérifications par seconde. Le débit est une
    /// **hypothèse** (1 ms par vérification), non mesurée.
    #[must_use]
    pub fn class_3() -> Self {
        Self::profile(CLASS_3_VERIFS, ResolutionTries(MAX_TRIES))
    }

    fn profile(budget: VerifBudget, max_resolution_tries: ResolutionTries) -> Self {
        Self {
            verif_budget: Some(budget),
            max_resolution_tries,
        }
    }
}

const CLASS_0_TRIES: ResolutionTries = ResolutionTries(NonZeroUsize::MIN.saturating_add(3));

const MAX_TRIES: NonZeroUsize = match NonZeroUsize::new(MAX_RESOLUTION_TRIES) {
    Some(tries) => tries,
    None => NonZeroUsize::MIN,
};
