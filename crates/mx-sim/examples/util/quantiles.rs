//! Médiane et p99 partagés par les exemples de mesure.

/// Médiane (rang `n / 2` des valeurs triées, exacte pour `n` impair) et p99 (rang le plus proche :
/// le maximum sous 100 valeurs). `None` compte comme infini et s'affiche `inf` : une exécution
/// non convergée n'est jamais écartée.
pub(crate) fn quantiles(mut values: Vec<Option<u64>>) -> (String, String) {
    values.sort_by_key(|v| v.unwrap_or(u64::MAX));
    let n = values.len();
    let show = |v: Option<u64>| v.map_or_else(|| "inf".to_owned(), |v| v.to_string());
    let med = values.get(n / 2).copied().flatten();
    let rank = (n * 99)
        .div_ceil(100)
        .saturating_sub(1)
        .min(n.saturating_sub(1));
    (show(med), show(values.get(rank).copied().flatten()))
}

/// Fin de ligne d'une grandeur : graines lancées, graines convergées, ce que vaut p99.
pub(crate) fn tail(seeds: usize, converged: usize) -> String {
    let p99 = if seeds < 100 {
        "maximum"
    } else {
        "rang le plus proche de 99 %"
    };
    format!("(graines {seeds}, convergees {converged}, p99 = {p99})")
}
