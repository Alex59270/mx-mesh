//! Seau à jetons qui rend, au débit déclaré, les octets remis au lien.

use std::num::NonZeroU64;

use mx_core::Millis;

/// Débit d'un lien annoncé par l'intégrateur, en bits par seconde.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BitsPerSecond(pub NonZeroU64);

/// Octets de trames mx que le lien a fini d'écouler, sans en-têtes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReleasedBytes(pub usize);

/// Un bit par seconde pendant une milliseconde vaut un 8 000e d'octet.
const UNITS_PER_BYTE: u128 = 8_000;

/// Seau d'un lien à débit déclaré : ce qui est mis par [`Bucket::fill`] ressort de
/// [`Bucket::drain`] au rythme de ce débit.
#[derive(Debug)]
pub struct Bucket {
    rate: BitsPerSecond,
    pending: usize,
    /// Fraction d'octet déjà écoulée, en 8 000es.
    remainder: u128,
    /// Instant depuis lequel les octets en attente s'écoulent ; `None` : lien au repos.
    since: Option<Millis>,
    /// Plus grand temps vu, gardé au repos : un temps qui recule ne compte pas deux fois.
    latest: Millis,
}

impl Bucket {
    #[must_use]
    pub fn new(rate: BitsPerSecond) -> Self {
        Self {
            rate,
            pending: 0,
            remainder: 0,
            since: None,
            latest: Millis(0),
        }
    }

    pub fn fill(&mut self, bytes: usize) {
        self.pending = self.pending.saturating_add(bytes);
    }

    /// Octets écoulés depuis l'appel précédent. `now` est un temps monotone ; un temps antérieur
    /// au plus grand déjà reçu compte comme lui.
    pub fn drain(&mut self, now: Millis) -> ReleasedBytes {
        let now = now.max(self.latest);
        self.latest = now;
        if self.pending == 0 {
            self.since = None;
            self.remainder = 0;
            return ReleasedBytes(0);
        }
        let Some(since) = self.since.replace(now) else {
            return ReleasedBytes(0);
        };
        let elapsed = now.0.saturating_sub(since.0);
        // Au plus (2^64 - 1)^2 plus un reste inférieur à 8 000 : tient dans un u128.
        let units = u128::from(elapsed) * u128::from(self.rate.0.get()) + self.remainder;
        let bytes = usize::try_from(units / UNITS_PER_BYTE)
            .unwrap_or(usize::MAX)
            .min(self.pending);
        self.pending -= bytes;
        self.remainder = units % UNITS_PER_BYTE;
        ReleasedBytes(bytes)
    }
}
