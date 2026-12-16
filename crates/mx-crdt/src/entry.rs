use mx_core::{Hlc, OpId, PublicKey, VerifiedOp};

/// Ce que la fusion lit d'une opération vérifiée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry<'a> {
    pub id: OpId,
    /// Parents directs, vides pour une `obs`.
    pub parents: &'a [OpId],
    pub hlc: Hlc,
    pub author: PublicKey,
    pub payload: &'a [u8],
}

impl<'a> Entry<'a> {
    #[must_use]
    pub fn of(op: &'a VerifiedOp) -> Self {
        Self {
            id: op.id(),
            parents: op.op().parents(),
            hlc: op.op().hlc(),
            author: op.op().author(),
            payload: op.op().payload(),
        }
    }
}
