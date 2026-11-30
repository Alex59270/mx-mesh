use std::time::Duration;

fn sorted(samples: &[Duration]) -> Vec<Duration> {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    sorted
}

pub(crate) fn median(samples: &[Duration]) -> Duration {
    let sorted = sorted(samples);
    let half = sorted.len() / 2;
    let high = sorted.get(half).copied().unwrap_or(Duration::ZERO);
    if !sorted.len().is_multiple_of(2) {
        return high;
    }
    let low = sorted
        .get(half.saturating_sub(1))
        .copied()
        .unwrap_or(Duration::ZERO);
    low.saturating_add(high) / 2
}

/// Plus petit rang `r` tel que 99 % des mesures sont au plus égales à la valeur de rang `r`.
pub(crate) fn p99(samples: &[Duration]) -> Duration {
    let sorted = sorted(samples);
    let rank = sorted.len().saturating_mul(99).div_ceil(100);
    sorted
        .get(rank.saturating_sub(1))
        .copied()
        .unwrap_or(Duration::ZERO)
}
