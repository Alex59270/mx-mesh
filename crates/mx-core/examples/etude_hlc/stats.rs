//! Médiane et p99 au rang le plus proche.

/// Quantile `num / den` d'un échantillon trié (rang `⌈n·num/den⌉`, 1-indexé).
pub(crate) fn quantile(sorted: &[f64], num: usize, den: usize) -> f64 {
    let rank = (sorted.len() * num).div_ceil(den).max(1);
    sorted.get(rank - 1).copied().unwrap_or(f64::NAN)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Summary {
    pub(crate) median: f64,
    pub(crate) p99: f64,
    pub(crate) mean: f64,
}

pub(crate) fn summarize(values: &[f64]) -> Summary {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let count = f64::from(u32::try_from(sorted.len()).unwrap_or(u32::MAX));
    Summary {
        median: quantile(&sorted, 50, 100),
        p99: quantile(&sorted, 99, 100),
        mean: sorted.iter().sum::<f64>() / count,
    }
}

#[cfg(test)]
mod tests {
    use super::{quantile, summarize};

    fn ramp(n: u32) -> Vec<f64> {
        (1..=n).map(f64::from).collect()
    }

    #[test]
    fn nearest_rank_on_a_hundred_values() {
        let s = summarize(&ramp(100));
        assert_eq!(s.median, 50.0);
        assert_eq!(s.p99, 99.0);
        assert_eq!(s.mean, 50.5);
    }

    #[test]
    fn nearest_rank_on_a_thousand_unsorted_values() {
        let mut values = ramp(1000);
        values.reverse();
        let s = summarize(&values);
        assert_eq!(s.median, 500.0);
        assert_eq!(s.p99, 990.0);
    }

    #[test]
    fn single_value_and_empty_sample() {
        let s = summarize(&[3.0]);
        assert_eq!((s.median, s.p99, s.mean), (3.0, 3.0, 3.0));
        assert!(quantile(&[], 99, 100).is_nan());
    }
}
