/// Plus petit budget de trame accepté : en dessous, le budget effectif est celui-ci.
pub const MIN_BUDGET_BYTES: usize = 160;

/// Plus petit plafond de travail : assez pour qu'une plage soit toujours coupée.
pub const MIN_WORK_UNITS: usize = 256;

/// Plafond de liste par défaut : ce qu'une trame de 1 200 o porte. Il ne borne que les trames plus
/// grandes.
const DEFAULT_MAX_LISTED_IDS: usize = 32;

/// Plafond de travail du répondeur par message reçu.
///
/// Une unité est un appel de digest au journal ou un élément lu. Le plafond n'est jamais
/// inférieur à [`MIN_WORK_UNITS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkLimits {
    max_units: usize,
}

impl WorkLimits {
    pub const DEFAULT: Self = Self { max_units: 1_024 };
    pub const UNBOUNDED: Self = Self {
        max_units: usize::MAX,
    };

    #[must_use]
    pub fn new(max_units: usize) -> Self {
        Self {
            max_units: max_units.max(MIN_WORK_UNITS),
        }
    }

    #[must_use]
    pub fn max_units(&self) -> usize {
        self.max_units
    }
}

impl Default for WorkLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Réglages de [`RangeReconciler`](crate::RangeReconciler).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeConfig {
    work: WorkLimits,
    max_sessions: usize,
    max_listed_ids: usize,
    short_fingerprint_up_to: usize,
}

impl RangeConfig {
    #[must_use]
    pub fn new() -> Self {
        Self {
            work: WorkLimits::DEFAULT,
            max_sessions: 4,
            max_listed_ids: DEFAULT_MAX_LISTED_IDS,
            short_fingerprint_up_to: 0,
        }
    }

    #[must_use]
    pub fn with_work(mut self, work: WorkLimits) -> Self {
        self.work = work;
        self
    }

    /// Nombre maximal de sessions ouvertes par l'initiateur avec un même pair, au moins 1. À la
    /// saturation, la plus ancienne de ce pair est abandonnée ; la session d'un autre pair ne
    /// l'est jamais.
    #[must_use]
    pub fn with_max_sessions(mut self, max_sessions: usize) -> Self {
        self.max_sessions = max_sessions.max(1);
        self
    }

    /// Nombre maximal d'identifiants d'une liste que ce nœud écrit, au moins 1 et 32 par défaut.
    /// Le budget de trame reste une autre borne. Une liste reçue d'un pair plus longue est lue comme
    /// les autres, et [`send_window`](crate::send_window) n'en dépend pas.
    #[must_use]
    pub fn with_max_listed_ids(mut self, max_listed_ids: usize) -> Self {
        self.max_listed_ids = max_listed_ids.max(1);
        self
    }

    /// Empreintes de 8 octets au lieu de 16 pour les sessions ouvertes avec un budget d'au
    /// plus `budget_bytes`.
    #[must_use]
    pub fn with_short_fingerprint_up_to(mut self, budget_bytes: usize) -> Self {
        self.short_fingerprint_up_to = budget_bytes;
        self
    }

    pub(crate) fn work(&self) -> WorkLimits {
        self.work
    }

    pub(crate) fn max_sessions(&self) -> usize {
        self.max_sessions
    }

    pub(crate) fn max_listed_ids(&self) -> usize {
        self.max_listed_ids
    }

    pub(crate) fn short_fingerprint_up_to(&self) -> usize {
        self.short_fingerprint_up_to
    }
}

impl Default for RangeConfig {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn effective_budget(budget_bytes: usize) -> usize {
    budget_bytes.max(MIN_BUDGET_BYTES)
}
