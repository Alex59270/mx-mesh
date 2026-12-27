//! Attente entre deux essais de connexion, sans horloge.

use std::time::Duration;

const FIRST: Duration = Duration::from_secs(1);
const MAX: Duration = Duration::from_secs(60);

/// 1 s, puis le double à chaque essai, 60 s au plus.
#[derive(Debug)]
pub(crate) struct Backoff(Duration);

impl Backoff {
    pub(crate) fn new() -> Self {
        Self(FIRST)
    }

    /// L'attente avant le prochain essai.
    pub(crate) fn delay(&mut self) -> Duration {
        let delay = self.0;
        self.0 = delay.saturating_mul(2).min(MAX);
        delay
    }

    pub(crate) fn reset(&mut self) {
        self.0 = FIRST;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(backoff: &mut Backoff, count: usize) -> Vec<u64> {
        (0..count).map(|_| backoff.delay().as_secs()).collect()
    }

    #[test]
    fn the_delay_doubles_from_1_s_up_to_60_s() {
        let mut backoff = Backoff::new();
        assert_eq!(seconds(&mut backoff, 9), [1, 2, 4, 8, 16, 32, 60, 60, 60]);
    }

    #[test]
    fn a_reset_starts_again_from_1_s() {
        for count in [0, 1, 9] {
            let mut backoff = Backoff::new();
            seconds(&mut backoff, count);
            backoff.reset();
            assert_eq!(seconds(&mut backoff, 2), [1, 2], "{count}");
        }
    }
}
