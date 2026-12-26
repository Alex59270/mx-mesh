//! Budget mx utile d'un lien : la place d'une trame une fois retirés les en-têtes.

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "budget mx sous {min} o : MTU {mtu} o - en-têtes de transport {headers} o - chiffrement {encryption} o",
    min = MIN_BUDGET.0,
    mtu = .mtu.0,
    headers = .transport_headers.0,
    encryption = .encryption_overhead.0
)]
#[non_exhaustive]
pub struct BudgetTooSmall {
    pub mtu: Mtu,
    pub transport_headers: Overhead,
    pub encryption_overhead: Overhead,
}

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
