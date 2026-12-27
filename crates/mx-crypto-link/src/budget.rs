/// Taille maximale d'une trame sur un lien, en octets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinkBudget(pub usize);

/// Octets que le chiffrement ajoute à chaque trame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Overhead(pub usize);

/// Octets de trames qu'un lien a fini d'écouler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReleasedBytes(pub usize);

/// Budget sous lequel un lien ne s'ouvre pas.
pub const MIN_BUDGET: LinkBudget = LinkBudget(200);

/// Le budget du lien interne, moins le surcoût, reste sous [`MIN_BUDGET`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "budget mx sous {min} o : lien interne {inner} o - chiffrement {overhead} o",
    min = MIN_BUDGET.0,
    inner = .inner.0,
    overhead = .overhead.0
)]
#[non_exhaustive]
pub struct BudgetTooSmall {
    pub inner: LinkBudget,
    pub overhead: Overhead,
}

pub(crate) fn mx_budget(
    inner: LinkBudget,
    overhead: Overhead,
) -> Result<LinkBudget, BudgetTooSmall> {
    let left = LinkBudget(inner.0.saturating_sub(overhead.0));
    if left < MIN_BUDGET {
        return Err(BudgetTooSmall { inner, overhead });
    }
    Ok(left)
}
