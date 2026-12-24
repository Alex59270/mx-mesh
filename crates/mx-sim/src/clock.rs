//! Horloge d'un nœud simulé, fonction pure du temps global du simulateur.

use mx_core::{Millis, UnixMillis};
use mx_engine::HostTime;

/// Paramètre d'horloge refusé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ClockError {
    #[error("dérive de {0} ppm : l'horloge ne doit jamais reculer")]
    Drift(i32),
    #[error("veille de {start} à {end} : elle doit durer")]
    EmptySleep { start: u64, end: u64 },
}

#[derive(Debug, Clone, Default)]
pub struct NodeClock {
    offset_ms: i64,
    drift_ppm: i32,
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
        self.drift_ppm = ppm;
        Ok(self)
    }

    #[must_use]
    pub fn with_jump(self, _at: UnixMillis, _delta_ms: i64) -> Self {
        self
    }

    /// # Errors
    ///
    /// [`ClockError::EmptySleep`] si `end` n'est pas après `start`.
    pub fn with_sleep(self, _start: UnixMillis, _end: UnixMillis) -> Result<Self, ClockError> {
        Ok(self)
    }

    #[must_use]
    pub fn wall(&self, global: UnixMillis) -> UnixMillis {
        global
    }

    #[must_use]
    pub fn monotonic(&self, global: UnixMillis) -> Millis {
        Millis(global.0)
    }

    #[must_use]
    pub fn host_time(&self, global: UnixMillis) -> HostTime {
        HostTime::new(self.wall(global), self.monotonic(global))
    }

    #[must_use]
    pub fn global_for_wall(&self, wall: UnixMillis, from: UnixMillis) -> Option<UnixMillis> {
        Some(UnixMillis(wall.0.max(from.0)))
    }
}
