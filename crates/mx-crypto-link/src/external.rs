use alloc::string::String;

use mx_core::{Millis, NodeId};
use mx_ports::{Destination, Frame, ReleasedBytes, Transport, TransportError};

use crate::budget::{mx_budget, BudgetTooSmall, LinkBudget, Overhead};
use crate::pace::PacedTransport;

/// Pourquoi le lien est laissé à une autre protection. Jamais vide ni fait d'espaces seuls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("un lien `external` exige une raison")]
pub struct BlankReason;

impl Reason {
    /// # Errors
    /// [`BlankReason`] si `text` est vide ou ne contient que des espaces.
    pub fn parse(text: &str) -> Result<Self, BlankReason> {
        if text.trim().is_empty() {
            return Err(BlankReason);
        }
        Ok(Self(String::from(text)))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Lien que `mx` ne chiffre pas : les trames passent telles quelles.
///
/// Rien n'est vérifié sur la protection que la raison annonce.
#[derive(Debug)]
pub struct ExternalLink<T> {
    inner: T,
    reason: Reason,
    budget: LinkBudget,
}

impl<T: Transport> ExternalLink<T> {
    /// # Errors
    /// [`BudgetTooSmall`] si le budget du lien interne est sous [`crate::MIN_BUDGET`] ; `inner`
    /// est alors détruit.
    pub fn new(inner: T, reason: Reason, inner_budget: LinkBudget) -> Result<Self, BudgetTooSmall> {
        let budget = mx_budget(inner_budget, Overhead(0))?;
        Ok(Self {
            inner,
            reason,
            budget,
        })
    }

    #[must_use]
    pub fn reason(&self) -> &Reason {
        &self.reason
    }

    #[must_use]
    pub fn budget(&self) -> LinkBudget {
        self.budget
    }

    #[must_use]
    pub fn inner(&self) -> &T {
        &self.inner
    }
}

impl<T: PacedTransport> ExternalLink<T> {
    /// Octets à passer au moteur : ceux du lien interne, sans surcoût à retirer.
    pub fn release(&mut self, now: Millis) -> ReleasedBytes {
        self.inner.released(now)
    }
}

impl<T: Transport> Transport for ExternalLink<T> {
    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        self.inner.poll_released(now)
    }

    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.inner.send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.inner.poll_recv()
    }
}
