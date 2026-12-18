use core::mem::size_of;

use mx_core::{Hlc, OpId, PublicKey};

pub(crate) const ID: usize = size_of::<OpId>();
pub(crate) const HLC: usize = size_of::<Hlc>();
pub(crate) const AUTHOR: usize = size_of::<PublicKey>();

pub(crate) fn total(parts: impl IntoIterator<Item = usize>) -> usize {
    parts.into_iter().fold(0, usize::saturating_add)
}
