//! Médiane et p99 au rang le plus proche (même définition que `mesures_classe0`), plus la
//! médiane par moyenne des deux valeurs centrales pour les synthèses de 30 graines.

pub(crate) struct Summary {
    pub(crate) median: f64,
    pub(crate) p99: f64,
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

/// Médiane par moyenne des deux valeurs centrales (effectif pair) et p99 au rang
/// `ceil(0,99 × n)`, comme les synthèses de 30 graines de la tranche 5.
pub(crate) fn summarize_even(values: &[f64]) -> Summary {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let len = sorted.len();
    let median = if len == 0 {
        f64::NAN
    } else if len % 2 == 1 {
        sorted[len / 2]
    } else {
        (sorted[len / 2 - 1] + sorted[len / 2]) / 2.0
    };
    Summary {
        median,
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
    use super::{summarize, summarize_even};

    #[test]
    fn nearest_rank_on_a_hundred_values() {
        let values: Vec<f64> = (1..=100).map(f64::from).collect();
        let s = summarize(&values);
        assert_eq!(s.median, 50.0);
        assert_eq!(s.p99, 99.0);
    }

    #[test]
    fn even_median_averages_the_two_middle_values() {
        let values: Vec<f64> = (1..=30).map(f64::from).collect();
        let s = summarize_even(&values);
        assert_eq!(s.median, 15.5);
        assert_eq!(s.p99, 30.0);
    }
}
