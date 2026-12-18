//! Médiane et p99 au rang le plus proche (même définition que `etude_hlc`).

pub(crate) struct Summary {
    pub(crate) median: f64,
    pub(crate) p99: f64,
}

pub(crate) fn count(value: usize) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

fn quantile(sorted: &[f64], num: usize, den: usize) -> f64 {
    let rank = (sorted.len() * num).div_ceil(den).max(1);
    sorted.get(rank - 1).copied().unwrap_or(f64::NAN)
}

pub(crate) fn summarize(values: &[f64]) -> Summary {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    Summary {
        median: quantile(&sorted, 50, 100),
        p99: quantile(&sorted, 99, 100),
    }
}

/// Une ligne lisible par `xtask compare-sessions`.
pub(crate) fn line(label: &str, unit: &str, values: &[f64]) {
    let s = summarize(values);
    println!(
        "{label} : médiane {:.3} {unit}  p99 {:.3} {unit}",
        s.median, s.p99
    );
}

#[cfg(test)]
mod tests {
    use super::summarize;

    #[test]
    fn nearest_rank_on_a_hundred_values() {
        let values: Vec<f64> = (1..=100).map(f64::from).collect();
        let s = summarize(&values);
        assert_eq!(s.median, 50.0);
        assert_eq!(s.p99, 99.0);
    }
}
