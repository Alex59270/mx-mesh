//! Horloge d'un nœud simulé, fonction pure du temps global du simulateur, en arithmétique
//! entière. L'horloge murale (temps Unix) subit décalage, dérive, et sauts ; le temps
//! monotone ne subit que la dérive. Une veille n'arrête aucune des deux horloges : elle rend le
//! nœud inactif.

use mx_core::{Millis, UnixMillis};
use mx_engine::HostTime;

use crate::START;

const PPM: i128 = 1_000_000;
const HORIZON_MS: i128 = 1 << 52;

/// Paramètre d'horloge refusé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ClockError {
    #[error("dérive de {0} ppm : l'horloge ne doit jamais reculer")]
    Drift(i32),
    #[error("veille de {start:?} à {end:?} : elle doit durer")]
    EmptySleep { start: UnixMillis, end: UnixMillis },
    #[error("veille de {start:?} à {end:?} : elle en chevauche une autre")]
    OverlappingSleep { start: UnixMillis, end: UnixMillis },
}

/// Horloge d'un nœud : identité par défaut. Les instants sont ceux du temps global ; la dérive
/// se compte depuis [`START`].
#[derive(Debug, Clone, Default)]
pub struct NodeClock {
    offset_ms: i64,
    drift_ppm: i32,
    jumps: Vec<(UnixMillis, i64)>,
    sleeps: Vec<(UnixMillis, UnixMillis)>,
    breaks: Vec<UnixMillis>,
}

impl NodeClock {
    #[must_use]
    pub fn identity() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_offset(mut self, offset_ms: i64) -> Self {
        self.offset_ms = offset_ms;
        self
    }

    /// # Errors
    ///
    /// [`ClockError::Drift`] si la dérive est de -1 000 000 ppm ou moins.
    pub fn with_drift_ppm(mut self, ppm: i32) -> Result<Self, ClockError> {
        if i128::from(ppm) <= -PPM {
            return Err(ClockError::Drift(ppm));
        }
        self.drift_ppm = ppm;
        Ok(self)
    }

    /// Saut de l'horloge murale seule, de `delta_ms` à partir de l'instant global `at`.
    #[must_use]
    pub fn with_jump(mut self, at: UnixMillis, delta_ms: i64) -> Self {
        self.jumps.push((at, delta_ms));
        self.add_break(at);
        self
    }

    /// Veille de `start` (inclus) à `end` (exclu), en instants globaux : le nœud est inactif, les
    /// deux horloges continuent.
    ///
    /// # Errors
    ///
    /// [`ClockError::EmptySleep`] si `end` n'est pas après `start` ;
    /// [`ClockError::OverlappingSleep`] si la veille en chevauche une déjà déclarée.
    pub fn with_sleep(mut self, start: UnixMillis, end: UnixMillis) -> Result<Self, ClockError> {
        if end.0 <= start.0 {
            return Err(ClockError::EmptySleep { start, end });
        }
        if self
            .sleeps
            .iter()
            .any(|(other_start, other_end)| start.0 < other_end.0 && other_start.0 < end.0)
        {
            return Err(ClockError::OverlappingSleep { start, end });
        }
        self.sleeps.push((start, end));
        Ok(self)
    }

    /// Premier instant, à partir de `global`, où le nœud n'est pas en veille.
    #[must_use]
    pub fn awake_at(&self, global: UnixMillis) -> UnixMillis {
        let mut at = global;
        while let Some((_, end)) = self
            .sleeps
            .iter()
            .find(|(start, end)| start.0 <= at.0 && at.0 < end.0)
        {
            at = *end;
        }
        at
    }

    /// `true` si le nœud est en veille à l'instant global `global`.
    #[must_use]
    pub fn is_asleep(&self, global: UnixMillis) -> bool {
        self.awake_at(global) != global
    }

    fn add_break(&mut self, at: UnixMillis) {
        if let Err(index) = self.breaks.binary_search(&at) {
            self.breaks.insert(index, at);
        }
    }

    fn is_identity(&self) -> bool {
        self.offset_ms == 0 && self.drift_ppm == 0 && self.jumps.is_empty()
    }

    fn mono_at(&self, global: i128) -> i128 {
        let drift = (global - i128::from(START.0)) * i128::from(self.drift_ppm);
        global + drift.div_euclid(PPM)
    }

    fn wall_at(&self, global: i128) -> i128 {
        let jumped: i128 = self
            .jumps
            .iter()
            .filter(|(at, _)| i128::from(at.0) <= global)
            .map(|(_, delta)| i128::from(*delta))
            .sum();
        self.mono_at(global) + i128::from(self.offset_ms) + jumped
    }

    /// Lecture de l'horloge murale à l'instant global `global`, ramenée à 0 si elle est négative.
    #[must_use]
    pub fn wall(&self, global: UnixMillis) -> UnixMillis {
        UnixMillis(clamp(self.wall_at(i128::from(global.0))))
    }

    /// Lecture du temps monotone à l'instant global `global`.
    #[must_use]
    pub fn monotonic(&self, global: UnixMillis) -> Millis {
        Millis(clamp(self.mono_at(i128::from(global.0))))
    }

    #[must_use]
    pub fn host_time(&self, global: UnixMillis) -> HostTime {
        HostTime::new(self.wall(global), self.monotonic(global))
    }

    /// Plus petit instant global, au plus tôt `from`, où l'horloge murale atteint `wall`. `None`
    /// si elle ne l'atteint pas avant l'horizon de la simulation.
    #[must_use]
    pub fn global_for_wall(&self, wall: UnixMillis, from: UnixMillis) -> Option<UnixMillis> {
        if self.is_identity() {
            return Some(UnixMillis(wall.0.max(from.0)));
        }
        let target = i128::from(wall.0);
        let mut start = i128::from(from.0);
        let origin = start;
        let later = self
            .breaks
            .iter()
            .map(|at| i128::from(at.0))
            .filter(|&at| at > origin);
        for end in later.map(Some).chain([None]) {
            let last = end.map_or(start + HORIZON_MS, |end| end - 1);
            if self.wall_at(last) >= target {
                return Some(UnixMillis(clamp(self.first_reaching(target, start, last))));
            }
            let Some(end) = end else { break };
            start = end;
        }
        None
    }

    fn first_reaching(&self, target: i128, mut low: i128, mut high: i128) -> i128 {
        while low < high {
            let middle = low + (high - low) / 2;
            if self.wall_at(middle) >= target {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    }
}

fn clamp(value: i128) -> u64 {
    u64::try_from(value.max(0)).unwrap_or(u64::MAX)
}
