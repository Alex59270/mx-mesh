//! Budget mx utile d'un lien : la place d'une trame une fois retirés les en-têtes.

use std::fmt;
use std::net::IpAddr;

/// MTU d'un lien, en octets, en-têtes IP compris.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mtu(pub u16);

/// Octets qu'une couche ajoute à chaque trame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Overhead(pub u16);

/// Taille maximale d'une trame mx sur un lien, en octets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinkBudget(pub usize);

/// Budget sous lequel un lien ne s'ouvre pas.
pub const MIN_BUDGET: LinkBudget = LinkBudget(200);

/// Les termes d'un calcul dont le résultat reste sous [`MIN_BUDGET`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct BudgetTooSmall {
    pub mtu: Mtu,
    pub transport_headers: Overhead,
    pub encryption_overhead: Overhead,
}

impl fmt::Display for BudgetTooSmall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "budget mx sous {} o : MTU {} o - en-têtes de transport {} o - chiffrement {} o",
            MIN_BUDGET.0, self.mtu.0, self.transport_headers.0, self.encryption_overhead.0
        )
    }
}

impl std::error::Error for BudgetTooSmall {}

/// En-têtes IP et UDP vers `remote`, sans options ni extensions. Une adresse IPv4 écrite en IPv6
/// compte comme IPv4.
#[must_use]
pub fn ip_udp_headers(remote: IpAddr) -> Overhead {
    if remote.to_canonical().is_ipv4() {
        Overhead(28)
    } else {
        Overhead(48)
    }
}

/// `mtu` moins les deux surcoûts.
///
/// # Errors
/// [`BudgetTooSmall`] si le reste est inférieur à [`MIN_BUDGET`], négatif compris.
pub fn mx_budget(
    mtu: Mtu,
    transport_headers: Overhead,
    encryption_overhead: Overhead,
) -> Result<LinkBudget, BudgetTooSmall> {
    let left = usize::from(mtu.0)
        .saturating_sub(usize::from(transport_headers.0))
        .saturating_sub(usize::from(encryption_overhead.0));
    if left < MIN_BUDGET.0 {
        return Err(BudgetTooSmall {
            mtu,
            transport_headers,
            encryption_overhead,
        });
    }
    Ok(LinkBudget(left))
}
