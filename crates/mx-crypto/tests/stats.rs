//! Médiane et p99 des mesures du banc `surcout`.

use std::time::Duration;

#[path = "../benches/stats.rs"]
mod stats;

fn ns(values: &[u64]) -> Vec<Duration> {
    values.iter().map(|&n| Duration::from_nanos(n)).collect()
}

#[test]
fn the_median_of_an_odd_count_is_the_middle_value() {
    assert_eq!(stats::median(&ns(&[9, 1, 5])), Duration::from_nanos(5));
}

#[test]
fn the_median_of_an_even_count_is_the_mean_of_the_two_middle_values() {
    assert_eq!(stats::median(&ns(&[4, 1, 2, 10])), Duration::from_nanos(3));
}

#[test]
fn the_p99_is_the_nearest_rank_value() {
    let samples: Vec<u64> = (1..=1000).rev().collect();
    assert_eq!(stats::p99(&ns(&samples)), Duration::from_nanos(990));
    assert_eq!(stats::p99(&ns(&[7])), Duration::from_nanos(7));
}

#[test]
fn an_empty_series_has_zero_statistics() {
    assert_eq!(stats::median(&[]), Duration::ZERO);
    assert_eq!(stats::p99(&[]), Duration::ZERO);
}
